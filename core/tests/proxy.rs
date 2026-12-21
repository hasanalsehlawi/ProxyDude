use http_body_util::{BodyExt, Full};
use hudsucker::{
    futures::{SinkExt, StreamExt},
    hyper::{Request, Response, body::Incoming, service::service_fn},
    rustls::{
        ClientConfig, RootCertStore, ServerConfig, pki_types::CertificateDer,
        pki_types::PrivateKeyDer,
    },
    tokio_tungstenite::{self, tungstenite::Message},
};
use hyper_util::{rt::TokioExecutor, rt::TokioIo, server::conn::auto};
use proxydude_core::{
    Engine,
    flow::Edit,
    rules::{Breakpoint, MapLocal, MapRemote, Rules},
};
use serde_json::Value;
use std::{fs, os::unix::fs::PermissionsExt, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};
use tokio_rustls::{TlsAcceptor, TlsConnector};

async fn echo(
    req: Request<Incoming>,
) -> Result<Response<Full<hudsucker::hyper::body::Bytes>>, hudsucker::hyper::Error> {
    let line = format!("{:?} {} {} ", req.version(), req.method(), req.uri().path());
    let body = req.into_body().collect().await?.to_bytes();
    Ok(Response::new(Full::from([line.as_bytes(), &body].concat())))
}

/// An echo server, TLS when a config is given.
async fn upstream(tls: Option<TlsAcceptor>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let tls = tls.clone();
            tokio::spawn(async move {
                let server = auto::Builder::new(TokioExecutor::new());
                match tls {
                    Some(tls) => {
                        let stream = TokioIo::new(tls.accept(stream).await.unwrap());
                        let _ = server.serve_connection(stream, service_fn(echo)).await;
                    }
                    None => {
                        let _ = server
                            .serve_connection(TokioIo::new(stream), service_fn(echo))
                            .await;
                    }
                }
            });
        }
    });
    port
}

async fn raw(port: u16, request: String) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut out = String::new();
    stream.read_to_string(&mut out).await.unwrap();
    out
}

async fn open_tunnel(stream: &mut TcpStream, authority: &str) {
    let connect = format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n\r\n");
    stream.write_all(connect.as_bytes()).await.unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(stream.read_u8().await.unwrap());
    }
}

