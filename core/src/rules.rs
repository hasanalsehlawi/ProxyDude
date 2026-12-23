use serde::{Deserialize, Serialize};
use std::{fs, io, path::Path};

fn on() -> bool {
    true
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Rules {
    pub ssl_hosts: Vec<String>,
    /// Entries of `ssl_hosts` that are switched off.
    pub ssl_disabled: Vec<String>,
    pub map_local: Vec<MapLocal>,
    pub map_remote: Vec<MapRemote>,
    pub mocks: Vec<Mock>,
    pub breakpoints: Vec<Breakpoint>,
    /// URL patterns answered with 403.
    pub block: Vec<String>,
    /// When not empty, only matching URLs are recorded; the rest pass through.
    pub allow: Vec<String>,
    pub throttles: Vec<Throttle>,
    pub dns: Vec<Dns>,
    pub scripts: Vec<Script>,
    pub reverse: Vec<Reverse>,
    /// `http://host:port` or `socks5://host:port`; empty for a direct connection.
    pub upstream: String,
    /// Port of the local SOCKS5 server; 0 is off.
    pub socks_port: u16,
    /// Stop clients and servers from using cached responses.
    pub no_cache: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Throttle {
    pub pattern: String,
    pub latency_ms: u64,
    /// Download speed in kilobits per second; 0 is unlimited.
    pub kbps: u64,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Dns {
    pub host: String,
    pub address: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Script {
    pub pattern: String,
    pub code: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Reverse {
    pub port: u16,
    pub target: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct MapLocal {
    #[serde(default = "on")]
    pub enabled: bool,
    pub pattern: String,
    pub file: String,
}

/// A fixed response, sent without contacting the server.
#[derive(Clone, Serialize, Deserialize)]
pub struct Mock {
    #[serde(default = "on")]
    pub enabled: bool,
    pub pattern: String,
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct MapRemote {
    #[serde(default = "on")]
    pub enabled: bool,
    pub pattern: String,
    pub target: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Breakpoint {
    #[serde(default = "on")]
    pub enabled: bool,
    pub pattern: String,
    pub request: bool,
    pub response: bool,
}

impl Rules {
    pub fn load(path: &Path) -> io::Result<Self> {
        match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }
}

impl Rules {
    /// Whether HTTPS to `host` is decrypted: listed and not switched off.
    pub fn ssl_on(&self, host: &str) -> bool {
        self.ssl_hosts.iter().any(|p| !self.ssl_disabled.contains(p) && matches(p, host))
    }
}

pub fn any(patterns: &[String], url: &str) -> bool {
    patterns.iter().any(|p| matches(p, url))
}

/// Case-insensitive glob where `*` matches any run of characters. A URL also matches
/// with its default port (`:443` for https, `:80` for http) written or left out.
pub fn matches(pattern: &str, value: &str) -> bool {
    glob(pattern, value) || default_port_forms(value).iter().any(|v| glob(pattern, v))
}

fn default_port_forms(url: &str) -> Vec<String> {
    let Some((scheme, rest)) = url.split_once("://") else { return Vec::new() };
    let port = match scheme.to_ascii_lowercase().as_str() {
        "https" | "wss" => "443",
        "http" | "ws" => "80",
        _ => return Vec::new(),
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let suffix = format!(":{port}");
    match authority.strip_suffix(&suffix) {
        Some(host) => vec![format!("{scheme}://{host}{tail}")],
        None if !authority.contains('@') && !authority.ends_with(']') && !authority.contains(':') => {
            vec![format!("{scheme}://{authority}{suffix}{tail}")]
        }
        None => Vec::new(),
    }
}

fn glob(pattern: &str, value: &str) -> bool {
    let (pattern, value) = (pattern.to_lowercase(), value.to_lowercase());
    let mut parts = pattern.split('*');
    let Some(mut rest) = value.strip_prefix(parts.next().unwrap_or_default()) else {
        return false;
    };
    let mut parts: Vec<&str> = parts.collect();
    let Some(last) = parts.pop() else {
        return rest.is_empty();
    };
    for part in parts {
        match rest.find(part) {
            Some(i) => rest = &rest[i + part.len()..],
            None => return false,
        }
    }
    rest.ends_with(last)
}

#[cfg(test)]
mod tests {
    use super::{matches, Rules};

    #[test]
    fn globs() {
        assert!(matches("*.Example.com", "api.example.com"));
        assert!(matches("https://a/*", "https://a/b?c"));
        assert!(matches("*", ""));
        assert!(!matches("a*a", "a"));
        assert!(!matches("example.com", "example.com.evil.io"));
    }

    #[test]
    fn default_ports_are_optional() {
        assert!(matches("https://a.io/api/*", "https://a.io:443/api/x"));
        assert!(matches("https://a.io:443/api/*", "https://a.io/api/x"));
        assert!(matches("http://a.io/*", "http://a.io:80/x"));
        assert!(!matches("https://a.io:8443/*", "https://a.io/x"));
        assert!(!matches("https://a.io/*", "https://a.io:8443/x"));
        assert!(!matches("https://a.io/*", "http://a.io:443/x"));
    }

    #[test]
    fn switched_off_ssl_hosts_are_not_decrypted() {
        let rules = Rules {
            ssl_hosts: vec!["a.io".into(), "*.b.io".into()],
            ssl_disabled: vec!["a.io".into()],
            ..Rules::default()
        };
        assert!(!rules.ssl_on("a.io"));
        assert!(rules.ssl_on("x.b.io"));
        assert!(!rules.ssl_on("c.io"));
    }

    #[test]
    fn older_rule_files_load_as_enabled() {
        let rules: Rules = serde_json::from_str(
            r#"{"mocks":[{"pattern":"*","status":200,"headers":[],"body":""}],"breakpoints":[{"pattern":"*","request":true,"response":false}]}"#,
        )
        .unwrap();
        assert!(rules.mocks[0].enabled && rules.breakpoints[0].enabled);
    }
}
