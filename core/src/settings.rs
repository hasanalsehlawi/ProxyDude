//! The settings file: rules and interface preferences, for backups and moving to another Mac.
//! It never holds the certificate key, captured traffic, or switches that expose this Mac.
use crate::rules::Rules;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
};

const FORMAT: &str = "proxydude-settings";
const VERSION: u64 = 1;
const LIMIT: u64 = 8 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
pub struct Settings {
    format: String,
    version: u64,
    /// Required, so that some other JSON file cannot empty the current rules.
    pub rules: Rules,
    #[serde(default)]
    pub preferences: BTreeMap<String, String>,
}

impl Settings {
    pub fn new(rules: Rules, preferences: BTreeMap<String, String>) -> Self {
        Self { format: FORMAT.into(), version: VERSION, rules, preferences }
    }

    /// Writes the file readable by the owner only: rules can hold tokens.
    pub fn write(&self, path: &Path) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > LIMIT {
            return Err("the settings are larger than the 8 MB a settings file may hold".into());
        }
        let save = || -> io::Result<()> {
            let mut file = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
            // A file that already existed keeps its old mode otherwise.
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
            file.write_all(&bytes)
        };
        save().map_err(|e| e.to_string())
    }

    pub fn read(path: &Path) -> Result<Self, String> {
        let mut bytes = Vec::new();
        fs::File::open(path)
            .and_then(|file| file.take(LIMIT + 1).read_to_end(&mut bytes))
            .map_err(|e| e.to_string())?;
        if bytes.len() as u64 > LIMIT {
            return Err("the file is too large to be a settings file".into());
        }
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| "this is not a ProxyDude settings file")?;
        if value["format"] != FORMAT {
            return Err("this is not a ProxyDude settings file".into());
        }
        if value["version"].as_u64() != Some(VERSION) {
            return Err("this settings file was made by a different version of ProxyDude; update the app and try again".into());
        }
        serde_json::from_value(value).map_err(|e| format!("the settings file is damaged: {e}"))
    }
}