fn get(url: &str) -> String {
    format!("GET {url} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
}

async fn wait(engine: &Engine, state: &str) -> Value {
    for _ in 0..200 {
        if let Some(flow) = engine.list("").pop().filter(|f| f["state"] == state) {
            return engine.detail(flow["id"].as_u64().unwrap()).unwrap();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no flow reached {state}: {:?}", engine.list(""));
}

#[tokio::test(flavor = "multi_thread")]
async fn proxy_end_to_end() {
    let dir = std::env::temp_dir().join(format!("proxydude-test-{}", std::process::id()));
    let signed = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
    let cert: CertificateDer<'static> = signed.cert.der().clone();
    let key = PrivateKeyDer::try_from(signed.signing_key.serialize_der()).unwrap();
    let provider = Arc::new(hudsucker::rustls::crypto::aws_lc_rs::default_provider());
    let mut server = ServerConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert.clone()], key)
        .unwrap();
    server.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];

    let engine = Engine::start(&dir, 0, vec![cert]).await.unwrap();
    let (proxy, plain) = (engine.port(), upstream(None).await);
    let secure = upstream(Some(TlsAcceptor::from(Arc::new(server)))).await;
    assert_eq!(
        fs::metadata(dir.join("ca.key"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );

    // Plain HTTP is forwarded and recorded.
    let out = raw(proxy, get(&format!("http://127.0.0.1:{plain}/a"))).await;
    assert!(out.ends_with("HTTP/1.1 GET /a "), "{out}");
    assert_eq!(wait(&engine, "done").await["status"], 200);

    // Map local, map remote, SSL proxying list.
    let file = dir.join("mock.json");
    fs::write(&file, r#"{"mock":true}"#).unwrap();
    engine
        .set_rules(Rules {
            ssl_hosts: vec!["localhost".into()],
            map_local: vec![MapLocal {
                pattern: "*/mock".into(),
                file: file.display().to_string(),
            }],
            map_remote: vec![MapRemote {
                pattern: "http://old.invalid/*".into(),
                target: format!("http://127.0.0.1:{plain}"),
            }],
            breakpoints: vec![Breakpoint {
                pattern: "*/stop".into(),
                request: false,
                response: true,
            }],
        })
        .unwrap();
    assert!(
        raw(proxy, get("http://old.invalid/mock"))
            .await
            .ends_with(r#"{"mock":true}"#)
    );
    assert!(
        raw(proxy, get("http://old.invalid/moved"))
            .await
            .ends_with("GET /moved ")
    );

    // HTTPS is decrypted, using HTTP/2 on both sides.
    let mut roots = RootCertStore::empty();
    let pem = fs::read(dir.join("ca.pem")).unwrap();
    roots
        .add(
            <CertificateDer as hudsucker::rustls::pki_types::pem::PemObject>::from_pem_slice(&pem)
                .unwrap(),
        )
        .unwrap();
    let mut client = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    client.alpn_protocols = vec![b"h2".to_vec()];
    let mut stream = TcpStream::connect(("127.0.0.1", proxy)).await.unwrap();
    open_tunnel(&mut stream, &format!("localhost:{secure}")).await;
    let tls = TlsConnector::from(Arc::new(client))
        .connect("localhost".try_into().unwrap(), stream)
        .await
        .unwrap();
    let (mut sender, connection) =
        hudsucker::hyper::client::conn::http2::handshake(TokioExecutor::new(), TokioIo::new(tls))
            .await
            .unwrap();
    tokio::spawn(connection);
    let request = Request::get(format!("https://localhost:{secure}/tls"))
        .body(Full::<hudsucker::hyper::body::Bytes>::default())
        .unwrap();
    let response = sender.send_request(request).await.unwrap();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(&body[..], b"HTTP/2.0 GET /tls ");
    assert_eq!(
        wait(&engine, "done").await["url"],
        format!("https://localhost:{secure}/tls")
    );

    // A response breakpoint can rewrite status and body.
    let url = format!("http://127.0.0.1:{plain}/stop");
    let pending = tokio::spawn(raw(proxy, get(&url)));
    let id = wait(&engine, "paused").await["id"].as_u64().unwrap();
    assert!(engine.resume(
        id,
        Edit {
            status: Some(418),
            body: Some("edited".into()),
            ..Edit::default()
        }
    ));
    let out = pending.await.unwrap();
    assert!(
        out.starts_with("HTTP/1.1 418") && out.ends_with("edited"),
        "{out}"
    );

    // Composer goes through the same pipeline.
    engine
        .send(
            "post",
            &format!("http://127.0.0.1:{plain}/sent"),
            vec![],
            "hi".into(),
        )
        .unwrap();
    while engine.list("/sent").is_empty() {
        tokio::task::yield_now().await;
    }
    assert_eq!(
        wait(&engine, "done").await["resBody"],
        "HTTP/1.1 POST /sent hi"
    );

    // Sessions and HAR round-trip.
    for name in ["s.har", "s.proxydude"] {
        let path = dir.join(name);
        engine.export(&path).unwrap();
        engine.clear();
        engine.import(&path).unwrap();
        assert_eq!(engine.list("/sent hi").len(), 1, "{name}");
    }
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn relays_and_records_websocket_messages() {
    let dir = std::env::temp_dir().join(format!("proxydude-ws-{}", std::process::id()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
        while let Some(Ok(message)) = socket.next().await {
            if message.is_text() {
                socket.send(message).await.unwrap();
            }
        }
    });
    let engine = Engine::start(&dir, 0, vec![]).await.unwrap();
    engine
        .set_rules(Rules {
            ssl_hosts: vec!["127.0.0.1".into()],
            ..Rules::default()
        })
        .unwrap();
    let mut stream = TcpStream::connect(("127.0.0.1", engine.port()))
        .await
        .unwrap();
    open_tunnel(&mut stream, &format!("127.0.0.1:{port}")).await;
    let url = format!("ws://127.0.0.1:{port}/chat");
    let (mut socket, _) = tokio_tungstenite::client_async(&url, stream).await.unwrap();
    socket.send(Message::text("ping")).await.unwrap();
    assert_eq!(socket.next().await.unwrap().unwrap(), Message::text("ping"));
    let flow = engine
        .detail(engine.list("")[0]["id"].as_u64().unwrap())
        .unwrap();
    assert_eq!(flow["messages"].as_array().unwrap().len(), 2, "{flow}");
    fs::remove_dir_all(dir).unwrap();
}
