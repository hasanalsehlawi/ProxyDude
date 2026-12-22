//! One-click Android setup over adb (USB or wireless debugging).
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Device {
    pub serial: String,
    pub label: String,
    /// "device" is ready; "unauthorized" means the phone has not accepted this Mac yet.
    pub state: String,
}

/// GUI apps do not inherit the shell PATH, so the usual install folders are checked too.
fn find() -> Option<PathBuf> {
    let home = std::env::var("HOME").unwrap_or_default();
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    dirs.extend([
        format!("{home}/Library/Android/sdk/platform-tools"),
        "/opt/homebrew/bin".into(),
        "/usr/local/bin".into(),
    ].map(PathBuf::from));
    dirs.into_iter().map(|d| d.join("adb")).find(|p| p.is_file())
}

fn run(adb: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new(adb).args(args).output().map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if out.status.success() {
        Ok(text)
    } else {
        Err(format!("adb {}: {}", args.first().unwrap_or(&""), String::from_utf8_lossy(&out.stderr).trim()))
    }
}

pub fn devices() -> Result<Vec<Device>, String> {
    let adb = find().ok_or("adb not found. Install Android platform-tools (brew install --cask android-platform-tools).")?;
    Ok(run(&adb, &["devices", "-l"])?
        .lines()
        .skip(1)
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let (serial, state) = (parts.next()?, parts.next()?);
            let model = parts.find_map(|p| p.strip_prefix("model:")).unwrap_or(serial);
            Some(Device { serial: serial.into(), label: model.replace('_', " "), state: state.into() })
        })
        .collect())
}

fn valid(serial: &str) -> Result<(), String> {
    if !serial.is_empty() && serial.len() <= 128 && serial.chars().all(|c| c.is_ascii_alphanumeric() || "._:-".contains(c)) {
        Ok(())
    } else {
        Err("invalid device id".into())
    }
}

/// Points the phone at this Mac through `adb reverse`, so no Wi-Fi sharing is needed, and
/// copies the certificate to Downloads. Installing the certificate still needs the user.
pub fn setup(serial: &str, port: u16, ca: &Path) -> Result<(), String> {
    valid(serial)?;
    let adb = find().ok_or("adb not found")?;
    let (p, tcp) = (port.to_string(), format!("tcp:{port}"));
    let proxy = format!("127.0.0.1:{p}");
    let ca = ca.to_str().ok_or("bad certificate path")?;
    let on = |args: &[&str]| run(&adb, &[&["-s", serial], args].concat());
    on(&["reverse", &tcp, &tcp])?;
    on(&["shell", "settings", "put", "global", "http_proxy", &proxy])?;
    on(&["push", ca, "/sdcard/Download/ProxyDude.crt"])?;
    on(&["shell", "am", "start", "-a", "android.settings.SECURITY_SETTINGS"])?;
    Ok(())
}

pub fn clear(serial: &str, port: u16) -> Result<(), String> {
    valid(serial)?;
    let adb = find().ok_or("adb not found")?;
    let on = |args: &[&str]| run(&adb, &[&["-s", serial], args].concat());
    on(&["shell", "settings", "put", "global", "http_proxy", ":0"])?;
    on(&["reverse", "--remove", &format!("tcp:{port}")]).ok();
    Ok(())
}
