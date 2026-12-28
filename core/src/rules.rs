use serde::{Deserialize, Serialize};
use std::{fs, io, path::Path};

/// What a rule applies to, shared by mocks, Map Local, Map Remote and breakpoints.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Scope {
    #[serde(default)]
    pub name: String,
    /// Empty matches every method.
    #[serde(default)]
    pub method: String,
    /// The pattern is a regular expression instead of a `*` wildcard.
    #[serde(default)]
    pub regex: bool,
    /// Also match everything below the URL.
    #[serde(default)]
    pub subpaths: bool,
}

impl Scope {
    pub fn hit(&self, pattern: &str, method: &str, url: &str) -> bool {
        if !self.method.is_empty() && !self.method.eq_ignore_ascii_case(method) {
            return false;
        }
        if self.regex {
            return compile(pattern).is_some_and(|re| re.is_match(url));
        }
        matches(pattern, url)
            || (self.subpaths && matches(&format!("{}/*", pattern.trim_end_matches(['/', '*'])), url))
    }

    /// Why `url` is not matched, in plain words; `None` when it is.
    pub fn why_not(&self, pattern: &str, method: &str, url: &str) -> Option<String> {
        if self.hit(pattern, method, url) {
            return None;
        }
        if !self.method.is_empty() && !self.method.eq_ignore_ascii_case(method) {
            return Some(format!("The method is {method}, but the rule only applies to {}.", self.method.to_uppercase()));
        }
        if self.regex {
            return Some("The regular expression finds no match in this URL. It is case-insensitive and tested against the full URL.".into());
        }
        let split = |u: &str| match u.split_once("://") {
            Some((scheme, rest)) => (Some(scheme.to_ascii_lowercase()), rest.to_string()),
            None => (None, u.to_string()),
        };
        let (rule_scheme, rule_rest) = split(pattern);
        let (url_scheme, url_rest) = split(url);
        if let (Some(a), Some(b)) = (&rule_scheme, &url_scheme)
            && !glob(a, b)
        {
            return Some(format!("The scheme differs: the rule uses {a}, the URL uses {b}."));
        }
        let host_of = |r: &str| r.split(['/', '?']).next().unwrap_or_default().to_string();
        let (rule_host, url_host) = (host_of(&rule_rest), host_of(&url_rest));
        let strip = |h: &str| h.trim_end_matches(":443").trim_end_matches(":80").to_ascii_lowercase();
        if !glob(&strip(&rule_host), &strip(&url_host)) {
            return Some(format!("The host differs: the rule expects {rule_host}, the URL has {url_host}."));
        }
        let (rule_path, url_path) = (&rule_rest[rule_host.len()..], &url_rest[url_host.len()..]);
        Some(format!(
            "The path differs: the rule expects {}, the URL has {}. Use * for the changing part{}.",
            if rule_path.is_empty() { "/" } else { rule_path },
            if url_path.is_empty() { "/" } else { url_path },
            if self.subpaths { "" } else { ", or tick Include all subpaths" }
        ))
    }

    pub fn check(&self, pattern: &str) -> Result<(), String> {
        if self.regex && compile(pattern).is_none() {
            return Err(format!("invalid regular expression: {pattern}"));
        }
        Ok(())
    }
}

fn compile(pattern: &str) -> Option<regex::Regex> {
    regex::RegexBuilder::new(pattern).case_insensitive(true).size_limit(1 << 20).build().ok()
}

