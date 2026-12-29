mod ca;
pub mod flow;
mod handler;
mod adb;
mod har;
mod importers;
mod net;
mod process;
mod proto;
pub mod rules;
mod script;
mod serve;
pub mod settings;
mod store;
mod sysproxy;
mod tee;

use flow::{Edit, Flow, Headers, State, decode_body, now};
use handler::Handler;
use http_body_util::BodyExt;
use hudsucker::{
    Body, Proxy, RequestOrResponse,
    hyper::{
        Method, Request, Response, Uri,
        header::{CONTENT_LENGTH, HeaderName, HeaderValue, TRANSFER_ENCODING},
    },
    rustls::{ClientConfig, RootCertStore, crypto::aws_lc_rs, pki_types::CertificateDer},
    tokio_tungstenite::Connector,
};
use hyper_util::{client::legacy::Client, rt::TokioExecutor};
use rules::Rules;
use serde_json::{Value, json};
use settings::Settings;
use std::{
    collections::{BTreeMap, HashMap},
    fs, io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex, RwLock},
};
use std::os::unix::fs::OpenOptionsExt;
use store::Store;
use tokio::{net::TcpListener, runtime::Handle, task::JoinHandle};

pub struct Shared {
    store: Store,
    rules: RwLock<Arc<Rules>>,
    /// WebSocket (client, URL) to flow id.
    sockets: Mutex<HashMap<(SocketAddr, String), u64>>,
    port: u16,
    dir: PathBuf,
    /// The Mac's address on the network while LAN access is on.
    lan_ip: RwLock<Option<IpAddr>>,
    /// Server address last connected for each host and port.
    peers: Mutex<HashMap<String, String>>,
    /// App name by client connection.
    apps: Mutex<HashMap<SocketAddr, Option<String>>>,
    /// When false, requests pass through without being recorded.
    recording: std::sync::atomic::AtomicBool,
}

impl Shared {
    fn peer_key(host: &str, port: u16) -> String {
        format!("{}:{port}", host.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase())
    }

    fn note_peer(&self, host: &str, port: u16, stream: &tokio::net::TcpStream) {
        let Ok(addr) = stream.peer_addr() else { return };
        let mut peers = self.peers.lock().unwrap_or_else(|e| e.into_inner());
        if peers.len() >= 2000 {
            peers.clear();
        }
        peers.insert(Self::peer_key(host, port), addr.ip().to_string());
    }

