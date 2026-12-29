//! Outbound connections: DNS overrides and the upstream (HTTP or SOCKS5) proxy.
use crate::{
    Shared,
    rules::Rules,
};
use hudsucker::hyper::{self, Uri, rt};
use hyper_util::{
    client::legacy::connect::{Connected, Connection},
    rt::TokioIo,
};
use std::{
    io::{self, IoSlice},
    net::IpAddr,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

/// `Some((is_socks, "host:port"))` when an upstream proxy is configured.
pub fn upstream(rules: &Rules) -> io::Result<Option<(bool, String)>> {
    if rules.upstream.is_empty() {
        return Ok(None);
    }
    let invalid =
        || io::Error::other("upstream proxy must be http://host:port or socks5://host:port");
    let uri: Uri = rules.upstream.parse().map_err(|_| invalid())?;
    let socks = match uri.scheme_str() {
        Some("http") => false,
        Some("socks5") => true,
        _ => return Err(invalid()),
    };
    match (uri.host(), uri.port_u16()) {
        (Some(host), Some(port)) => Ok(Some((socks, format!("{host}:{port}")))),
        _ => Err(invalid()),
    }
}

/// Whether `ip` belongs to this Mac: loopback, unspecified or any interface.
pub fn is_local(ip: IpAddr) -> bool {
    let ip = ip.to_canonical();
    // Only an address of this machine can be bound.
    ip.is_loopback() || ip.is_unspecified() || std::net::UdpSocket::bind((ip, 0)).is_ok()
}

/// For a network device: refuses a connection that ended up on this Mac, unless the
/// owner's own rules sent it there.
pub fn guard(rules: &Rules, host: &str, port: u16, stream: &TcpStream) -> io::Result<()> {
    let by_rule = !rules.upstream.is_empty()
        || rules.dns_rule(host).is_some_and(|d| !d.address.is_empty())
        || rules.active("mapRemote")
            && rules.map_remote.iter().filter_map(|r| r.target.parse::<Uri>().ok()).any(|t| {
                let default = if t.scheme_str() == Some("http") { 80 } else { 443 };
                t.host() == Some(host) && t.port_u16().unwrap_or(default) == port
            });
    if !by_rule && is_local(stream.peer_addr()?.ip()) {
        return Err(io::Error::other("local address"));
    }
    Ok(())
}

/// Reads an HTTP head byte by byte so nothing after it is consumed.
pub async fn read_head(stream: &mut TcpStream) -> io::Result<String> {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > 16 * 1024 {
            return Err(io::Error::other("response head too large"));
        }
        head.push(stream.read_u8().await?);
    }
    Ok(String::from_utf8_lossy(&head).into_owned())
}

async fn socks5(stream: &mut TcpStream, host: &str, port: u16) -> io::Result<()> {
    stream.write_all(&[5, 1, 0]).await?;
    let mut reply = [0; 2];
    stream.read_exact(&mut reply).await?;
    if reply != [5, 0] {
        return Err(io::Error::other("SOCKS5 proxy requires authentication"));
    }
    let mut request = vec![5, 1, 0];
    match host.parse() {
        Ok(IpAddr::V4(ip)) => request.extend([1].into_iter().chain(ip.octets())),
        Ok(IpAddr::V6(ip)) => request.extend([4].into_iter().chain(ip.octets())),
        Err(_) => {
            let len =
                u8::try_from(host.len()).map_err(|_| io::Error::other("host name too long"))?;
            request.extend([3, len].into_iter().chain(host.bytes()));
        }
    }
    request.extend(port.to_be_bytes());
    stream.write_all(&request).await?;
    let mut head = [0; 4];
    stream.read_exact(&mut head).await?;
    if head[1] != 0 {
        return Err(io::Error::other(format!(
            "SOCKS5 connect failed ({})",
            head[1]
        )));
    }
    let len = match head[3] {
        1 => 4,
        4 => 16,
        _ => stream.read_u8().await? as usize,
    };
    stream.read_exact(&mut vec![0; len + 2]).await?;
    Ok(())
}

pub fn dns_failure(host: &str) -> io::Error {
    io::Error::other(format!("DNS lookup for {host} failed (simulated)"))
}

