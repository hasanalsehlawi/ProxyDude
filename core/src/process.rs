//! Which local app opened a connection to the proxy (macOS, through `lsof`).
use std::{net::SocketAddr, process::Command};

pub fn name(client: SocketAddr) -> Option<String> {
    let port = client.port();
    let output = Command::new("/usr/sbin/lsof")
        .args(["-nP", "-Fcn", "-sTCP:ESTABLISHED", &format!("-iTCP:{port}")])
        .output()
        .ok()?;
    // Both ends are listed; the client's socket is the one starting at its port.
    let local = format!("n{client}->");
    let mut command = None;
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        if let Some(name) = line.strip_prefix('c') {
            command = Some(name.to_string());
        } else if line.starts_with(&local) {
            return command;
        }
    }
    None
}
