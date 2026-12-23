//! Outbound connections: DNS overrides and the upstream (HTTP or SOCKS5) proxy.
use crate::{
    Shared,
    rules::{Rules, matches},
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

/// Opens a byte stream to `host:port`, honouring DNS overrides and the upstream proxy.
pub async fn dial(rules: &Rules, host: &str, port: u16) -> io::Result<TcpStream> {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let host = rules
        .dns
        .iter()
        .filter(|_| rules.active("dns"))
        .find(|d| matches(&d.host, host))
        .map_or(host, |d| &d.address);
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
pub struct Dialer(pub Arc<Shared>);

impl tower_service::Service<hyper::Uri> for Dialer {
    type Response = Dialed;
    type Error = io::Error;
    type Future = Pin<Box<dyn Future<Output = io::Result<Dialed>> + Send>>;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, uri: Uri) -> Self::Future {
        let rules = self.0.rules();
        let shared = self.0.clone();
        Box::pin(async move {
            let plain = uri.scheme_str() == Some("http");
            let (stream, proxied) = match upstream(&rules)? {
                Some((false, proxy)) if plain => (TcpStream::connect(proxy).await?, true),
                _ => {
                    let host = uri.host().ok_or_else(|| io::Error::other("missing host"))?;
                    let port = uri.port_u16().unwrap_or(if plain { 80 } else { 443 });
                    let stream = dial(&rules, host, port).await?;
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
