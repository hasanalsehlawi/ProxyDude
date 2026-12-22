use serde::{Deserialize, Serialize};
use std::{fs, io, path::Path};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Rules {
    pub ssl_hosts: Vec<String>,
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
    pub pattern: String,
    pub file: String,
}

/// A fixed response, sent without contacting the server.
#[derive(Clone, Serialize, Deserialize)]
pub struct Mock {
    pub pattern: String,
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct MapRemote {
    pub pattern: String,
    pub target: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Breakpoint {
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

pub fn any(patterns: &[String], url: &str) -> bool {
    patterns.iter().any(|p| matches(p, url))
}

/// Case-insensitive glob where `*` matches any run of characters.
pub fn matches(pattern: &str, value: &str) -> bool {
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
    use super::matches;

    #[test]
    fn globs() {
        assert!(matches("*.Example.com", "api.example.com"));
        assert!(matches("https://a/*", "https://a/b?c"));
        assert!(matches("*", ""));
        assert!(!matches("a*a", "a"));
        assert!(!matches("example.com", "example.com.evil.io"));
    }
}
