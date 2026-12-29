use crate::{
    Shared,
    flow::{BODY_LIMIT, Edit, Flow, Headers, Message, Paused, State, decode_body, now},
    net::{self, dial},
    process,
    rules::{Rules, any, matches},
    script,
    tee::tee,
};
use http_body_util::BodyExt;
use hudsucker::{
    Body, HttpContext, HttpHandler, RequestOrResponse, WebSocketContext, WebSocketHandler,
    hyper::{
        HeaderMap, Method, Request, Response, StatusCode, Uri,
        header::{
            CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE, HOST, HeaderName, HeaderValue,
            TRANSFER_ENCODING, UPGRADE,
        },
    },
    tokio_tungstenite::tungstenite,
};
use hudsucker::{
    futures::{StreamExt, stream},
    hyper::{self, body::Bytes, http::request::Parts, http::response::Parts as ResponseParts},
};
use hyper_util::rt::TokioIo;
use serde_json::json;
use std::{net::SocketAddr, path::Path, sync::Arc, time::Duration};

const EDIT_LIMIT: usize = 10 * 1024 * 1024;

#[derive(Clone)]
pub struct Handler {
    shared: Arc<Shared>,
    flow: u64,
    response_breakpoint: bool,
    /// Download limit for this response, in kbps.
    limit: u64,
    /// Method and URL of the request, for response rules.
    sent: (String, String),
    /// Told the flow id once the request is recorded (the composer waits on it).
    announce: Option<std::sync::Arc<std::sync::Mutex<Option<tokio::sync::oneshot::Sender<u64>>>>>,
}

fn to_pairs(headers: &HeaderMap) -> Headers {
    headers
        .iter()
        .map(|(k, v)| {
            (
                k.to_string(),
                String::from_utf8_lossy(v.as_bytes()).into_owned(),
            )
        })
        .collect()
}

fn to_map(headers: &Headers) -> Result<HeaderMap, String> {
    let mut map = HeaderMap::new();
    for (name, value) in headers {
        map.append(
            HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| format!("invalid header name: {name}"))?,
            HeaderValue::from_str(value).map_err(|_| format!("invalid value for header {name}"))?,
        );
    }
    Ok(map)
}

fn reply(status: StatusCode, content_type: &str, body: Vec<u8>) -> Response<Body> {
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = status;
    if let Ok(value) = HeaderValue::from_str(content_type) {
        response.headers_mut().insert(CONTENT_TYPE, value);
    }
    response
}

/// Applies an edited body and fixes the framing headers.
fn rebody(
    headers: &mut HeaderMap,
    original: Vec<u8>,
    shown: Option<String>,
    edited: Option<String>,
) -> Body {
    let bytes = match edited {
        Some(text) if Some(&text) != shown.as_ref() => {
            headers.remove(CONTENT_ENCODING);
            text.into_bytes()
        }
        _ => original,
    };
    headers.remove(TRANSFER_ENCODING);
    if !bytes.is_empty() || headers.contains_key(CONTENT_LENGTH) {
        headers.insert(CONTENT_LENGTH, HeaderValue::from(bytes.len()));
    }
    Body::from(bytes)
}

/// A body held for editing, or the untouched stream when it cannot be held.
enum Buffered {
    Whole(Vec<u8>),
    Stream(Body),
}

/// Holds a body for a script or breakpoint. Event streams and bodies over `EDIT_LIMIT`
/// are passed on as they are.
async fn buffer(body: Body, headers: &HeaderMap) -> Result<Buffered, String> {
    let header = |name| headers.get(name).and_then(|v: &HeaderValue| v.to_str().ok());
    if header(CONTENT_TYPE).is_some_and(|t| t.starts_with("text/event-stream"))
        || header(CONTENT_LENGTH).and_then(|l| l.parse::<usize>().ok()).is_some_and(|l| l > EDIT_LIMIT)
    {
        return Ok(Buffered::Stream(body));
    }
    let mut rest = body.into_data_stream();
    let mut held = Vec::new();
    while let Some(chunk) = rest.next().await {
        held.extend_from_slice(&chunk.map_err(|e| format!("reading body: {e}"))?);
        if held.len() > EDIT_LIMIT {
            let read = stream::iter([Ok(Bytes::from(held))]);
            return Ok(Buffered::Stream(Body::from_stream(read.chain(rest))));
        }
    }
    Ok(Buffered::Whole(held))
}

