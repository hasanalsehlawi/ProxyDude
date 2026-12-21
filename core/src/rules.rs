use serde::{Deserialize, Serialize};
use std::{fs, io, path::Path};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Rules {
    pub ssl_hosts: Vec<String>,
    pub map_local: Vec<MapLocal>,
    pub map_remote: Vec<MapRemote>,
    pub breakpoints: Vec<Breakpoint>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct MapLocal {
    pub pattern: String,
    pub file: String,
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