/// Opens a byte stream to `host:port`, honouring DNS overrides and the upstream proxy.
pub async fn dial(rules: &Rules, host: &str, port: u16) -> io::Result<TcpStream> {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let rule = rules.dns_rule(host);
    if let Some(rule) = rule {
        tokio::time::sleep(Duration::from_millis(rule.delay_ms.min(60_000))).await;
        if rule.fail {
            return Err(dns_failure(host));
        }
    }
    let host = rule.map(|d| d.address.as_str()).filter(|a| !a.is_empty()).unwrap_or(host);
    let Some((socks, proxy)) = upstream(rules)? else {
        return TcpStream::connect((host, port)).await;
    };
    let mut stream = TcpStream::connect(proxy).await?;
    if socks {
        socks5(&mut stream, host, port).await?;
    } else {
        let authority = if host.contains(':') {
            format!("[{host}]:{port}")
        } else {
            format!("{host}:{port}")
        };
        let connect = format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n\r\n");
        stream.write_all(connect.as_bytes()).await?;
        let head = read_head(&mut stream).await?;
        if head.split_whitespace().nth(1) != Some("200") {
            return Err(io::Error::other(format!(
                "upstream proxy refused: {}",
                head.lines().next().unwrap_or_default()
            )));
        }
    }
    Ok(stream)
}

pub struct Dialed {
    io: TokioIo<TcpStream>,
    /// Plain HTTP sent to an HTTP proxy uses the absolute request form.
    proxied: bool,
}

impl Connection for Dialed {
    fn connected(&self) -> Connected {
        Connected::new().proxy(self.proxied)
    }
}

impl rt::Read for Dialed {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: rt::ReadBufCursor<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_read(cx, buf)
    }
}

impl rt::Write for Dialed {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.io).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }
    fn is_write_vectored(&self) -> bool {
        self.io.is_write_vectored()
    }
    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.io).poll_write_vectored(cx, bufs)
    }
}

/// hyper connector built on `dial`.
#[derive(Clone)]
pub struct Dialer {
    pub shared: Arc<Shared>,
    /// Serves network devices, which must not reach this Mac.
    pub remote: bool,
}

impl tower_service::Service<hyper::Uri> for Dialer {
    type Response = Dialed;
    type Error = io::Error;
    type Future = Pin<Box<dyn Future<Output = io::Result<Dialed>> + Send>>;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, uri: Uri) -> Self::Future {
        let rules = self.shared.rules();
        let shared = self.shared.clone();
        let remote = self.remote;
        Box::pin(async move {
            let plain = uri.scheme_str() == Some("http");
            let (stream, proxied) = match upstream(&rules)? {
                Some((false, proxy)) if plain => (TcpStream::connect(proxy).await?, true),
                _ => {
                    let host = uri.host().ok_or_else(|| io::Error::other("missing host"))?;
                    let port = uri.port_u16().unwrap_or(if plain { 80 } else { 443 });
                    let stream = dial(&rules, host, port).await?;
                    if remote {
                        guard(&rules, host.trim_start_matches('[').trim_end_matches(']'), port, &stream)?;
                    }
                    shared.note_peer(host, port, &stream);
                    (stream, false)
                }
            };
            Ok(Dialed {
                io: TokioIo::new(stream),
                proxied,
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A name can resolve elsewhere when first checked and to this Mac when dialled.
    #[tokio::test]
    async fn guard_refuses_this_mac_unless_a_rule_asked_for_it() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        assert!(guard(&Rules::default(), "rebind.example", port, &stream).is_err());
        assert!(is_local("::ffff:127.0.0.1".parse().unwrap()));
        let rules = Rules {
            dns: vec![crate::rules::Dns { host: "rebind.example".into(), address: "127.0.0.1".into(), delay_ms: 0, fail: false }],
            ..Rules::default()
        };
        assert!(guard(&rules, "rebind.example", port, &stream).is_ok());
        // A rule that only slows a name down must not open this Mac to it.
        let mut slow = rules.clone();
        slow.dns[0].address.clear();
        slow.dns[0].delay_ms = 1;
        assert!(guard(&slow, "rebind.example", port, &stream).is_err());
    }
}