/// Reads a request that is answered locally, keeping what is recorded of it.
async fn drain(body: Body) -> Result<Vec<u8>, String> {
    let mut stream = body.into_data_stream();
    let mut kept = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| format!("reading body: {e}"))?;
        kept.extend_from_slice(&chunk[..chunk.len().min(BODY_LIMIT - kept.len())]);
    }
    Ok(kept)
}

fn percent_decode(path: &str) -> String {
    let bytes = path.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(bytes.len()), 0);
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        match (bytes[i], bytes.get(i + 1).and_then(|&b| hex(b)), bytes.get(i + 2).and_then(|&b| hex(b))) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                i += 3;
            }
            (byte, ..) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The file a request maps to inside a mapped folder; never outside it.
fn local_path(pattern: &str, dir: &str, url: &str) -> Option<std::path::PathBuf> {
    let path_of = |u: &str| {
        let rest = u.split_once("://").map_or(u, |(_, r)| r);
        let path = rest.find('/').map_or("", |i| &rest[i..]);
        percent_decode(path.split(['?', '#']).next().unwrap_or_default())
    };
    let base = path_of(pattern);
    let base = base.split('*').next().unwrap_or_default().trim_end_matches('/');
    let request = path_of(url);
    let mut rel = request.strip_prefix(base)?.trim_start_matches('/').to_string();
    if rel.is_empty() || rel.ends_with('/') {
        rel.push_str("index.html");
    }
    let mut full = std::path::PathBuf::from(dir);
    for part in Path::new(&rel).components() {
        match part {
            std::path::Component::Normal(p) => full.push(p),
            _ => return None,
        }
    }
    let (root, file) = (std::fs::canonicalize(dir).ok()?, std::fs::canonicalize(&full).ok()?);
    file.starts_with(root).then_some(file)
}

fn content_type(file: &str) -> &'static str {
    match Path::new(file)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
    {
        "json" => "application/json",
        "js" => "text/javascript",
        "html" => "text/html",
        "css" => "text/css",
        "txt" => "text/plain",
        "xml" => "application/xml",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        _ => "application/octet-stream",
    }
}

fn map_remote(uri: &Uri, target: &str) -> Result<Uri, String> {
    let target: Uri = target
        .parse()
        .map_err(|_| format!("invalid map remote target: {target}"))?;
    let mut parts = target.clone().into_parts();
    if target.path() == "/" && target.query().is_none() {
        parts.path_and_query = uri.path_and_query().cloned();
    }
    Uri::from_parts(parts).map_err(|e| e.to_string())
}

/// Applies the edited request line, headers and body.
fn edit_request(
    parts: &mut Parts,
    original: Vec<u8>,
    shown: Option<String>,
    edit: Edit,
) -> Result<Body, String> {
    if let Some(method) = edit.method {
        parts.method = method.parse().map_err(|_| "invalid method")?;
    }
    if let Some(url) = edit.url {
        parts.uri = url.parse().map_err(|_| "invalid URL")?;
    }
    if let Some(headers) = edit.headers {
        parts.headers = to_map(&headers)?;
    }
    Ok(rebody(&mut parts.headers, original, shown, edit.body))
}

fn changed(edit: &Edit) -> bool {
    edit.method.is_some() || edit.url.is_some() || edit.status.is_some() || edit.headers.is_some() || edit.body.is_some()
}

fn edit_response(
    parts: &mut ResponseParts,
    original: Vec<u8>,
    shown: Option<String>,
    edit: Edit,
) -> Result<Body, String> {
    if let Some(status) = edit.status {
        parts.status = StatusCode::from_u16(status).map_err(|_| "invalid status")?;
    }
    if let Some(headers) = edit.headers {
        parts.headers = to_map(&headers)?;
    }
    Ok(rebody(&mut parts.headers, original, shown, edit.body))
}