    fn rules(&self) -> Arc<Rules> {
        self.rules.read().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

type HttpsConnector = hyper_rustls::HttpsConnector<net::Dialer>;

/// Runs one request that did not come through hudsucker (composer, reverse proxy).
async fn perform(
    mut handler: Handler,
    client: Client<HttpsConnector, Body>,
    request: Request<Body>,
) -> Response<Body> {
    match handler.request(None, request).await {
        RequestOrResponse::Response(response) => response,
        RequestOrResponse::Request(request) => match client.request(request).await {
            Ok(response) => handler.response(response.map(Body::from)).await,
            Err(e) => handler.fail(e.to_string()),
        },
    }
}

pub struct Engine {
    shared: Arc<Shared>,
    client: Client<HttpsConnector, Body>,
    dir: PathBuf,
    /// Reverse proxy and SOCKS listeners by (port, is SOCKS).
    listeners: Mutex<HashMap<(u16, bool), JoinHandle<()>>>,
    runtime: Handle,
    tls: ClientConfig,
    /// Stops the LAN listener when sent or dropped.
    lan: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    /// Problems found at startup that did not stop it.
    pub warnings: Vec<String>,
    /// Held while running, so a second copy leaves this one's system proxy alone.
    _lock: fs::File,
}

/// Accepted range for the memory limit on captured traffic, in megabytes.
const MEMORY_LIMITS: std::ops::RangeInclusive<u64> = 64..=16 * 1024;

fn saved_limit(dir: &Path) -> u64 {
    fs::read_to_string(dir.join("memory-limit"))
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .filter(|mb| MEMORY_LIMITS.contains(mb))
        .unwrap_or(store::DEFAULT_LIMIT_MB)
}

/// Imported files may hold more requests than are kept from live traffic.
const MAX_IMPORT: usize = 10_000;

fn connector(shared: &Arc<Shared>, tls: &ClientConfig, remote: bool) -> HttpsConnector {
    hyper_rustls::HttpsConnectorBuilder::new()
        .with_tls_config(tls.clone())
        .https_or_http()
        .enable_http1()
        .enable_http2()
        .wrap_connector(net::Dialer { shared: shared.clone(), remote })
}

/// Replaces a file in one step, readable by the owner only.
fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    let mut file = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
    io::Write::write_all(&mut file, bytes)?;
    file.sync_all()?;
    fs::rename(tmp, path)
}

/// Reverse proxy and SOCKS ports the rules ask for, as (port, is SOCKS).
fn ports(rules: &Rules) -> Vec<(u16, bool)> {
    let socks = (rules.socks_port != 0).then_some((rules.socks_port, true));
    rules.reverse.iter().map(|r| (r.port, false)).chain(socks).collect()
}

/// Runs a proxy on `listener` until `stop` fires.
fn serve_proxy(
    shared: &Arc<Shared>,
    https: &HttpsConnector,
    tls: &ClientConfig,
    listener: TcpListener,
    stop: impl Future<Output = ()> + Send + 'static,
) -> io::Result<()> {
    let proxy = Proxy::builder()
        .with_listener(listener)
        .with_ca(ca::load(&shared.dir)?)
        .with_http_connector(https.clone())
        .with_http_handler(Handler::new(shared.clone()))
        .with_websocket_handler(Handler::new(shared.clone()))
        .with_websocket_connector(Connector::Rustls(Arc::new(tls.clone())))
        .with_graceful_shutdown(stop)
        .build()
        .map_err(io::Error::other)?;
    tokio::spawn(async move {
        if let Err(e) = proxy.start().await {
            eprintln!("proxy stopped: {e}");
        }
    });
    Ok(())
}

/// The first bytes of a binary body (base64), for the hex view. Text bodies need none.
fn sample(body: &[u8], headers: &Headers) -> Option<String> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let bytes = flow::decode_bytes(body, headers)?;
    (String::from_utf8(bytes.clone()).is_err()).then(|| STANDARD.encode(&bytes[..bytes.len().min(64 * 1024)]))
}

/// An image body as a data URL, for display. Other types have no preview.
fn preview(body: &[u8], headers: &Headers) -> Option<String> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let mime = flow::header(headers, "content-type")?.split(';').next()?.trim().to_ascii_lowercase();
    const IMAGES: [&str; 9] = [
        "image/png", "image/jpeg", "image/gif", "image/webp", "image/bmp", "image/x-icon",
        "image/vnd.microsoft.icon", "image/svg+xml", "image/avif",
    ];
    if !IMAGES.contains(&mime.as_str()) {
        return None;
    }
    let bytes = flow::decode_bytes(body, headers).filter(|b| !b.is_empty())?;
    Some(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}

/// The address of the interface that reaches the network. Connecting a UDP socket sends nothing.
fn outbound_ip() -> Option<IpAddr> {
    let socket = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    Some(socket.local_addr().ok()?.ip()).filter(|ip| !ip.is_loopback() && !ip.is_unspecified())
}

fn summary(f: &Flow) -> Value {
    json!({ "id": f.id, "time": f.time, "method": f.method, "url": f.url, "status": f.status,
            "size": f.size, "duration": f.duration, "state": f.state, "messages": f.messages.len(), "app": f.app, "color": f.color,
            "type": flow::header(&f.res_headers, "content-type"),
            "reqSize": f.req_size, "resSize": f.res_size, "reqWire": f.req_body.len(),
            "latency": f.latency, "reqMs": f.req_ms, "edits": f.edits, "comment": f.comment, "gql": f.gql, "origin": f.origin })
}

