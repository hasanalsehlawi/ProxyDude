use crate::{
    Shared,
    flow::{Edit, Flow, Headers, Message, Paused, State, decode_body, now},
    rules::matches,
    tee::tee,
};
use http_body_util::{BodyExt, Limited};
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
use std::{net::SocketAddr, path::Path, sync::Arc};

const EDIT_LIMIT: usize = 10 * 1024 * 1024;

#[derive(Clone)]
pub struct Handler {
    shared: Arc<Shared>,
    flow: u64,
    response_breakpoint: bool,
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

async fn read_all(body: Body) -> Result<Vec<u8>, String> {
    let collected = Limited::new(body, EDIT_LIMIT).collect().await;
    Ok(collected
        .map_err(|e| format!("reading body for breakpoint: {e}"))?
        .to_bytes()
        .to_vec())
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

impl Handler {
    pub fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            flow: 0,
            response_breakpoint: false,
        }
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
            return req.into();
        }
        let uri = req.uri().clone();
        let Some(host) = uri.host() else {
            return reply(
                StatusCode::BAD_REQUEST,
                "text/plain",
                b"ProxyDude: not a proxy request".to_vec(),
            )
            .into();
        };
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
        self.flow = self.shared.store.add(Flow {
            time: now(),
            method: req.method().to_string(),
            url: uri.to_string(),
            req_headers: to_pairs(req.headers()),
            ..Flow::default()
        });

        if req
            .headers()
            .get(UPGRADE)
            .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"websocket"))
        {
            if let Some(client) = client {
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

    async fn forward(&mut self, req: Request<Body>) -> Result<RequestOrResponse, String> {
        let store = &self.shared.store;
        let id = self.flow;
        let url = req.uri().to_string();
        let rules = self.shared.rules();
        let stops: Vec<_> = rules
            .breakpoints
            .iter()
            .filter(|b| matches(&b.pattern, &url))
            .collect();
        self.response_breakpoint = stops.iter().any(|b| b.response);
        let (mut parts, mut body) = req.into_parts();

        if stops.iter().any(|b| b.request) {
            let original = read_all(body).await?;
            let headers = to_pairs(&parts.headers);
            let shown = decode_body(&original, &headers);
            let paused = Paused {
                phase: "request",
                method: parts.method.to_string(),
                url,
                status: None,
                headers,
                body: shown.clone(),
            };
            let edit: Edit = store.pause(id, paused).await;
            if edit.abort {
                return Err("aborted at breakpoint".into());
            }
            if let Some(method) = edit.method {
                parts.method = method.parse().map_err(|_| "invalid method")?;
            }
            if let Some(next) = edit.url {
                parts.uri = next.parse().map_err(|_| "invalid URL")?;
            }
            if let Some(headers) = edit.headers {
                parts.headers = to_map(&headers)?;
            }
            body = rebody(&mut parts.headers, original, shown, edit.body);
            store.update(id, |f| {
                f.method = parts.method.to_string();
                f.url = parts.uri.to_string();
                f.req_headers = to_pairs(&parts.headers);
            });
        }

        let url = parts.uri.to_string();
        if let Some(rule) = rules.map_local.iter().find(|r| matches(&r.pattern, &url)) {
            let sent = read_all(body).await?;
            store.update(id, |f| f.req_body = sent);
            let file = tokio::fs::read(&rule.file)
                .await
                .map_err(|e| format!("map local {}: {e}", rule.file))?;
            let response = reply(StatusCode::OK, content_type(&rule.file), file);
            return Ok(self.response(response).await.into());
        }
        if let Some(rule) = rules.map_remote.iter().find(|r| matches(&r.pattern, &url)) {
            parts.uri = map_remote(&parts.uri, &rule.target)?;
            parts.headers.remove(HOST);
        }

        let shared = self.shared.clone();
        let body = tee(body, move |kept, _, _| {
            shared.store.update(id, |f| f.req_body = kept)
        });
        Ok(Request::from_parts(parts, body).into())
    }

    pub async fn response(&mut self, res: Response<Body>) -> Response<Body> {
        if self.flow == 0 {
            return res;
        }
        let id = self.flow;
        let (mut parts, mut body) = res.into_parts();

        if self.response_breakpoint {
            let original = match read_all(body).await {
                Ok(bytes) => bytes,
                Err(error) => return self.fail(error),
            };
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
            if let Some(status) = edit.status {
                match StatusCode::from_u16(status) {
                    Ok(status) => parts.status = status,
                    Err(_) => return self.fail("invalid status".into()),
                }
            }
            if let Some(headers) = edit.headers {
                match to_map(&headers) {
                    Ok(map) => parts.headers = map,
                    Err(error) => return self.fail(error),
                }
            }
            body = rebody(&mut parts.headers, original, shown, edit.body);
        }

        self.shared.store.update(id, |f| {
            f.status = Some(parts.status.as_u16());
            f.res_headers = to_pairs(&parts.headers);
        });
        let shared = self.shared.clone();
        let body = tee(body, move |kept, size, error| {
            shared.store.update(id, |f| {
                f.res_body = kept;
                f.size = size;
            });
            shared.store.finish(id, error);
        });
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

    async fn should_intercept_connect(&mut self, _ctx: &HttpContext, req: &Request<Body>) -> bool {
        let Some(host) = req.uri().host() else {
            return false;
        };
        let host = host.trim_start_matches('[').trim_end_matches(']');
        let listed = self
            .shared
            .rules()
            .ssl_hosts
            .iter()
            .any(|p| matches(p, host));
        if !listed {
            self.shared.store.add(Flow {
                time: now(),
                method: "CONNECT".into(),
                url: format!("https://{}", req.uri()),
                req_headers: to_pairs(req.headers()),
                state: State::Tunnel,
                ..Flow::default()
            });
        }
        listed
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