fn on() -> bool {
    true
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Rules {
    pub ssl_hosts: Vec<String>,
    /// Whole features switched off: `ssl`, `mocks`, `mapLocal`, `mapRemote`, `breakpoints`, `scripts`,
    /// `block`, `allow`, `throttles` or `dns`. Their rules are kept but ignored.
    pub off: Vec<String>,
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
    /// Where to connect instead; empty keeps the real address.
    #[serde(default)]
    pub address: String,
    #[serde(default)]
    pub delay_ms: u64,
    /// Behave as if the name could not be resolved.
    #[serde(default)]
    pub fail: bool,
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
    #[serde(flatten)]
    pub scope: Scope,
    pub pattern: String,
    /// A file, or a folder when `dir` is set.
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub dir: bool,
    /// An HTTP message (or just a body) to send instead of a file.
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub delay_ms: u64,
}

/// A fixed response, sent without contacting the server.
#[derive(Clone, Serialize, Deserialize)]
pub struct Mock {
    #[serde(default = "on")]
    pub enabled: bool,
    #[serde(flatten)]
    pub scope: Scope,
    pub pattern: String,
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
    #[serde(default)]
    pub delay_ms: u64,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct MapRemote {
    #[serde(default = "on")]
    pub enabled: bool,
    #[serde(flatten)]
    pub scope: Scope,
    pub pattern: String,
    pub target: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Breakpoint {
    #[serde(default = "on")]
    pub enabled: bool,
    #[serde(flatten)]
    pub scope: Scope,
    pub pattern: String,
    pub request: bool,
    pub response: bool,
}

impl Rules {
    /// The first switched-on DNS rule matching `host`.
    pub fn dns_rule(&self, host: &str) -> Option<&Dns> {
        let host = host.trim_start_matches('[').trim_end_matches(']');
        self.dns.iter().filter(|_| self.active("dns")).find(|d| matches(&d.host, host))
    }

    /// Whether a feature is switched on.
    pub fn active(&self, feature: &str) -> bool {
        !self.off.iter().any(|f| f == feature)
    }

    /// Loads the rules. A file that cannot be read is set aside so the app still starts,
    /// and the reason is returned.
    pub fn load(path: &Path) -> (Self, Option<String>) {
        let error = match fs::read(path) {
            Ok(bytes) => match serde_json::from_slice(&bytes) {
                Ok(rules) => return (rules, None),
                Err(e) => e.to_string(),
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => return (Self::default(), None),
            Err(e) => e.to_string(),
        };
        let aside = path.with_extension("invalid.json");
        let kept = match fs::rename(path, &aside) {
            Ok(()) => format!("It was renamed to {}", aside.display()),
            Err(e) => format!("It could not be renamed ({e})"),
        };
        (Self::default(), Some(format!("rules.json could not be read: {error}. {kept}; ProxyDude started with no rules.")))
    }
}

impl Rules {
    /// Whether HTTPS to `host` is decrypted: listed and not switched off.
    pub fn ssl_on(&self, host: &str) -> bool {
        self.active("ssl") && self.ssl_hosts.iter().any(|p| !self.ssl_disabled.contains(p) && matches(p, host))
    }
}

/// Reads `HTTP/1.1 200 OK`, headers, a blank line and a body. Anything else is a plain body.
pub fn parse_message(text: &str) -> (u16, Vec<(String, String)>, String) {
    let normal = text.replace("\r\n", "\n");
    let Some(first) = normal.lines().next().filter(|l| l.starts_with("HTTP/")) else {
        let kind = if serde_json::from_str::<serde_json::Value>(text).is_ok() { "application/json" } else { "text/plain; charset=utf-8" };
        return (200, vec![("content-type".into(), kind.into())], text.to_string());
    };
    let status = first.split_whitespace().nth(1).and_then(|s| s.parse().ok()).filter(|s| (100..=599).contains(s)).unwrap_or(200);
    let rest = &normal[first.len()..];
    let rest = rest.strip_prefix('\n').unwrap_or(rest);
    let (head, body) = match rest.strip_prefix('\n') {
        Some(body) => ("", body),
        None => rest.split_once("\n\n").unwrap_or((rest, "")),
    };
    let headers = head
        .lines()
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .filter(|(k, _)| !k.is_empty())
        .collect();
    (status, headers, body.to_string())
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
    use super::{matches, Rules, Scope};

    #[test]
    fn message_without_headers_keeps_its_body() {
        let (status, headers, body) = super::parse_message("HTTP/1.1 201 Created\n\nbody\n\nmore");
        assert_eq!((status, headers.len(), body.as_str()), (201, 0, "body\n\nmore"));
    }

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
    fn scope_matches_method_regex_and_subpaths() {
        use super::Scope;
        let plain = Scope::default();
        assert!(plain.hit("https://a.io/api", "GET", "https://a.io/api"));
        assert!(!plain.hit("https://a.io/api", "GET", "https://a.io/api/x"));
        let sub = Scope { subpaths: true, ..Scope::default() };
        assert!(sub.hit("https://a.io/api", "GET", "https://a.io/api/x/y"));
        assert!(!sub.hit("https://a.io/api", "GET", "https://a.io/apiary"));
        let post = Scope { method: "post".into(), ..Scope::default() };
        assert!(post.hit("*", "POST", "https://a.io/"));
        assert!(!post.hit("*", "GET", "https://a.io/"));
        let re = Scope { regex: true, ..Scope::default() };
        assert!(re.hit(r"^https://a\.io/v\d+/", "GET", "https://a.io/v2/x"));
        assert!(!re.hit("(", "GET", "x") && re.check("(").is_err());
    }

    #[test]
    fn http_messages_and_plain_bodies() {
        use super::parse_message;
        let (status, headers, body) = parse_message("HTTP/1.1 404 Not Found\r\nX-A: 1\r\n\r\n{\"e\":1}");
        assert_eq!((status, body.as_str()), (404, "{\"e\":1}"));
        assert_eq!(headers, vec![("X-A".to_string(), "1".to_string())]);
        let (status, headers, _) = parse_message("{\"a\":1}");
        assert_eq!((status, headers[0].1.as_str()), (200, "application/json"));
    }

    #[test]
    fn explains_why_a_url_does_not_match() {
        let post = Scope { method: "POST".into(), ..Scope::default() };
        assert!(post.why_not("https://a.io/x", "GET", "https://a.io/x").unwrap().contains("only applies to POST"));
        let any = Scope::default();
        assert!(any.why_not("https://a.io/x", "GET", "http://a.io/x").unwrap().contains("scheme"));
        assert!(any.why_not("https://a.io/x", "GET", "https://b.io/x").unwrap().contains("host"));
        assert!(any.why_not("https://a.io/x", "GET", "https://a.io/y").unwrap().contains("path"));
        assert!(any.why_not("https://a.io/x", "GET", "https://a.io:443/x").is_none());
    }

    #[test]
    fn switched_off_features_are_ignored() {
        let rules = Rules { ssl_hosts: vec!["a.io".into()], off: vec!["ssl".into()], ..Rules::default() };
        assert!(!rules.ssl_on("a.io") && rules.active("mocks"));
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