/// Runs the matching scripts' `function` on the message, one after another.
async fn scripted(
    rules: &Rules,
    url: &str,
    function: &'static str,
    args: serde_json::Value,
) -> Result<Option<Edit>, String> {
    let codes: Vec<String> = rules
        .scripts
        .iter()
        .filter(|s| matches(&s.pattern, url))
        .map(|s| s.code.clone())
        .collect();
    if codes.is_empty() {
        return Ok(None);
    }
    tokio::task::spawn_blocking(move || {
        let (mut args, mut result) = (args, None);
        for code in codes {
            if let Some(edit) = script::run(&code, function, args.clone())? {
                let message = &mut args[0];
                if let Some(method) = &edit.method {
                    message["method"] = json!(method);
                }
                if let Some(url) = &edit.url {
                    message["url"] = json!(url);
                }
                if let Some(status) = edit.status {
                    message["status"] = json!(status);
                }
                if let Some(headers) = &edit.headers {
                    message["headers"] = script::header_object(headers);
                }
                if let Some(body) = &edit.body {
                    message["body"] = json!(body);
                }
                result = Some(edit);
            }
        }
        // Later scripts see earlier edits, so the final message is the answer.
        Ok(result.map(|_| script::edit_of(&args[0])))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Slows a body down to `kbps` kilobits per second.
fn throttle(body: Body, kbps: u64) -> Body {
    let rate = (kbps.saturating_mul(1000) / 8).max(1);
    let chunk = (rate / 10).max(1) as usize;
    let state = (body.into_data_stream(), Bytes::new());
    Body::from_stream(stream::unfold(
        state,
        move |(mut body, mut rest)| async move {
            while rest.is_empty() {
                match body.next().await? {
                    Ok(data) => rest = data,
                    Err(e) => return Some((Err(e), (body, rest))),
                }
            }
            let part = rest.split_to(chunk.min(rest.len()));
            tokio::time::sleep(Duration::from_secs_f64(part.len() as f64 / rate as f64)).await;
            Some((Ok(part), (body, rest)))
        },
    ))
}

impl Handler {
    pub fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            flow: 0,
            response_breakpoint: false,
            limit: 0,
            sent: Default::default(),
            announce: None,
        }
    }

    pub fn announcing(mut self, tx: tokio::sync::oneshot::Sender<u64>) -> Self {
        self.announce = Some(Arc::new(std::sync::Mutex::new(Some(tx))));
        self
    }

    pub fn fail(&self, error: String) -> Response<Body> {
        self.shared.store.finish(self.flow, Some(error.clone()));
        reply(
            StatusCode::BAD_GATEWAY,
            "text/plain",
            format!("ProxyDude: {error}").into_bytes(),
        )
    }

    pub async fn request(
        &mut self,
        client: Option<SocketAddr>,
        mut req: Request<Body>,
    ) -> RequestOrResponse {
        if req.method() == Method::CONNECT {
            return self.connect(client, req).await;
        }
        let uri = req.uri().clone();
        let Some(host) = uri.host() else {
            return self.setup_page(req.uri().path()).into();
        };
        let bare = host.trim_start_matches('[').trim_end_matches(']');
        let own = *self.shared.lan_ip.read().unwrap_or_else(|e| e.into_inner());
        let is_self = bare == "127.0.0.1"
            || bare == "localhost"
            || own.is_some_and(|ip| bare == ip.to_string());
        if is_self && uri.scheme_str() != Some("https") && uri.port_u16() == Some(self.shared.port) {
            return self.setup_page(uri.path()).into();
        }
        let port = uri.port_u16().unwrap_or(if uri.scheme_str() == Some("https") { 443 } else { 80 });
        if self.lan_denied(client, host.trim_start_matches('[').trim_end_matches(']'), port).await {
            return reply(StatusCode::FORBIDDEN, "text/plain", b"ProxyDude: local address".to_vec()).into();
        }
        let loopback = ["127.0.0.1", "localhost", "[::1]"].contains(&host);
        if loopback && uri.port_u16() == Some(self.shared.port) {
            return reply(
                StatusCode::LOOP_DETECTED,
                "text/plain",
                b"ProxyDude: request loop".to_vec(),
            )
            .into();
        }
        for name in ["proxy-connection", "proxy-authorization"] {
            req.headers_mut().remove(name);
        }
        let rules = self.shared.rules();
        if rules.no_cache {
            let headers = req.headers_mut();
            for name in ["if-none-match", "if-modified-since"] {
                headers.remove(name);
            }
            headers.insert("cache-control", HeaderValue::from_static("no-cache"));
            headers.insert("pragma", HeaderValue::from_static("no-cache"));
        }
        let url = uri.to_string();
        let blocked = rules.active("block") && any(&rules.block, &url);
        // Pausing and the allow list only stop recording; the rules still apply.
        let recorded = blocked
            || self.shared.recording.load(std::sync::atomic::Ordering::Relaxed)
                && (!rules.active("allow") || rules.allow.is_empty() || any(&rules.allow, &url));
        self.flow = if recorded {
            self.shared.store.add(Flow {
                time: now(),
                method: req.method().to_string(),
                url: uri.to_string(),
                req_headers: to_pairs(req.headers()),
                ..Flow::default()
            })
        } else {
            0
        };
        if let Some(tx) = self.announce.take().and_then(|a| a.lock().ok()?.take()) {
            let _ = tx.send(self.flow);
        }

        if recorded {
            self.identify(client).await;
        }
        if blocked {
            self.shared
                .store
                .update(self.flow, |f| f.status = Some(403));
            self.shared.store.finish(self.flow, Some("blocked".into()));
            return reply(
                StatusCode::FORBIDDEN,
                "text/plain",
                b"ProxyDude: blocked".to_vec(),
            )
            .into();
        }
        if let Some(rule) = rules.throttles.iter().filter(|_| rules.active("throttles")).find(|t| matches(&t.pattern, &url)) {
            self.limit = rule.kbps;
            tokio::time::sleep(Duration::from_millis(rule.latency_ms.min(60_000))).await;
        }

        // Checked per request: pooled connections and WebSockets never reach `dial`.
        if rules.dns_rule(host).is_some_and(|d| d.fail) {
            return self.fail(net::dns_failure(host).to_string()).into();
        }

        if req
            .headers()
            .get(UPGRADE)
            .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"websocket"))
        {
            if let Some(client) = client.filter(|_| recorded) {
                let url = uri.to_string().replacen("http", "ws", 1);
                self.shared
                    .sockets
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert((client, url), self.flow);
            }
            self.shared
                .store
                .update(self.flow, |f| f.status = Some(101));
            self.shared.store.finish(self.flow, None);
            return req.into();
        }

        match self.forward(req).await {
            Ok(outcome) => outcome,
            Err(error) => self.fail(error).into(),
        }
    }

    /// Devices on the network must not reach services on this Mac through the proxy.
    async fn lan_denied(&self, client: Option<SocketAddr>, host: &str, port: u16) -> bool {
        let Some(_) = client.filter(|c| !c.ip().is_loopback()) else {
            return false;
        };
        match tokio::net::lookup_host((host, port)).await {
            Ok(mut addrs) => addrs.any(|a| net::is_local(a.ip())),
            Err(_) => false,
        }
    }

    /// Served to a device that opens the proxy address in a browser: setup steps and the CA.
    fn setup_page(&self, path: &str) -> Response<Body> {
        if path == "/ProxyDude.mobileconfig" {
            return match std::fs::read_to_string(self.shared.dir.join("ca.pem")) {
                Ok(pem) => {
                    let der: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
                    let profile = format!(
                        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\
                         <plist version=\"1.0\"><dict><key>PayloadType</key><string>Configuration</string>\
                         <key>PayloadVersion</key><integer>1</integer>\
                         <key>PayloadIdentifier</key><string>dev.proxydude.ca.profile</string>\
                         <key>PayloadUUID</key><string>6B1F5E52-0C55-4C0B-9A52-0F1D6E7A4A10</string>\
                         <key>PayloadDisplayName</key><string>ProxyDude certificate</string>\
                         <key>PayloadOrganization</key><string>ProxyDude</string>\
                         <key>PayloadDescription</key><string>Installs the ProxyDude root certificate so HTTPS traffic can be inspected.</string>\
                         <key>PayloadContent</key><array><dict>\
                         <key>PayloadType</key><string>com.apple.security.root</string>\
                         <key>PayloadVersion</key><integer>1</integer>\
                         <key>PayloadIdentifier</key><string>dev.proxydude.ca</string>\
                         <key>PayloadUUID</key><string>0E8C1D6F-3A5B-4E7D-8C21-5B7A9D4F2E31</string>\
                         <key>PayloadDisplayName</key><string>ProxyDude Root CA</string>\
                         <key>PayloadContent</key><data>{der}</data></dict></array></dict></plist>"
                    );
                    let mut response =
                        reply(StatusCode::OK, "application/x-apple-aspen-config", profile.into_bytes());
                    response.headers_mut().insert(
                        "content-disposition",
                        HeaderValue::from_static("attachment; filename=\"ProxyDude.mobileconfig\""),
                    );
                    response
                }
                Err(_) => reply(StatusCode::NOT_FOUND, "text/plain", Vec::new()),
            };
        }
        if path == "/ca.pem" || path == "/ca.crt" {
            return match std::fs::read(self.shared.dir.join("ca.pem")) {
                Ok(pem) => {
                    // The certificate type makes iOS and Android offer to install it.
                    let mut response = reply(StatusCode::OK, "application/x-x509-ca-cert", pem);
                    response.headers_mut().insert(
                        "content-disposition",
                        HeaderValue::from_static("attachment; filename=\"ProxyDude.crt\""),
                    );
                    response
                }
                Err(_) => reply(StatusCode::NOT_FOUND, "text/plain", Vec::new()),
            };
        }
        let ip = *self.shared.lan_ip.read().unwrap_or_else(|e| e.into_inner());
        let address = ip.map_or("this Mac's address".into(), |ip| ip.to_string());
        let page = format!(
            "<!doctype html><meta charset=utf-8><meta name=viewport content='width=device-width,initial-scale=1'>\
             <title>ProxyDude</title>\
             <style>body{{font:17px system-ui;margin:0;padding:24px;max-width:34em}}\
             a.b{{display:block;margin:14px 0;padding:16px;border-radius:12px;background:#3b6df6;color:#fff;\
             text-align:center;text-decoration:none;font-weight:600}}a.b.s{{background:#6b7280}}\
             li{{margin:10px 0}}</style>\
             <h1>ProxyDude</h1><p>Install the certificate so HTTPS traffic can be inspected.</p>\
             <a class=b href='/ProxyDude.mobileconfig'>iPhone / iPad: download profile</a>\
             <a class='b s' href='/ca.crt'>Android: download certificate</a>\
             <h3>iPhone / iPad (Safari)</h3><ol><li>Tap the first button, then Allow.</li>\
             <li>Settings > Profile Downloaded > Install.</li>\
             <li>Settings > General > About > Certificate Trust Settings > turn ProxyDude on.</li></ol>\
             <h3>Android</h3><ol><li>Tap the second button; the file is saved to Downloads.</li>\
             <li>Settings > Security > Encryption and credentials > Install a certificate > CA certificate > Install anyway.</li>\
             <li>Pick ProxyDude.crt from Downloads.</li></ol>\
             <p style='color:#6b7280'>Wi-Fi proxy: {address}, port {port}. Apps that only trust system certificates will not be decrypted.</p>",
            port = self.shared.port
        );
        reply(StatusCode::OK, "text/html; charset=utf-8", page.into_bytes())
    }

    /// Records the client's app name. Looked up once per connection, before forwarding,
    /// while the client's socket is still open.
    async fn identify(&self, client: Option<SocketAddr>) {
        let Some(client) = client else { return };
        if !client.ip().is_loopback() {
            // Another device: name it by address.
            self.shared.store.update(self.flow, |f| f.app = Some(client.ip().to_string()));
            return;
        }
        let cached = self
            .shared
            .apps
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&client)
            .cloned();
        let name = match cached {
            Some(name) => name,
            None => {
                let name = tokio::task::spawn_blocking(move || process::name(client))
                    .await
                    .ok()
                    .flatten();
                let mut apps = self.shared.apps.lock().unwrap_or_else(|e| e.into_inner());
                if apps.len() >= 1000 {
                    apps.clear();
                }
                apps.insert(client, name.clone());
                name
            }
        };
        self.shared.store.update(self.flow, |f| f.app = name);
    }

    /// Hosts in the SSL list are left to hudsucker to decrypt; others are tunnelled here.
    async fn connect(
        &mut self,
        client: Option<SocketAddr>,
        mut req: Request<Body>,
    ) -> RequestOrResponse {
        let Some(authority) = req.uri().authority().cloned() else {
            return reply(StatusCode::BAD_REQUEST, "text/plain", Vec::new()).into();
        };
        let host = authority
            .host()
            .trim_start_matches('[')
            .trim_end_matches(']');
        let port = authority.port_u16().unwrap_or(443);
        if self.lan_denied(client, host, port).await {
            return reply(StatusCode::FORBIDDEN, "text/plain", Vec::new()).into();
        }
        let rules = self.shared.rules();
        let urls = [
            format!("https://{}/", authority.host()),
            format!("https://{authority}/"),
        ];
        let blocked = rules.active("block") && urls.iter().any(|u| any(&rules.block, u));
        if !blocked && rules.ssl_on(host) {
            return req.into();
        }
        let visible =
            blocked
            || self.shared.recording.load(std::sync::atomic::Ordering::Relaxed)
                && (!rules.active("allow") || rules.allow.is_empty() || urls.iter().any(|u| any(&rules.allow, u)));
        let flow = Flow {
            time: now(),
            method: "CONNECT".into(),
            url: format!("https://{authority}"),
            req_headers: to_pairs(req.headers()),
            state: State::Tunnel,
            ..Flow::default()
        };
        self.flow = if visible {
            self.shared.store.add(flow)
        } else {
            0
        };
        self.identify(client).await;
        if blocked {
            self.shared.store.finish(self.flow, Some("blocked".into()));
            return reply(StatusCode::FORBIDDEN, "text/plain", Vec::new()).into();
        }
        let mut remote = match dial(&rules, host, port).await {
            Ok(remote) => remote,
            Err(e) => return self.fail(e.to_string()).into(),
        };
        // The name may resolve differently than it did for the check above.
        if client.is_some_and(|c| !c.ip().is_loopback())
            && let Err(e) = net::guard(&rules, host, port, &remote)
        {
            return self.fail(e.to_string()).into();
        }
        self.shared.note_peer(host, port, &remote);
        tokio::spawn(async move {
            if let Ok(upgraded) = hyper::upgrade::on(&mut req).await {
                let _ =
                    tokio::io::copy_bidirectional(&mut TokioIo::new(upgraded), &mut remote).await;
            }
        });
        Response::new(Body::empty()).into()
    }

    async fn forward(&mut self, req: Request<Body>) -> Result<RequestOrResponse, String> {
        let store = &self.shared.store;
        let id = self.flow;
        let url = req.uri().to_string();
        let rules = self.shared.rules();
        let stops: Vec<_> = rules
            .breakpoints
            .iter()
            .filter(|b| rules.active("breakpoints") && b.enabled && b.scope.hit(&b.pattern, req.method().as_str(), &url))
            .collect();
        // An unrecorded request is not on screen, so it cannot be paused.
        self.response_breakpoint = id != 0 && stops.iter().any(|b| b.response);
        let (mut parts, mut body) = req.into_parts();

        if rules.active("scripts") && rules.scripts.iter().any(|s| matches(&s.pattern, &url)) {
            body = match buffer(body, &parts.headers).await? {
                Buffered::Whole(original) => {
                    let headers = to_pairs(&parts.headers);
                    let shown = decode_body(&original, &headers);
                    let message = json!([{ "method": parts.method.as_str(), "url": url,
                        "headers": script::header_object(&headers), "body": shown }]);
                    let edit = scripted(&rules, &url, "onRequest", message)
                        .await?
                        .unwrap_or_default();
                    store.update(id, |f| f.edits.push("Script".into()));
                    edit_request(&mut parts, original, shown, edit)?
                }
                Buffered::Stream(stream) => {
                    store.update(id, |f| f.edits.push("Script skipped".into()));
                    stream
                }
            };
        }

        if id != 0 && stops.iter().any(|b| b.request) {
            body = match buffer(body, &parts.headers).await? {
                Buffered::Whole(original) => {
                    let headers = to_pairs(&parts.headers);
                    let shown = decode_body(&original, &headers);
                    let paused = Paused {
                        phase: "request",
                        method: parts.method.to_string(),
                        url: parts.uri.to_string(),
                        status: None,
                        headers,
                        body: shown.clone(),
                    };
                    let edit = store.pause(id, paused).await;
                    if edit.abort {
                        return Err("aborted at breakpoint".into());
                    }
                    if changed(&edit) {
                        store.update(id, |f| f.edits.push("Breakpoint".into()));
                    }
                    edit_request(&mut parts, original, shown, edit)?
                }
                Buffered::Stream(stream) => {
                    store.update(id, |f| f.edits.push("Breakpoint skipped".into()));
                    stream
                }
            };
        }
        store.update(id, |f| {
            f.method = parts.method.to_string();
            f.url = parts.uri.to_string();
            f.req_headers = to_pairs(&parts.headers);
        });
        self.sent = (parts.method.to_string(), parts.uri.to_string());

        let url = parts.uri.to_string();
        if let Some(mock) = rules.mocks.iter().find(|m| rules.active("mocks") && m.enabled && m.scope.hit(&m.pattern, parts.method.as_str(), &url)) {
            store.update(id, |f| f.edits.push("Mock".into()));
            let sent = drain(body).await?;
            store.update(id, |f| f.set_req_body(sent));
            let mut headers = to_map(&mock.headers)?;
            for name in [CONTENT_LENGTH, TRANSFER_ENCODING, CONTENT_ENCODING] {
                headers.remove(name);
            }
            headers.insert(CONTENT_LENGTH, HeaderValue::from(mock.body.len()));
            let mut response = Response::new(Body::from(mock.body.clone()));
            *response.status_mut() =
                StatusCode::from_u16(mock.status).map_err(|_| "invalid mock status")?;
            *response.headers_mut() = headers;
            if mock.delay_ms > 0 {
                tokio::time::sleep(Duration::from_millis(mock.delay_ms.min(60_000))).await;
            }
            return Ok(self.response(response).await.into());
        }
        if let Some(rule) = rules.map_local.iter().find(|r| rules.active("mapLocal") && r.enabled && r.scope.hit(&r.pattern, parts.method.as_str(), &url)) {
            store.update(id, |f| f.edits.push("Map Local".into()));
            let sent = drain(body).await?;
            store.update(id, |f| f.set_req_body(sent));
            if rule.delay_ms > 0 {
                tokio::time::sleep(Duration::from_millis(rule.delay_ms.min(60_000))).await;
            }
            let response = if !rule.message.is_empty() {
                let (status, headers, text) = crate::rules::parse_message(&rule.message);
                let length = text.len();
                let mut response = reply(StatusCode::from_u16(status).unwrap_or(StatusCode::OK), "text/plain", text.into_bytes());
                if headers.iter().any(|(n, _)| n.eq_ignore_ascii_case("content-type")) {
                    response.headers_mut().remove(CONTENT_TYPE);
                }
                for (name, value) in headers {
                    if let (Ok(n), Ok(v)) = (HeaderName::from_bytes(name.as_bytes()), HeaderValue::from_str(&value))
                        && !["content-length", "transfer-encoding", "content-encoding"].contains(&n.as_str())
                    {
                        response.headers_mut().append(n, v);
                    }
                }
                response.headers_mut().insert(CONTENT_LENGTH, HeaderValue::from(length));
                response
            } else if rule.dir {
                match local_path(&rule.pattern, &rule.file, &url) {
                    Some(file) => match tokio::fs::read(&file).await {
                        Ok(bytes) => reply(StatusCode::OK, content_type(&file.to_string_lossy()), bytes),
                        Err(_) => reply(StatusCode::NOT_FOUND, "text/plain", b"not found in the mapped folder".to_vec()),
                    },
                    None => reply(StatusCode::NOT_FOUND, "text/plain", b"not found in the mapped folder".to_vec()),
                }
            } else {
                let file = tokio::fs::read(&rule.file)
                    .await
                    .map_err(|e| format!("map local {}: {e}", rule.file))?;
                reply(StatusCode::OK, content_type(&rule.file), file)
            };
            return Ok(self.response(response).await.into());
        }
        if let Some(rule) = rules.map_remote.iter().find(|r| rules.active("mapRemote") && r.enabled && r.scope.hit(&r.pattern, parts.method.as_str(), &url)) {
            parts.uri = map_remote(&parts.uri, &rule.target)?;
            store.update(id, |f| f.edits.push("Map Remote".into()));
            parts.headers.remove(HOST);
        }

        store.update(id, |f| f.req_ms = Some(now().saturating_sub(f.time)));
        let shared = self.shared.clone();
        let body = tee(body, move |kept, _, _| {
            shared.store.update(id, |f| f.set_req_body(kept))
        });
        Ok(Request::from_parts(parts, body).into())
    }

    pub async fn response(&mut self, res: Response<Body>) -> Response<Body> {
        if self.flow == 0 && self.sent.0.is_empty() {
            return res;
        }
        let id = self.flow;
        self.shared.store.update(id, |f| {
            f.latency.get_or_insert(now().saturating_sub(f.time));
        });
        let (mut parts, mut body) = res.into_parts();

        let rules = self.shared.rules();
        if rules.no_cache {
            for name in ["etag", "last-modified", "expires"] {
                parts.headers.remove(name);
            }
            parts.headers.insert("cache-control", HeaderValue::from_static("no-store"));
        }
        let (method, url) = self.sent.clone();
        if rules.active("scripts") && rules.scripts.iter().any(|s| matches(&s.pattern, &url)) {
            body = match buffer(body, &parts.headers).await {
                Ok(Buffered::Whole(original)) => {
                    let headers = to_pairs(&parts.headers);
                    let shown = decode_body(&original, &headers);
                    let message = json!([
                        { "status": parts.status.as_u16(), "headers": script::header_object(&headers), "body": shown },
                        { "method": method, "url": url },
                    ]);
                    let edit = scripted(&rules, &url, "onResponse", message).await;
                    self.shared.store.update(id, |f| f.edits.push("Script".into()));
                    match edit.and_then(|e| edit_response(&mut parts, original, shown, e.unwrap_or_default())) {
                        Ok(body) => body,
                        Err(error) => return self.fail(error),
                    }
                }
                Ok(Buffered::Stream(stream)) => {
                    self.shared.store.update(id, |f| f.edits.push("Script skipped".into()));
                    stream
                }
                Err(error) => return self.fail(error),
            };
        }

        if self.response_breakpoint {
            body = match buffer(body, &parts.headers).await {
                Ok(Buffered::Whole(original)) => {
                    let headers = to_pairs(&parts.headers);
                    let shown = decode_body(&original, &headers);
                    let paused = Paused {
                        phase: "response",
                        method: String::new(),
                        url: String::new(),
                        status: Some(parts.status.as_u16()),
                        headers,
                        body: shown.clone(),
                    };
                    let edit = self.shared.store.pause(id, paused).await;
                    if edit.abort {
                        return self.fail("aborted at breakpoint".into());
                    }
                    if changed(&edit) {
                        self.shared.store.update(id, |f| f.edits.push("Breakpoint".into()));
                    }
                    match edit_response(&mut parts, original, shown, edit) {
                        Ok(body) => body,
                        Err(error) => return self.fail(error),
                    }
                }
                Ok(Buffered::Stream(stream)) => {
                    self.shared.store.update(id, |f| f.edits.push("Breakpoint skipped".into()));
                    stream
                }
                Err(error) => return self.fail(error),
            };
        }

        self.shared.store.update(id, |f| {
            f.status = Some(parts.status.as_u16());
            f.res_headers = to_pairs(&parts.headers);
        });
        let shared = self.shared.clone();
        let body = tee(body, move |kept, size, error| {
            shared.store.update(id, |f| {
                f.set_res_body(kept);
                f.size = size;
            });
            shared.store.finish(id, error);
        });
        let body = if self.limit > 0 {
            throttle(body, self.limit)
        } else {
            body
        };
        Response::from_parts(parts, body)
    }
}