impl Engine {
    /// Starts the proxy on loopback. Must be called inside a Tokio runtime.
    /// `extra_roots` are trusted for upstream TLS in addition to the system's.
    pub async fn start(
        dir: &Path,
        port: u16,
        extra_roots: Vec<CertificateDer<'static>>,
    ) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        let lock = fs::File::create(dir.join("lock"))?;
        // After an update restart, the old process may still be exiting.
        let mut tries = 0;
        while lock.try_lock().is_err() {
            if tries == 20 {
                return Err(io::Error::other("ProxyDude is already running"));
            }
            tries += 1;
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        // Undo a system proxy left behind by a crash, before anything below can fail.
        if let Err(e) = sysproxy::disable(&dir.join("sysproxy.json")) {
            eprintln!("could not restore the system proxy: {e}");
        }
        ca::load(dir)?; // creates the CA on first run

        let mut roots = RootCertStore::empty();
        roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
        roots.add_parsable_certificates(extra_roots);
        let provider = Arc::new(aws_lc_rs::default_provider());
        let tls = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(io::Error::other)?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
        let (rules, warning) = Rules::load(&dir.join("rules.json"));
        let shared = Arc::new(Shared {
            store: Store::default(),
            rules: RwLock::new(Arc::new(rules)),
            sockets: Mutex::default(),
            apps: Mutex::default(),
            recording: std::sync::atomic::AtomicBool::new(true),
            port: listener.local_addr()?.port(),
            dir: dir.into(),
            lan_ip: RwLock::default(),
            peers: Mutex::default(),
        });
        let https = connector(&shared, &tls, false);

        serve_proxy(&shared, &https, &tls, listener, std::future::pending())?;
        let client = Client::builder(TokioExecutor::new()).build(https.clone());
        let mut engine = Self {
            shared,
            client,
            dir: dir.into(),
            listeners: Mutex::default(),
            runtime: Handle::current(),
            tls,
            lan: Mutex::default(),
            warnings: warning.into_iter().collect(),
            _lock: lock,
        };
        engine.shared.store.set_limit(saved_limit(dir));
        // A port taken by something else must not stop the proxy from starting.
        match engine.listen(&engine.rules()) {
            Ok(failed) => engine.warnings.extend(failed),
            Err(e) => engine.warnings.push(e),
        }
        Ok(engine)
    }

    /// Whether Wi-Fi access was on when the app last ran, to ask before turning it on again.
    pub fn lan_remembered(&self) -> bool {
        self.dir.join("lan").exists()
    }

    /// The Mac's LAN address while other devices may connect.
    pub fn lan(&self) -> Option<IpAddr> {
        *self.shared.lan_ip.read().unwrap_or_else(|e| e.into_inner())
    }

    /// Lets other devices on the network use the proxy (off by default).
    /// Only the proxy port opens; reverse proxy and SOCKS ports stay on loopback.
    pub async fn set_lan(&self, on: bool) -> Result<(), String> {
        let mut lan = self.lan.lock().unwrap_or_else(|e| e.into_inner());
        let marker = self.dir.join("lan");
        if !on {
            let _ = fs::remove_file(&marker);
            lan.take();
            *self.shared.lan_ip.write().unwrap_or_else(|e| e.into_inner()) = None;
            return Ok(());
        }
        if lan.is_some() {
            return Ok(());
        }
        let ip = outbound_ip().ok_or("no network connection found")?;
        let stop = self.listen_lan(ip)?;
        let _ = fs::write(&marker, b"");
        *lan = Some(stop);
        *self.shared.lan_ip.write().unwrap_or_else(|e| e.into_inner()) = Some(ip);
        Ok(())
    }

    /// Moves Wi-Fi access to the Mac's new address after the network changes. Only private
    /// (home or office) addresses are followed, so a change never exposes the proxy publicly.
    /// On failure the old address stays and the next call tries again.
    pub async fn follow_lan(&self) {
        let mut lan = self.lan.lock().unwrap_or_else(|e| e.into_inner());
        if lan.is_none() {
            return;
        }
        let Some(ip) = outbound_ip().filter(|ip| Some(*ip) != self.lan()) else { return };
        if !matches!(ip, IpAddr::V4(v4) if v4.is_private() || v4.is_link_local()) {
            return;
        }
        if let Ok(stop) = self.listen_lan(ip) {
            *lan = Some(stop); // dropping the old sender closes the old listener
            *self.shared.lan_ip.write().unwrap_or_else(|e| e.into_inner()) = Some(ip);
        }
    }

    /// Serves the proxy on a LAN address until the returned sender is dropped.
    fn listen_lan(&self, ip: IpAddr) -> Result<tokio::sync::oneshot::Sender<()>, String> {
        let listener = std::net::TcpListener::bind((ip, self.port()))
            .and_then(|l| l.set_nonblocking(true).map(|_| l))
            .and_then(TcpListener::from_std)
            .map_err(|e| format!("{ip}:{}: {e}", self.port()))?;
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let https = connector(&self.shared, &self.tls, true);
        serve_proxy(&self.shared, &https, &self.tls, listener, async {
            let _ = stopped.await;
        })
        .map_err(|e| e.to_string())?;
        Ok(stop)
    }

