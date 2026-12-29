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
    rules::{Breakpoint, Dns, MapLocal, MapRemote, Mock, Reverse, Rules, Script, Throttle},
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

/// The newest flow matching `query`, once there are `count` of them and it has finished.
async fn wait_for(engine: &Engine, query: &str, count: usize) -> Value {
    for _ in 0..300 {
        let list = engine.list(query);
        if list.len() >= count && let Some(f) = list.last().filter(|f| f["state"] != "pending") {
            return engine.detail(f["id"].as_u64().unwrap()).unwrap();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no result for {query}: {:?}", engine.list(query));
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

    // The client's app is identified, even when the connection is short-lived.
    assert!(wait(&engine, "done").await["app"].is_string());

    // Map local, map remote, SSL proxying list.
    let file = dir.join("mock.json");
    fs::write(&file, r#"{"mock":true}"#).unwrap();
    engine
        .set_rules(Rules {
            ssl_hosts: vec!["localhost".into()],
            map_local: vec![MapLocal {
                enabled: true,
                scope: Default::default(),
                pattern: "*/mock".into(),
                file: file.display().to_string(),
                dir: false,
                message: String::new(),
                delay_ms: 0,
            }],
            map_remote: vec![MapRemote {
                enabled: true,
                scope: Default::default(),
                pattern: "http://old.invalid/*".into(),
                target: format!("http://127.0.0.1:{plain}"),
            }],
            breakpoints: vec![Breakpoint {
                enabled: true,
                scope: Default::default(),
                pattern: "*/stop".into(),
                request: false,
                response: true,
            }],
            ..Rules::default()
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

    // Repeating a decrypted HTTPS flow, and composing an HTTPS request, both reach the server.
    let tls_id = engine.list("/tls")[0]["id"].as_u64().unwrap();
    assert_ne!(engine.repeat(tls_id).await.unwrap(), 0);
    let repeated = wait_for(&engine, "/tls", 2).await;
    assert_eq!(repeated["status"], 200, "{repeated}");
    assert_eq!(repeated["app"], engine.detail(tls_id).unwrap()["app"]);
    assert_eq!(repeated["edits"][0], "Repeated");
    assert!(repeated["resBody"].as_str().unwrap().ends_with("GET /tls "), "{repeated}");
    let composed = engine
        .compose("GET", &format!("https://localhost:{secure}/composed"), vec![], String::new())
        .await
        .unwrap();
    assert_ne!(composed, 0);
    let composed = wait_for(&engine, "/composed", 1).await;
    assert_eq!(composed["status"], 200, "{composed}");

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
            "hi",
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
        engine.export(&path, None).unwrap();
        engine.clear();
        engine.import(&path).unwrap();
        assert_eq!(engine.list("/sent hi").len(), 1, "{name}");
    }

    // A repeat from an opened file is listed with that file.
    let imported = engine.list("/sent hi")[0]["id"].as_u64().unwrap();
    let repeated = engine.repeat(imported).await.unwrap();
    assert_eq!(engine.detail(repeated).unwrap()["origin"], "s.proxydude");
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

#[tokio::test(flavor = "multi_thread")]
async fn traffic_rules_and_extra_listeners() {
    let dir = std::env::temp_dir().join(format!("proxydude-rules-{}", std::process::id()));
    let engine = Engine::start(&dir, 0, vec![]).await.unwrap();
    let (proxy, plain) = (engine.port(), upstream(None).await);
    let free = || {
        std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    };
    let (reverse, socks) = (free(), free());
    let script = r#"
        function onRequest(r) { r.body = r.body + '-scripted'; return r }
        function onResponse(res) { res.status = 201; return res }"#;
    engine
        .set_rules(Rules {
            block: vec!["*/blocked".into()],
            mocks: vec![Mock {
                enabled: true,
                scope: Default::default(),
                pattern: "*/mocked*".into(),
                status: 202,
                headers: vec![("x-mock".into(), "1".into())],
                body: "fake".into(),
                delay_ms: 0,
            }],
            throttles: vec![Throttle {
                pattern: "*/slow".into(),
                latency_ms: 200,
                kbps: 0,
            }],
            dns: vec![
                Dns { host: "spoofed.invalid".into(), address: "127.0.0.1".into(), delay_ms: 0, fail: false },
                Dns { host: "down.invalid".into(), address: String::new(), delay_ms: 0, fail: true },
            ],
            scripts: vec![Script {
                pattern: "*/script".into(),
                code: script.into(),
            }],
            reverse: vec![Reverse {
                port: reverse,
                target: format!("http://127.0.0.1:{plain}"),
            }],
            socks_port: socks,
            ..Rules::default()
        })
        .unwrap();

    assert!(
        raw(proxy, get("http://a.invalid/blocked"))
            .await
            .starts_with("HTTP/1.1 403")
    );
    let out = raw(proxy, get("http://nowhere.invalid/mocked?x=1")).await;
    assert!(
        out.starts_with("HTTP/1.1 202")
            && out.to_lowercase().contains("x-mock: 1")
            && out.ends_with("fake"),
        "{out}"
    );
    let out = raw(proxy, get("http://down.invalid/x")).await;
    assert!(out.starts_with("HTTP/1.1 502") && out.contains("simulated"), "{out}");
    let started = std::time::Instant::now();
    assert!(
        raw(proxy, get(&format!("http://spoofed.invalid:{plain}/slow")))
            .await
            .ends_with("GET /slow ")
    );
    assert!(started.elapsed() >= Duration::from_millis(200));
    let out = raw(proxy, get(&format!("http://127.0.0.1:{plain}/script"))).await;
    assert!(
        out.starts_with("HTTP/1.1 201") && out.ends_with("GET /script -scripted"),
        "{out}"
    );

    let direct =
        format!("GET /reversed HTTP/1.1\r\nHost: 127.0.0.1:{reverse}\r\nConnection: close\r\n\r\n");
    assert!(raw(reverse, direct).await.ends_with("GET /reversed "));
    assert!(
        raw(reverse, get("/rebound"))
            .await
            .starts_with("HTTP/1.1 403")
    );

    // Highlight, export a selection, save a body, delete.
    let id = engine.list("/script")[0]["id"].as_u64().unwrap();
    engine.set_color(id, Some("red".into())).unwrap();
    assert!(engine.set_color(id, Some("pink".into())).is_err());
    assert_eq!(engine.list("/script")[0]["color"], "red");
    assert_eq!(
        engine.body(id, true).unwrap(),
        b"HTTP/1.1 GET /script -scripted"
    );
    let har = dir.join("one.har");
    engine.export(&har, Some(&[id])).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(&har).unwrap()).unwrap()["log"]["entries"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // Repeat resends the original bytes.
    let id = engine.list("/script")[0]["id"].as_u64().unwrap();
    assert_ne!(engine.repeat(id).await.unwrap(), 0);
    while engine.list("/script").len() < 2 {
        tokio::task::yield_now().await;
    }

    // SOCKS5 to a tunnelled (not decrypted) destination.
    let mut stream = TcpStream::connect(("127.0.0.1", socks)).await.unwrap();
    stream
        .write_all(&[5, 1, 0, 5, 1, 0, 1, 127, 0, 0, 1])
        .await
        .unwrap();
    stream.write_all(&plain.to_be_bytes()).await.unwrap();
    let mut reply = [0; 12];
    stream.read_exact(&mut reply).await.unwrap();
    assert_eq!(reply[3], 0);
    stream.write_all(get("/socks").as_bytes()).await.unwrap();
    let mut out = String::new();
    stream.read_to_string(&mut out).await.unwrap();
    assert!(out.ends_with("GET /socks "), "{out}");

    // Chained through a second ProxyDude as the upstream proxy.
    let other = Engine::start(&dir.join("other"), 0, vec![]).await.unwrap();
    engine
        .set_rules(Rules {
            upstream: format!("http://127.0.0.1:{}", other.port()),
            ..Rules::default()
        })
        .unwrap();
    assert!(
        raw(proxy, get(&format!("http://127.0.0.1:{plain}/chained")))
            .await
            .ends_with("GET /chained ")
    );
    assert_eq!(other.list("/chained").len(), 1);
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn lan_access_is_opt_in_and_cannot_reach_this_mac() {
    let dir = std::env::temp_dir().join(format!("proxydude-lan-{}", std::process::id()));
    let engine = Engine::start(&dir, 0, vec![]).await.unwrap();
    assert!(engine.lan().is_none());
    let up = upstream(None).await;
    if engine.set_lan(true).await.is_err() {
        eprintln!("SKIPPED: no network interface");
        return;
    }
    let ip = engine.lan().unwrap();
    // A LAN client is refused loopback targets, here via the loopback-bound upstream.
    let lan = TcpStream::connect((ip, engine.port())).await;
    let mut lan = lan.unwrap();
    // The connection comes from the LAN address, which counts as another device.
    lan.write_all(format!("GET http://127.0.0.1:{up}/x HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut buf = vec![0; 512];
    let n = lan.read(&mut buf).await.unwrap();
    assert!(String::from_utf8_lossy(&buf[..n]).contains("403"), "{}", String::from_utf8_lossy(&buf[..n]));
    // The setup page serves the CA.
    let page = raw(engine.port(), "GET /ca.crt HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n".into()).await;
    assert!(page.contains("BEGIN CERTIFICATE"));
    let page = raw(engine.port(), "GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n".into()).await;
    assert!(page.contains("download profile") && page.contains("/ca.crt"));
    // A phone that already uses the proxy asks for the setup page with an absolute URI.
    let port = engine.port();
    let proxied = raw(port, format!("GET http://{ip}:{port}/ProxyDude.mobileconfig HTTP/1.1\r\nHost: {ip}:{port}\r\nConnection: close\r\n\r\n")).await;
    assert!(proxied.contains("com.apple.security.root") && proxied.contains("x-apple-aspen-config"), "{proxied}");
    assert!(engine.setup_qr(false).unwrap().contains("<svg") && engine.setup_qr(true).unwrap().contains("<svg"));
    engine.set_lan(false).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(TcpStream::connect((ip, engine.port())).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn local_rules_use_method_regex_folder_and_message() {
    use proxydude_core::rules::Scope;
    let dir = std::env::temp_dir().join(format!("proxydude-local-{}", std::process::id()));
    let site = dir.join("site");
    fs::create_dir_all(site.join("sub")).unwrap();
    fs::write(site.join("index.html"), "<h1>home</h1>").unwrap();
    fs::write(site.join("sub/a.json"), r#"{"a":1}"#).unwrap();
    fs::write(dir.join("secret.txt"), "secret").unwrap();
    let engine = Engine::start(&dir, 0, vec![]).await.unwrap();
    let proxy = engine.port();
    let local = |pattern: &str, scope: Scope, message: &str, dir: bool| MapLocal {
        enabled: true,
        scope,
        pattern: pattern.into(),
        file: if dir { site.display().to_string() } else { String::new() },
        dir,
        message: message.into(),
        delay_ms: 0,
    };
    engine
        .set_rules(Rules {
            map_local: vec![
                local("http://x.invalid/posted", Scope { method: "POST".into(), ..Scope::default() }, "HTTP/1.1 201 Created\nx-a: 1\n\n{\"ok\":true}", false),
                local(r"^http://x\.invalid/v\d+/user$", Scope { regex: true, ..Scope::default() }, "regex hit", false),
                local("http://x.invalid/static/*", Scope::default(), "", true),
            ],
            ..Rules::default()
        })
        .unwrap();
    // The POST-only rule ignores GET (the request falls through to a DNS failure).
    let miss = raw(proxy, get("http://x.invalid/posted")).await;
    assert!(!miss.contains(r#"{"ok":true}"#), "{miss}");
    let post = raw(proxy, "POST http://x.invalid/posted HTTP/1.1\r\nHost: x.invalid\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into()).await;
    assert!(post.starts_with("HTTP/1.1 201") && post.to_lowercase().contains("x-a: 1") && post.ends_with(r#"{"ok":true}"#), "{post}");
    assert!(raw(proxy, get("http://x.invalid/v2/user")).await.ends_with("regex hit"));
    assert!(raw(proxy, get("http://x.invalid/static/")).await.ends_with("<h1>home</h1>"));
    assert!(raw(proxy, get("http://x.invalid/static/sub/a.json")).await.ends_with(r#"{"a":1}"#));
    let escape = raw(proxy, get("http://x.invalid/static/../secret.txt")).await;
    assert!(escape.starts_with("HTTP/1.1 404") && !escape.contains("secret"), "{escape}");
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn traffic_is_kept_across_restarts_only_when_asked() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("proxydude-keep-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let har = dir.join("in.har");
    let first = Engine::start(&dir, 0, vec![]).await.unwrap();
    fs::write(&har, r#"{"log":{"version":"1.2","entries":[{"startedDateTime":"2024-01-01T00:00:00.000Z","time":5,"request":{"method":"GET","url":"http://a.invalid/x","headers":[]},"response":{"status":200,"headers":[],"content":{"size":0,"mimeType":"text/plain"}}}]}}"#).unwrap();
    first.import(&har).unwrap();
    assert_eq!(first.list("").len(), 1);
    // Off: nothing is written.
    first.save_history().unwrap();
    assert!(!dir.join("history.proxydude").exists());
    first.set_keep_history(true).unwrap();
    let mode = fs::metadata(dir.join("history.proxydude")).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    drop(first);
    let second = Engine::start(&dir, 0, vec![]).await.unwrap();
    second.restore_history();
    assert_eq!(second.list("").len(), 1);
    second.set_keep_history(false).unwrap();
    assert!(!dir.join("history.proxydude").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn recording_can_be_paused_without_blocking_traffic() {
    let dir = std::env::temp_dir().join(format!("proxydude-rec-{}", std::process::id()));
    let engine = Engine::start(&dir, 0, vec![]).await.unwrap();
    let up = upstream(None).await;
    let url = format!("http://127.0.0.1:{up}/x");
    engine.set_recording(false);
    let reply = raw(engine.port(), format!("GET {url} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")).await;
    assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
    assert!(engine.list("").is_empty());
    engine.set_recording(true);
    raw(engine.port(), format!("GET {url} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")).await;
    wait_for(&engine, "", 1).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn bad_rules_and_busy_ports_do_not_stop_the_proxy() {
    let dir = std::env::temp_dir().join(format!("proxydude-start-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("rules.json"), "{").unwrap();
    let engine = Engine::start(&dir, 0, vec![]).await.unwrap();
    assert!(!engine.warnings.is_empty());
    assert!(dir.join("rules.invalid.json").exists());
    assert!(Engine::start(&dir, 0, vec![]).await.is_err(), "a second instance");
    drop(engine);

    let busy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let up = upstream(None).await;
    let reverse = |port| Reverse { port, target: format!("http://127.0.0.1:{up}") };
    let rules = Rules {
        reverse: vec![reverse(busy.local_addr().unwrap().port()), reverse(free)],
        ..Rules::default()
    };
    fs::write(dir.join("rules.json"), serde_json::to_vec(&rules).unwrap()).unwrap();
    let engine = Engine::start(&dir, 0, vec![]).await.unwrap();
    assert_eq!(engine.warnings.len(), 1);
    let direct = format!("GET /r HTTP/1.1\r\nHost: 127.0.0.1:{free}\r\nConnection: close\r\n\r\n");
    assert!(raw(free, direct).await.ends_with("GET /r "));
    // Other rules can still be saved while that port is busy.
    engine.set_rules(Rules { no_cache: true, ..rules }).unwrap();
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn rules_keep_bodies_headers_and_apply_when_not_recording() {
    let dir = std::env::temp_dir().join(format!("proxydude-keepall-{}", std::process::id()));
    fs::create_dir_all(dir.join("site")).unwrap();
    fs::write(dir.join("site/a b.txt"), "spaced").unwrap();
    let engine = Engine::start(&dir, 0, vec![]).await.unwrap();
    let (proxy, up) = (engine.port(), upstream(None).await);
    let local = |pattern: &str, file: String, message: &str| MapLocal {
        enabled: true,
        scope: Default::default(),
        pattern: pattern.into(),
        dir: message.is_empty(),
        file,
        message: message.into(),
        delay_ms: 0,
    };
    engine
        .set_rules(Rules {
            map_local: vec![
                local("http://x.invalid/bare", String::new(), "HTTP/1.1 200 OK\n\nbody"),
                local("http://x.invalid/cookies", String::new(), "HTTP/1.1 200 OK\nSet-Cookie: a=1\nSet-Cookie: b=2\n\n"),
                local("http://x.invalid/site/*", dir.join("site").display().to_string(), ""),
            ],
            scripts: vec![Script {
                pattern: "*/big".into(),
                code: "function onRequest(r) { r.body = 'gone'; return r }".into(),
            }],
            ..Rules::default()
        })
        .unwrap();
    engine.set_recording(false);
    assert!(raw(proxy, get("http://x.invalid/bare")).await.ends_with("\r\n\r\nbody"));
    let cookies = raw(proxy, get("http://x.invalid/cookies")).await.to_lowercase();
    assert!(cookies.contains("set-cookie: a=1") && cookies.contains("set-cookie: b=2"), "{cookies}");
    assert!(raw(proxy, get("http://x.invalid/site/a%20b.txt")).await.ends_with("spaced"));
    // A body too large to edit passes through whole.
    let body = "x".repeat(11 << 20);
    let out = raw(proxy, format!("POST http://127.0.0.1:{up}/big HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())).await;
    assert!(out.starts_with("HTTP/1.1 200") && out.ends_with(&body), "{}", &out[..200.min(out.len())]);
    assert!(engine.list("").is_empty());
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn imports_larger_than_the_live_limit_are_kept() {
    let dir = std::env::temp_dir().join(format!("proxydude-import-{}", std::process::id()));
    let engine = Engine::start(&dir, 0, vec![]).await.unwrap();
    let entry = r#"{"request":{"method":"GET","url":"http://a.invalid/x","headers":[{"name":":authority","value":"a.invalid"}]},"response":{"status":200,"headers":[],"content":{}}}"#;
    let har = dir.join("big.har");
    fs::write(&har, format!(r#"{{"log":{{"entries":[{}]}}}}"#, vec![entry; 1500].join(","))).unwrap();
    engine.import(&har).unwrap();
    assert_eq!(engine.list("").len(), 1500);
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_leftover_system_proxy_is_undone_even_when_startup_fails() {
    let dir = std::env::temp_dir().join(format!("proxydude-restore-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    // A service that no longer exists, so no setting on this Mac is changed.
    let backup = dir.join("sysproxy.json");
    fs::write(&backup, r#"[{"service":"ProxyDude test (none)","kind":"webproxy","enabled":false,"server":"","port":""}]"#).unwrap();
    let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    assert!(Engine::start(&dir, held.local_addr().unwrap().port(), vec![]).await.is_err());
    assert!(!backup.exists());
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn imported_har_keeps_time_and_size_repeats_and_exports_binary() {
    let dir = std::env::temp_dir().join(format!("proxydude-har-{}", std::process::id()));
    let engine = Engine::start(&dir, 0, vec![]).await.unwrap();
    let up = upstream(None).await;
    let har = dir.join("in.har");
    fs::write(&har, format!(r#"{{"log":{{"entries":[{{"startedDateTime":"2024-01-01T00:00:01.000Z",
        "request":{{"method":"GET","url":"http://127.0.0.1:{up}/h2","headers":[{{"name":":authority","value":"x"}},{{"name":":method","value":"GET"}}]}},
        "response":{{"status":200,"headers":[],"content":{{"text":"AP/+","encoding":"base64"}}}}}}]}}}}"#)).unwrap();
    engine.import(&har).unwrap();
    let flow = engine.list("")[0].clone();
    assert_eq!((flow["time"].as_u64(), flow["size"].as_u64()), (Some(1_704_067_201_000), Some(3)), "{flow}");
    assert_ne!(engine.repeat(flow["id"].as_u64().unwrap()).await.unwrap(), 0);
    let out = dir.join("out.har");
    engine.export(&out, Some(&[flow["id"].as_u64().unwrap()])).unwrap();
    let saved: Value = serde_json::from_slice(&fs::read(&out).unwrap()).unwrap();
    assert_eq!(saved["log"]["entries"][0]["response"]["content"]["text"], "AP/+");
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn settings_file_round_trips_and_a_bad_one_changes_nothing() {
    let dir = std::env::temp_dir().join(format!("proxydude-settings-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let engine = Engine::start(&dir, 0, vec![]).await.unwrap();
    let rules = Rules { block: vec!["*ads*".into()], ..Rules::default() };
    engine.set_rules(rules).unwrap();

    let file = dir.join("settings.json");
    fs::write(&file, "old").unwrap();
    engine.export_settings(&file, [("theme".to_string(), "nord".to_string())].into()).unwrap();
    assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    let read = engine.read_settings(&file).unwrap();
    assert_eq!((read.rules.block.as_slice(), read.preferences["theme"].as_str()), (&["*ads*".to_string()][..], "nord"));

    let saved = fs::read(dir.join("rules.json")).unwrap();
    for bad in [
        "not json",
        "{}",
        r#"{"log":{"entries":[]}}"#,
        r#"{"format":"proxydude-settings","version":2,"rules":{}}"#,
        r#"{"format":"proxydude-settings","version":1}"#,
        r#"{"format":"proxydude-settings","version":1,"rules":{"surprise":1}}"#,
        r#"{"format":"proxydude-settings","version":1,"rules":{"mapRemote":[{"pattern":"*","target":"file:///etc/passwd"}]}}"#,
    ] {
        fs::write(&file, bad).unwrap();
        assert!(engine.read_settings(&file).is_err(), "accepted {bad}");
    }
    assert_eq!(fs::read(dir.join("rules.json")).unwrap(), saved);
    assert_eq!(engine.rules().block, ["*ads*"]);

    // A failed write must also close the ports the new rules opened.
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    fs::remove_file(dir.join("rules.json")).unwrap();
    fs::create_dir(dir.join("rules.json")).unwrap();
    let reverse = vec![Reverse { port, target: "http://127.0.0.1:1".into() }];
    assert!(engine.set_rules(Rules { reverse, ..Rules::default() }).is_err());
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_err());
    assert_eq!(engine.rules().block, ["*ads*"]);
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn shows_live_gzip_json() {
    use flate2::{Compression, write::GzEncoder};
    use std::io::Write;

    let json = format!(
        "[{}0]",
        (0..20_000).map(|i| format!("{{\"id\":{i},\"name\":\"müller {i}\"}},")).collect::<String>()
    );
    let mut gzip = GzEncoder::new(Vec::new(), Compression::default());
    gzip.write_all(json.as_bytes()).unwrap();
    let gzip = gzip.finish().unwrap();
    // `/cut` closes the connection halfway through the body.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = [0; 2048];
            let read = stream.read(&mut request).await.unwrap();
            let cut = String::from_utf8_lossy(&request[..read]).contains("/cut");
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                gzip.len()
            );
            stream.write_all(head.as_bytes()).await.unwrap();
            let end = if cut { gzip.len() / 2 } else { gzip.len() };
            stream.write_all(&gzip[..end]).await.unwrap();
        }
    });
    let dir = std::env::temp_dir().join(format!("proxydude-gzip-{}", std::process::id()));
    let engine = Engine::start(&dir, 0, vec![]).await.unwrap();

    for path in ["whole", "cut"] {
        let mut stream = TcpStream::connect(("127.0.0.1", engine.port())).await.unwrap();
        let request = format!(
            "GET http://127.0.0.1:{port}/{path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let _ = stream.read_to_end(&mut Vec::new()).await;
        let flow = wait_for(&engine, &format!("/{path}"), 1).await;
        let body = flow["resBody"].as_str().unwrap_or_else(|| panic!("{path} is binary: {flow}"));
        assert!(json.starts_with(body), "{path}");
        assert_eq!(body.len() == json.len(), path == "whole", "{path}: {}", body.len());
        assert_eq!(flow["resTruncated"], path == "cut", "{path}");
    }
    fs::remove_dir_all(dir).unwrap();
}