impl HttpHandler for Handler {
    async fn handle_request(&mut self, ctx: &HttpContext, req: Request<Body>) -> RequestOrResponse {
        self.request(Some(ctx.client_addr), req).await
    }

    async fn handle_response(&mut self, _ctx: &HttpContext, res: Response<Body>) -> Response<Body> {
        self.response(res).await
    }

    async fn handle_error(
        &mut self,
        _ctx: &HttpContext,
        err: hyper_util::client::legacy::Error,
    ) -> Response<Body> {
        let cause = std::error::Error::source(&err)
            .map(|e| format!(": {e}"))
            .unwrap_or_default();
        self.fail(format!("{err}{cause}"))
    }
}

impl WebSocketHandler for Handler {
    async fn handle_message(
        &mut self,
        ctx: &WebSocketContext,
        message: tungstenite::Message,
    ) -> Option<tungstenite::Message> {
        let (from_client, key) = match ctx {
            WebSocketContext::ClientToServer { src, dst, .. } => (true, (*src, dst.to_string())),
            WebSocketContext::ServerToClient { src, dst, .. } => (false, (*dst, src.to_string())),
        };
        let id = self
            .shared
            .sockets
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .copied();
        let text = match &message {
            tungstenite::Message::Text(text) => Some(text.chars().take(65_536).collect()),
            tungstenite::Message::Binary(data) => Some(format!("(binary, {} bytes)", data.len())),
            _ => None,
        };
        if let (Some(id), Some(text)) = (id, text) {
            self.shared.store.message(
                id,
                Message {
                    from_client,
                    time: now(),
                    text,
                },
            );
        }
        Some(message)
    }
}