    /// The setup page address as a QR code (SVG), for a phone camera.
    /// A QR code of the setup page, or of the iPhone profile download when `ios`.
    pub fn setup_qr(&self, ios: bool) -> Result<String, String> {
        let ip = self.lan().ok_or("Wi-Fi access is off")?;
        let url = format!("http://{ip}:{}/{}", self.port(), if ios { "ProxyDude.mobileconfig" } else { "" });
        let code = qrcode::QrCode::new(url).map_err(|e| e.to_string())?;
        Ok(code.render::<qrcode::render::svg::Color>().min_dimensions(200, 200).build())
    }

    pub fn recording(&self) -> bool {
        self.shared.recording.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn set_recording(&self, on: bool) {
        self.shared.recording.store(on, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn port(&self) -> u16 {
        self.shared.port
    }

    pub fn list(&self, query: &str) -> Vec<Value> {
        self.list_columns(query, &[], &[])
    }

    /// The list, with the server address and the chosen header values for each request.
    pub fn list_columns(&self, query: &str, req: &[String], res: &[String]) -> Vec<Value> {
        let peers = self.shared.peers.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let headers = |list: &[String], from: &Headers| -> Value {
            list.iter()
                .map(|name| {
                    let value = from.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone());
                    (name.clone(), json!(value))
                })
                .collect::<serde_json::Map<_, _>>()
                .into()
        };
        self.shared.store.filter(query, |f| {
            let mut value = summary(f);
            let uri: Option<Uri> = f.url.parse().ok();
            if let Some(uri) = uri.as_ref().filter(|u| u.host().is_some()) {
                let port = uri.port_u16().unwrap_or(if uri.scheme_str() == Some("http") { 80 } else { 443 });
                value["serverIp"] = json!(peers.get(&Shared::peer_key(uri.host().unwrap_or_default(), port)));
            }
            if !req.is_empty() || !res.is_empty() {
                value["h"] = json!({ "req": headers(req, &f.req_headers), "res": headers(res, &f.res_headers) });
            }
            value
        })
    }

    /// Header names seen so far, for the column picker.
    pub fn header_names(&self) -> Value {
        let names = self.shared.store.filter("", |f| {
            let lower = |h: &Headers| h.iter().map(|(k, _)| k.to_ascii_lowercase()).collect::<Vec<_>>();
            (lower(&f.req_headers), lower(&f.res_headers))
        });
        let req: std::collections::BTreeSet<String> = names.iter().flat_map(|(r, _)| r.clone()).collect();
        let res: std::collections::BTreeSet<String> = names.iter().flat_map(|(_, r)| r.clone()).collect();
        json!({ "req": req.into_iter().take(500).collect::<Vec<_>>(), "res": res.into_iter().take(500).collect::<Vec<_>>() })
    }

    pub fn set_comment(&self, id: u64, comment: String) {
        let comment = comment.chars().take(2000).collect();
        self.shared.store.update(id, |f| f.comment = comment);
    }

    pub fn detail(&self, id: u64) -> Option<Value> {
        let f = self.shared.store.get(id)?;
        let mut value = summary(&f);
        value["error"] = json!(f.error);
        value["paused"] = json!(f.paused);
        value["messages"] = json!(f.messages);
        value["reqHeaders"] = json!(f.req_headers);
        value["reqBody"] = json!(decode_body(&f.req_body, &f.req_headers));
        value["resHeaders"] = json!(f.res_headers);
        value["resBody"] = json!(decode_body(&f.res_body, &f.res_headers));
        let proto = |body: &[u8], headers: &Headers| {
            proto::decode(body, flow::header(headers, "content-type")?)
        };
        value["reqBytes"] = json!(sample(&f.req_body, &f.req_headers));
        value["resBytes"] = json!(sample(&f.res_body, &f.res_headers));
        value["resTruncated"] = json!(f.res_body.len() >= flow::BODY_LIMIT && f.size > f.res_body.len()
            || flow::cut_short(&f.res_body, &f.res_headers));
        value["reqPreview"] = json!(preview(&f.req_body, &f.req_headers));
        value["resPreview"] = json!(preview(&f.res_body, &f.res_headers));
        value["reqProto"] = json!(proto(&f.req_body, &f.req_headers));
        value["resProto"] = json!(proto(&f.res_body, &f.res_headers));
        Some(value)
    }

    pub fn clear(&self) {
        self.shared.store.clear();
    }

    pub fn resume(&self, id: u64, edit: Edit) -> bool {
        self.shared.store.resume(id, edit)
    }

    pub fn rules(&self) -> Arc<Rules> {
        self.shared.rules()
    }

    fn validate(&self, rules: &Rules) -> Result<(), String> {
        let http = |target: &str| {
            let uri: Option<Uri> = target.parse().ok();
            uri.is_some_and(|u| matches!(u.scheme_str(), Some("http" | "https")))
        };
        if !rules.map_remote.iter().all(|r| http(&r.target))
            || !rules.reverse.iter().all(|r| http(&r.target))
        {
            return Err("targets must be http(s) URLs".into());
        }
        for d in &rules.dns {
            if !d.address.is_empty() && d.address.parse::<IpAddr>().is_err() {
                return Err("DNS override address must be an IP address".into());
            }
            if d.address.is_empty() && d.delay_ms == 0 && !d.fail {
                return Err("a DNS rule needs an IP address, a delay or a failure".into());
            }
            if d.delay_ms > 60_000 {
                return Err("the DNS delay can be at most 60000 ms".into());
            }
        }
        for (scope, pattern) in rules
            .mocks
            .iter()
            .map(|r| (&r.scope, &r.pattern))
            .chain(rules.map_local.iter().map(|r| (&r.scope, &r.pattern)))
            .chain(rules.map_remote.iter().map(|r| (&r.scope, &r.pattern)))
            .chain(rules.breakpoints.iter().map(|r| (&r.scope, &r.pattern)))
        {
            scope.check(pattern)?;
        }
        for mock in &rules.mocks {
            if !(100..=599).contains(&mock.status) {
                return Err("mock status must be between 100 and 599".into());
            }
            for (name, value) in &mock.headers {
                if HeaderName::from_bytes(name.as_bytes()).is_err()
                    || HeaderValue::from_str(value).is_err()
                {
                    return Err(format!("invalid mock header: {name}"));
                }
            }
        }
        if let Some((_, proxy)) = net::upstream(rules).map_err(|e| e.to_string())?
            && [
                format!("127.0.0.1:{}", self.port()),
                format!("localhost:{}", self.port()),
            ]
            .contains(&proxy)
        {
            return Err("the upstream proxy cannot be ProxyDude itself".into());
        }
        Ok(())
    }

    pub fn export_settings(&self, path: &Path, preferences: BTreeMap<String, String>) -> Result<(), String> {
        Settings::new(self.rules().as_ref().clone(), preferences).write(path)
    }

    /// Reads and checks a settings file without applying it; `set_rules` does that.
    pub fn read_settings(&self, path: &Path) -> Result<Settings, String> {
        let settings = Settings::read(path)?;
        self.validate(&settings.rules)?;
        Ok(settings)
    }

    /// Opens and closes the reverse proxy and SOCKS ports to match the rules.
    /// A port that was already asked for and cannot be opened is reported, not an error,
    /// so it does not take the other ports or later rule changes with it.
    fn listen(&self, rules: &Rules) -> Result<Vec<String>, String> {
        let wanted = ports(rules);
        let known = ports(&self.rules());
        let mut failed = Vec::new();
        let mut listeners = self.listeners.lock().unwrap_or_else(|e| e.into_inner());
        let _guard = self.runtime.enter();
        let mut opened = Vec::new();
        for &(port, socks) in wanted.iter().filter(|key| !listeners.contains_key(key)) {
            let bind = || -> io::Result<TcpListener> {
                let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
                listener.set_nonblocking(true)?;
                TcpListener::from_std(listener)
            };
            match bind() {
                Ok(listener) => opened.push(((port, socks), listener)),
                Err(e) if known.contains(&(port, socks)) => failed.push(format!("port {port}: {e}")),
                Err(e) => return Err(format!("port {port}: {e}")),
            }
        }
        listeners.retain(|key, task| {
            let keep = wanted.contains(key);
            if !keep {
                task.abort();
            }
            keep
        });
        for ((port, socks), listener) in opened {
            let task = if socks {
                tokio::spawn(serve::socks(listener, self.port()))
            } else {
                tokio::spawn(serve::reverse(
                    listener,
                    self.shared.clone(),
                    self.client.clone(),
                    port,
                ))
            };
            listeners.insert((port, socks), task);
        }
        Ok(failed)
    }

    pub fn set_rules(&self, rules: Rules) -> Result<(), String> {
        self.validate(&rules)?;
        self.listen(&rules)?;
        let bytes = serde_json::to_vec_pretty(&rules).map_err(|e| e.to_string())?;
        if let Err(e) = write_private(&self.dir.join("rules.json"), &bytes) {
            let _ = self.listen(&self.rules()); // back to the ports of the rules still in force
            return Err(e.to_string());
        }
        *self.shared.rules.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(rules);
        Ok(())
    }

    /// Composer and repeat: sends a request through the same rules as proxied traffic.
    fn build(method: &str, url: &str, headers: Headers, body: Body) -> Result<Request<Body>, String> {
        let method: Method = method.to_uppercase().parse().map_err(|_| "invalid method")?;
        let uri: Uri = url.parse().map_err(|_| "invalid URL")?;
        if !matches!(uri.scheme_str(), Some("http" | "https")) {
            return Err("URL must be http(s)".into());
        }
        let mut builder = Request::builder().method(method).uri(uri);
        for (name, value) in headers {
            let framing = [CONTENT_LENGTH.as_str(), TRANSFER_ENCODING.as_str(), "host"];
            if !name.starts_with(':') && !framing.iter().any(|f| name.eq_ignore_ascii_case(f)) {
                builder = builder.header(name, value);
            }
        }
        builder.body(body).map_err(|e| e.to_string())
    }

    pub fn send(
        &self,
        method: &str,
        url: &str,
        headers: Headers,
        body: impl Into<Body>,
    ) -> Result<(), String> {
        let request = Self::build(method, url, headers, body.into())?;
        let response = perform(Handler::new(self.shared.clone()), self.client.clone(), request);
        self.runtime.spawn(async move {
            // Draining records the body.
            let _ = response.await.into_body().collect().await;
        });
        Ok(())
    }

    /// Like `send`, and returns the recorded request's id (0 when it is not recorded).
    pub async fn compose(
        &self,
        method: &str,
        url: &str,
        headers: Headers,
        body: impl Into<Body>,
    ) -> Result<u64, String> {
        let request = Self::build(method, url, headers, body.into())?;
        let (tx, rx) = tokio::sync::oneshot::channel();
        let handler = Handler::new(self.shared.clone()).announcing(tx);
        let response = perform(handler, self.client.clone(), request);
        self.runtime.spawn(async move {
            let _ = response.await.into_body().collect().await;
        });
        Ok(tokio::time::timeout(std::time::Duration::from_secs(5), rx).await.ok().and_then(Result::ok).unwrap_or(0))
    }

    /// Sends a recorded request again, byte for byte.
    /// Returns the id of the new request (0 when it is not recorded).
    pub async fn repeat(&self, id: u64) -> Result<u64, String> {
        self.request_bytes(id)?;
        let f = self.shared.store.get(id).ok_or("not found")?;
        let new = self.compose(&f.method, &f.url, f.req_headers, f.req_body).await?;
        self.inherit(new, id);
        Ok(new)
    }

    /// The request body exactly as it was sent, still content-encoded.
    pub fn request_bytes(&self, id: u64) -> Result<Vec<u8>, String> {
        let f = self.shared.store.get(id).ok_or("not found")?;
        if f.req_body.len() >= flow::BODY_LIMIT {
            return Err("the request body was too large to keep, so it cannot be repeated".into());
        }
        Ok(f.req_body)
    }

    /// A request sent from an existing one stays under the same device and opened file, marked "Repeated".
    pub fn inherit(&self, new: u64, from: u64) {
        let Some((app, origin)) = self.shared.store.get(from).map(|f| (f.app, f.origin)) else { return };
        self.shared.store.update(new, |f| {
            f.app = app;
            f.origin = origin;
            f.edits.push("Repeated".into());
        });
    }

    /// Installs the root CA in the booted iOS Simulator.
    pub fn trust_simulator(&self) -> Result<(), String> {
        let output = Command::new("/usr/bin/xcrun")
            .args(["simctl", "keychain", "booted", "add-root-cert"])
            .arg(self.dir.join("ca.pem"))
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() {
            return Ok(());
        }
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }

    /// Megabytes of bodies kept in memory before the oldest captures are dropped.
    pub fn memory_limit(&self) -> u64 {
        saved_limit(&self.dir)
    }

    pub fn set_memory_limit(&self, megabytes: u64) -> Result<(), String> {
        if !MEMORY_LIMITS.contains(&megabytes) {
            return Err("the memory limit must be between 64 MB and 16 GB".into());
        }
        write_private(&self.dir.join("memory-limit"), megabytes.to_string().as_bytes()).map_err(|e| e.to_string())?;
        self.shared.store.set_limit(megabytes);
        Ok(())
    }

    /// Saves the traffic as a ProxyDude session, or as HAR for other tools.
    /// `ids` limits the export to those requests.
    /// Whether traffic is kept on disk between runs.
    pub fn keep_history(&self) -> bool {
        self.dir.join("keep-history").exists()
    }

    pub fn set_keep_history(&self, on: bool) -> Result<(), String> {
        if on {
            fs::write(self.dir.join("keep-history"), b"").map_err(|e| e.to_string())?;
            self.save_history()
        } else {
            let _ = fs::remove_file(self.dir.join("keep-history"));
            let _ = fs::remove_file(self.dir.join("history.proxydude"));
            Ok(())
        }
    }

    /// Writes the current traffic for the next launch (owner-only), when kept.
    pub fn save_history(&self) -> Result<(), String> {
        if !self.keep_history() {
            return Ok(());
        }
        let flows = self.shared.store.filter("", Flow::clone);
        let bytes = serde_json::to_vec(&json!({ "proxydude": 1, "flows": flows })).map_err(|e| e.to_string())?;
        write_private(&self.dir.join("history.proxydude"), &bytes).map_err(|e| e.to_string())
    }

    /// Reloads the traffic kept by the last run.
    pub fn restore_history(&self) {
        if !self.keep_history() {
            return;
        }
        let Ok(bytes) = fs::read(self.dir.join("history.proxydude")) else { return };
        let Ok(mut value) = serde_json::from_slice::<Value>(&bytes) else { return };
        let Ok(flows) = serde_json::from_value::<Vec<Flow>>(value["flows"].take()) else { return };
        for mut flow in flows {
            if matches!(flow.state, State::Paused | State::Pending) {
                flow.state = State::Error;
            }
            self.shared.store.add(flow);
        }
    }

    pub fn export(&self, path: &Path, ids: Option<&[u64]>) -> Result<(), String> {
        let mut flows = self.shared.store.filter("", Flow::clone);
        if let Some(ids) = ids {
            flows.retain(|f| ids.contains(&f.id));
        }
        let value = if path.extension().is_some_and(|e| e == "har") {
            har::export(&flows)
        } else {
            json!({ "proxydude": 1, "flows": flows })
        };
        let bytes = serde_json::to_vec(&value).map_err(|e| e.to_string())?;
        fs::write(path, bytes).map_err(|e| e.to_string())
    }

    /// The request or response body as bytes, without its content encoding.
    pub fn body(&self, id: u64, response: bool) -> Result<Vec<u8>, String> {
        let f = self.shared.store.get(id).ok_or("not found")?;
        let (body, headers) = if response {
            (&f.res_body, &f.res_headers)
        } else {
            (&f.req_body, &f.req_headers)
        };
        if body.len() >= flow::BODY_LIMIT {
            return Err("the body was too large to keep in full".into());
        }
        Ok(flow::decode_bytes(body, headers).unwrap_or_else(|| body.clone()))
    }

    pub fn set_color(&self, id: u64, color: Option<String>) -> Result<(), String> {
        if color.as_deref().is_some_and(|c| !flow::COLORS.contains(&c)) {
            return Err("unknown colour".into());
        }
        self.shared.store.update(id, |f| f.color = color);
        Ok(())
    }

    pub fn delete(&self, id: u64) {
        self.shared.store.delete(id);
    }

    pub fn import(&self, path: &Path) -> Result<(), String> {
        let bytes = fs::read(path).map_err(|e| e.to_string())?;
        let flows = match serde_json::from_slice::<Value>(&bytes) {
            Ok(mut value) if value.is_object() => {
                if value["proxydude"] == 1 {
                    serde_json::from_value(value["flows"].take()).map_err(|e| e.to_string())?
                } else {
                    har::import(&value)?
                }
            }
            _ => importers::parse(&bytes)?,
        };
        if flows.is_empty() {
            let kind = if bytes.starts_with(b"PK") { "archive" } else if bytes.starts_with(b"{") { "JSON object" } else { "other" };
            return Err(format!("No requests were found in this file ({} bytes, {kind}).", bytes.len()));
        }
        if flows.len() > MAX_IMPORT {
            return Err(format!("This file has {} requests; up to {MAX_IMPORT} can be opened.", flows.len()));
        }
        let origin = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        for mut flow in flows {
            flow.origin.clone_from(&origin);
            if matches!(flow.state, State::Paused | State::Pending) {
                flow.state = State::Error;
            }
            if flow.time == 0 {
                flow.time = now();
            }
            self.shared.store.add(flow);
        }
        Ok(())
    }

    pub fn adb_devices(&self) -> Result<Vec<Value>, String> {
        Ok(adb::devices()?
            .into_iter()
            .map(|d| json!({ "serial": d.serial, "label": d.label, "state": d.state }))
            .collect())
    }

    pub fn adb_setup(&self, serial: &str) -> Result<(), String> {
        adb::setup(serial, self.port(), &self.dir.join("ca.pem"))
    }

    pub fn adb_clear(&self, serial: &str) -> Result<(), String> {
        adb::clear(serial, self.port())
    }

    pub fn set_system_proxy(&self, on: bool) -> Result<(), String> {
        let backup = self.dir.join("sysproxy.json");
        let result = if on {
            sysproxy::enable(&backup, self.port())
        } else {
            sysproxy::disable(&backup)
        };
        result.map_err(|e| e.to_string())
    }

    /// "off", "on", "overridden" when something changed the settings we made, or "bypassed"
    /// when they are intact but the active connection (usually a VPN) does not use them.
    pub fn system_proxy_state(&self) -> &'static str {
        if !self.system_proxy() {
            "off"
        } else if !sysproxy::active(self.port()) {
            "overridden"
        } else if outbound_ip().is_some() && sysproxy::in_effect(self.port()) == Some(false) {
            "bypassed"
        } else {
            "on"
        }
    }

    pub fn system_proxy(&self) -> bool {
        self.dir.join("sysproxy.json").exists()
    }

    /// Trusts the root CA for this user; macOS asks them to confirm.
    pub fn trust_ca(&self) -> Result<(), String> {
        let home = std::env::var("HOME").map_err(|e| e.to_string())?;
        let status = Command::new("/usr/bin/security")
            .args(["add-trusted-cert", "-r", "trustRoot", "-k"])
            .arg(format!("{home}/Library/Keychains/login.keychain-db"))
            .arg(self.dir.join("ca.pem"))
            .status()
            .map_err(|e| e.to_string())?;
        status
            .success()
            .then_some(())
            .ok_or_else(|| "the certificate was not trusted".into())
    }
}

#[cfg(test)]
mod lan_tests {
    use super::*;

    #[tokio::test(flavor = "multi_thread")]
    async fn wifi_access_follows_a_new_address() {
        // Needs a private network address; there is nothing to check without one.
        let Some(ip @ IpAddr::V4(v4)) = outbound_ip() else { return };
        if !v4.is_private() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("proxydude-lan-{}", std::process::id()));
        let engine = Engine::start(&dir, 0, vec![]).await.unwrap();
        // As if Wi-Fi access was turned on while the Mac had another address.
        let (stop, _old) = tokio::sync::oneshot::channel();
        *engine.lan.lock().unwrap() = Some(stop);
        *engine.shared.lan_ip.write().unwrap() = Some("10.255.255.1".parse().unwrap());
        engine.follow_lan().await;
        assert_eq!(engine.lan(), Some(ip));
        std::net::TcpStream::connect((ip, engine.port())).unwrap();
        fs::remove_dir_all(dir).unwrap();
    }
}
