mod ca;
pub mod flow;
mod handler;
mod har;
pub mod rules;
mod store;
mod sysproxy;
mod tee;

use flow::{Edit, Flow, Headers, State, decode_body, now};
use handler::Handler;
use http_body_util::BodyExt;
use hudsucker::{
    Body, Proxy, RequestOrResponse,
    hyper::{
        Method, Request, Uri,
        header::{CONTENT_LENGTH, TRANSFER_ENCODING},
    },
    rustls::{ClientConfig, RootCertStore, crypto::aws_lc_rs, pki_types::CertificateDer},
    tokio_tungstenite::Connector,
};
use hyper_util::{client::legacy::Client, rt::TokioExecutor};
use rules::Rules;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs, io,
    net::{Ipv4Addr, SocketAddr},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex, RwLock},
};
use store::Store;

pub struct Shared {
    store: Store,
    rules: RwLock<Arc<Rules>>,
    /// WebSocket (client, URL) to flow id.
    sockets: Mutex<HashMap<(SocketAddr, String), u64>>,
    port: u16,
}

impl Shared {
    fn rules(&self) -> Arc<Rules> {
        self.rules.read().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

type HttpsConnector =
    hyper_rustls::HttpsConnector<hyper_util::client::legacy::connect::HttpConnector>;

pub struct Engine {
    shared: Arc<Shared>,
    client: Client<HttpsConnector, Body>,
    dir: PathBuf,
}

fn summary(f: &Flow) -> Value {
    json!({ "id": f.id, "time": f.time, "method": f.method, "url": f.url, "status": f.status,
            "size": f.size, "duration": f.duration, "state": f.state, "messages": f.messages.len(),
            "type": flow::header(&f.res_headers, "content-type") })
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
        let authority = ca::load(dir)?;

        let mut roots = RootCertStore::empty();
        roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
        roots.add_parsable_certificates(extra_roots);
        let provider = Arc::new(aws_lc_rs::default_provider());
        let tls = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(io::Error::other)?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let https = hyper_rustls::HttpsConnectorBuilder::new()
            .with_tls_config(tls.clone())
            .https_or_http()
            .enable_http1()
            .enable_http2()
            .build();

        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
        let shared = Arc::new(Shared {
            store: Store::default(),
            rules: RwLock::new(Arc::new(Rules::load(&dir.join("rules.json"))?)),
            sockets: Mutex::default(),
            port: listener.local_addr()?.port(),
        });
        let proxy = Proxy::builder()
            .with_listener(listener)
            .with_ca(authority)
            .with_http_connector(https.clone())
            .with_http_handler(Handler::new(shared.clone()))
            .with_websocket_handler(Handler::new(shared.clone()))
            .with_websocket_connector(Connector::Rustls(Arc::new(tls)))
            .build()
            .map_err(io::Error::other)?;
        tokio::spawn(async move {
            if let Err(e) = proxy.start().await {
                eprintln!("proxy stopped: {e}");
            }
        });
        // Undo a system proxy left behind by a crash.
        if let Err(e) = sysproxy::disable(&dir.join("sysproxy.json")) {
            eprintln!("could not restore the system proxy: {e}");
        }
        let client = Client::builder(TokioExecutor::new()).build(https);
        Ok(Self {
            shared,
            client,
            dir: dir.into(),
        })
    }

    pub fn port(&self) -> u16 {
        self.shared.port
    }

    pub fn list(&self, query: &str) -> Vec<Value> {
        self.shared.store.filter(query, summary)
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

    pub fn set_rules(&self, rules: Rules) -> Result<(), String> {
        for rule in &rules.map_remote {
            let uri: Option<Uri> = rule.target.parse().ok();
            if !uri.is_some_and(|u| matches!(u.scheme_str(), Some("http" | "https"))) {
                return Err("map remote target must be an http(s) URL".into());
            }
        }
        let bytes = serde_json::to_vec_pretty(&rules).map_err(|e| e.to_string())?;
        fs::write(self.dir.join("rules.json"), bytes).map_err(|e| e.to_string())?;
        *self.shared.rules.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(rules);
        Ok(())
    }

    /// Composer and repeat: sends a request through the same rules as proxied traffic.
    pub fn send(
        &self,
        method: &str,
        url: &str,
        headers: Headers,
        body: String,
    ) -> Result<(), String> {
        let method: Method = method
            .to_uppercase()
            .parse()
            .map_err(|_| "invalid method")?;
        let uri: Uri = url.parse().map_err(|_| "invalid URL")?;
        if !matches!(uri.scheme_str(), Some("http" | "https")) {
            return Err("URL must be http(s)".into());
        }
        let mut builder = Request::builder().method(method).uri(uri);
        for (name, value) in headers {
            let framing = [CONTENT_LENGTH.as_str(), TRANSFER_ENCODING.as_str(), "host"];
            if !framing.iter().any(|f| name.eq_ignore_ascii_case(f)) {
                builder = builder.header(name, value);
            }
        }
        let request = builder.body(Body::from(body)).map_err(|e| e.to_string())?;
        let mut handler = Handler::new(self.shared.clone());
        let client = self.client.clone();
        tokio::spawn(async move {
            let response = match handler.request(None, request).await {
                RequestOrResponse::Response(response) => response,
                RequestOrResponse::Request(request) => match client.request(request).await {
                    Ok(response) => handler.response(response.map(Body::from)).await,
                    Err(e) => handler.fail(e.to_string()),
                },
            };
            // Draining records the body.
            let _ = response.into_body().collect().await;
        });
        Ok(())
    }

    /// Saves the traffic as a ProxyDude session, or as HAR for other tools.
    pub fn export(&self, path: &Path) -> Result<(), String> {
        let flows = self.shared.store.filter("", Flow::clone);
        let value = if path.extension().is_some_and(|e| e == "har") {
            har::export(&flows)
        } else {
            json!({ "proxydude": 1, "flows": flows })
        };
        let bytes = serde_json::to_vec(&value).map_err(|e| e.to_string())?;
        fs::write(path, bytes).map_err(|e| e.to_string())
    }

    pub fn import(&self, path: &Path) -> Result<(), String> {
        let bytes = fs::read(path).map_err(|e| e.to_string())?;
        let mut value: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        let flows = if value["proxydude"] == 1 {
            serde_json::from_value(value["flows"].take()).map_err(|e| e.to_string())?
        } else {
            har::import(&value)?
        };
        for mut flow in flows {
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

    pub fn set_system_proxy(&self, on: bool) -> Result<(), String> {
        let backup = self.dir.join("sysproxy.json");
        let result = if on {
            sysproxy::enable(&backup, self.port())
        } else {
            sysproxy::disable(&backup)
        };
        result.map_err(|e| e.to_string())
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
