//! macOS system proxy through `networksetup`. Previous settings are saved so they can be restored.
use serde::{Deserialize, Serialize};
use std::{fs, io, path::Path, process::Command};

#[derive(Serialize, Deserialize)]
struct Saved {
    service: String,
    kind: String,
    enabled: bool,
    server: String,
    port: String,
}

fn networksetup(args: &[&str]) -> io::Result<String> {
    let output = Command::new("/usr/sbin/networksetup").args(args).output()?;
    if !output.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&output.stdout).trim().to_string(),
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn field(text: &str, name: &str) -> String {
    text.lines()
        .find_map(|l| l.strip_prefix(name)?.strip_prefix(": "))
        .unwrap_or_default()
        .into()
}

pub fn enable(backup: &Path, port: u16) -> io::Result<()> {
    let services = networksetup(&["-listallnetworkservices"])?;
    // The first line is a legend; `*` marks disabled services.
    let services: Vec<&str> = services
        .lines()
        .skip(1)
        .filter(|s| !s.starts_with('*'))
        .collect();
    if !backup.exists() {
        let mut saved = Vec::new();
        for service in &services {
            for kind in ["webproxy", "securewebproxy"] {
                let current = networksetup(&[&format!("-get{kind}"), service])?;
                saved.push(Saved {
                    service: (*service).into(),
                    kind: kind.into(),
                    enabled: field(&current, "Enabled") == "Yes",
                    server: field(&current, "Server"),
                    port: field(&current, "Port"),
                });
            }
        }
        fs::write(backup, serde_json::to_vec(&saved)?)?;
    }
    for service in &services {
        for kind in ["webproxy", "securewebproxy"] {
            networksetup(&[
                &format!("-set{kind}"),
                service,
                "127.0.0.1",
                &port.to_string(),
            ])?;
        }
    }
    Ok(())
}

/// Restores what `enable` replaced. Does nothing when the system proxy was not set.
pub fn disable(backup: &Path) -> io::Result<()> {
    let bytes = match fs::read(backup) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let listed = networksetup(&["-listallnetworkservices"])?;
    let exists: Vec<&str> = listed.lines().skip(1).map(|s| s.trim_start_matches('*')).collect();
    // One failure must not leave the other services pointing at the proxy. Services that
    // are gone are skipped; after a real failure the backup is kept for another try.
    let mut failed = None;
    for s in serde_json::from_slice::<Vec<Saved>>(&bytes)? {
        if !exists.contains(&s.service.as_str()) {
            continue;
        }
        if !s.server.is_empty()
            && let Err(e) = networksetup(&[&format!("-set{}", s.kind), &s.service, &s.server, &s.port])
        {
            failed = Some(e);
        }
        let state = if s.enabled { "on" } else { "off" };
        if let Err(e) = networksetup(&[&format!("-set{}state", s.kind), &s.service, state]) {
            failed = Some(e);
        }
    }
    match failed {
        Some(e) => Err(e),
        None => fs::remove_file(backup),
    }
}

/// Whether the proxy macOS applies to the active connection is this one. A VPN can bring its
/// own settings without touching those of the network services. `None` when unknown.
pub fn in_effect(port: u16) -> Option<bool> {
    let output = Command::new("/usr/sbin/scutil").arg("--proxy").output().ok()?;
    output.status.success().then(|| routes_to(&String::from_utf8_lossy(&output.stdout), port))
}

fn routes_to(scutil: &str, port: u16) -> bool {
    // Keys indented further belong to per-interface sections.
    let value = |key: &str| {
        scutil.lines().find_map(|l| l.strip_prefix("  ")?.strip_prefix(key)?.strip_prefix(" : "))
    };
    let port = port.to_string();
    value("ProxyAutoConfigEnable") != Some("1")
        && ["HTTP", "HTTPS"].iter().all(|kind| {
            value(&format!("{kind}Enable")) == Some("1")
                && value(&format!("{kind}Proxy")) == Some("127.0.0.1")
                && value(&format!("{kind}Port")) == Some(&port)
        })
}

/// Whether every enabled network service still points at this proxy.
pub fn active(port: u16) -> bool {
    let Ok(services) = networksetup(&["-listallnetworkservices"]) else {
        return false;
    };
    let port = port.to_string();
    services.lines().skip(1).filter(|s| !s.starts_with('*')).all(|service| {
        ["webproxy", "securewebproxy"].iter().all(|kind| {
            networksetup(&[&format!("-get{kind}"), service]).is_ok_and(|current| {
                field(&current, "Enabled") == "Yes"
                    && field(&current, "Server") == "127.0.0.1"
                    && field(&current, "Port") == port
            })
        })
    })
}

#[cfg(test)]
mod tests {
    use super::routes_to;

    #[test]
    fn notices_when_another_proxy_is_in_effect() {
        let ours = "<dictionary> {\n  HTTPEnable : 1\n  HTTPPort : 9090\n  HTTPProxy : 127.0.0.1\n  HTTPSEnable : 1\n  HTTPSPort : 9090\n  HTTPSProxy : 127.0.0.1\n}\n";
        assert!(routes_to(ours, 9090));
        assert!(!routes_to(ours, 8888));
        assert!(!routes_to(&ours.replace("  HTTPSProxy : 127.0.0.1", "  HTTPSProxy : 10.0.0.1"), 9090));
        // Only a scoped section, as when a VPN without a proxy takes over.
        assert!(!routes_to(&ours.replace("\n  ", "\n      "), 9090));
    }
}
