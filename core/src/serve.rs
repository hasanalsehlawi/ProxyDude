//! Extra listeners: reverse proxy ports and the SOCKS5 server. All bind to loopback.
use crate::{Shared, handler::Handler, net::read_head, perform};
use hudsucker::{
    Body,
    hyper::{
        Request, Response, StatusCode, Uri, Version,
        body::Incoming,
        header::{HOST, UPGRADE},
        service::service_fn,
    },
};
use hyper_util::{
    client::legacy::Client,
    rt::{TokioExecutor, TokioIo},
    server::conn::auto,
};
use std::{convert::Infallible, io, net::Ipv4Addr, sync::Arc};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

fn plain(status: StatusCode) -> Response<Body> {
    let mut response = Response::new(Body::empty());
    *response.status_mut() = status;
    response
}

async fn reverse_request(
    shared: Arc<Shared>,
    client: Client<crate::HttpsConnector, Body>,
    port: u16,
    request: Request<Incoming>,
) -> Response<Body> {
    // Rejecting unknown Host headers blocks DNS rebinding.
    let host = request
        .headers()
        .get(HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or_default();
    if ![format!("127.0.0.1:{port}"), format!("localhost:{port}")]
        .iter()
        .any(|h| h == host)
    {
        return plain(StatusCode::FORBIDDEN);
    }
    if request.headers().contains_key(UPGRADE) {
        return plain(StatusCode::NOT_IMPLEMENTED);
    }
    let rules = shared.rules();
    let Some(rule) = rules.reverse.iter().find(|r| r.port == port) else {
        return plain(StatusCode::NOT_FOUND);
    };
    let path = request.uri().path_and_query().map_or("/", |p| p.as_str());
    let Ok(uri) = format!("{}{path}", rule.target.trim_end_matches('/')).parse::<Uri>() else {
        return plain(StatusCode::BAD_GATEWAY);
    };
    let (mut parts, body) = request.into_parts();
    parts.uri = uri;
    parts.headers.remove(HOST);
    let request = Request::from_parts(parts, Body::from(body));
    let mut response = perform(Handler::new(shared.clone()), client, request).await;
    *response.version_mut() = Version::HTTP_11;
    response
}

pub fn reverse(
    listener: TcpListener,
    shared: Arc<Shared>,
    client: Client<crate::HttpsConnector, Body>,
    port: u16,
) -> impl Future<Output = ()> {
    async move {
        while let Ok((stream, _)) = listener.accept().await {
            let (shared, client) = (shared.clone(), client.clone());
            tokio::spawn(async move {
                let service = service_fn(move |request| {
                    let (shared, client) = (shared.clone(), client.clone());
                    async move {
                        Ok::<_, Infallible>(reverse_request(shared, client, port, request).await)
                    }
                });
                let _ = auto::Builder::new(TokioExecutor::new())
                    .serve_connection(TokioIo::new(stream), service)
                    .await;
            });
        }
    }
}

/// SOCKS5 (no authentication) in front of the HTTP proxy, by issuing a CONNECT to it.
async fn socks_client(mut client: TcpStream, proxy_port: u16) -> io::Result<()> {
    let mut greeting = [0; 2];
    client.read_exact(&mut greeting).await?;
    client
        .read_exact(&mut vec![0; greeting[1] as usize])
        .await?;
    client.write_all(&[5, 0]).await?;
    let mut head = [0; 4];
    client.read_exact(&mut head).await?;
    if head[..2] != [5, 1] {
        return Err(io::Error::other("only SOCKS5 CONNECT is supported"));
    }
    let host = match head[3] {
        1 => {
            let mut ip = [0; 4];
            client.read_exact(&mut ip).await?;
            Ipv4Addr::from(ip).to_string()
        }
        4 => {
            let mut ip = [0; 16];
            client.read_exact(&mut ip).await?;
            format!("[{}]", std::net::Ipv6Addr::from(ip))
        }
        3 => {
            let mut name = vec![0; client.read_u8().await? as usize];
            client.read_exact(&mut name).await?;
            String::from_utf8(name).map_err(io::Error::other)?
        }
        _ => return Err(io::Error::other("unknown address type")),
    };
    // The name goes into an HTTP request line.
    if host.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(io::Error::other("invalid host name"));
    }
    let authority = format!("{host}:{}", client.read_u16().await?);
    let mut proxy = TcpStream::connect((Ipv4Addr::LOCALHOST, proxy_port)).await?;
    proxy
        .write_all(format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n\r\n").as_bytes())
        .await?;
    let ok = read_head(&mut proxy).await?.split_whitespace().nth(1) == Some("200");
    client
        .write_all(&[5, u8::from(!ok), 0, 1, 0, 0, 0, 0, 0, 0])
        .await?;
    if ok {
        tokio::io::copy_bidirectional(&mut client, &mut proxy).await?;
    }
    Ok(())
}

pub async fn socks(listener: TcpListener, proxy_port: u16) {
    while let Ok((stream, _)) = listener.accept().await {
        tokio::spawn(socks_client(stream, proxy_port));
    }
}
