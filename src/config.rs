//! Minimal user config (plan §1: "no config format until a second backend ships (P4)"). Now it
//! ships, so this is the smallest file that can persist the two things the selector needs:
//! which backend, and where WebDAV lives. Everything else (creds) stays in the keyring.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Backend {
    #[default]
    Gdrive,
    Webdav,
}

impl Backend {
    pub fn as_str(self) -> &'static str {
        match self {
            Backend::Gdrive => "gdrive",
            Backend::Webdav => "webdav",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub backend: Backend,
    #[serde(default)]
    pub webdav: WebDav,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WebDav {
    /// Server base URL, e.g. `http://127.0.0.1:18080/`.
    #[serde(default)]
    pub url: String,
    /// `basic` (default) or `bearer`.
    #[serde(default)]
    pub auth: String,
}

static PATH_OVERRIDE: OnceLock<PathBuf> = OnceLock::new();
static CRED_OVERRIDE: OnceLock<PathBuf> = OnceLock::new();

/// `--config <path>`, then `$OSDRIVE_CONFIG`, then `~/.config/osdrive/config.toml`.
pub fn set_path_override(p: PathBuf) {
    let _ = PATH_OVERRIDE.set(p);
}

/// `--cred-file <path>`: explicit headless credential file, mirroring `--token-file`.
pub fn set_cred_override(p: PathBuf) {
    let _ = CRED_OVERRIDE.set(p);
}

pub fn cred_override() -> Option<&'static PathBuf> {
    CRED_OVERRIDE.get()
}

pub fn path() -> PathBuf {
    if let Some(p) = PATH_OVERRIDE.get() {
        return p.clone();
    }
    if let Some(p) = std::env::var_os("OSDRIVE_CONFIG") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    crate::auth::home_dir()
        .map(|h| h.join(".config/osdrive/config.toml"))
        .unwrap_or_else(|_| PathBuf::from("config.toml"))
}

pub fn load() -> Result<Config, String> {
    let p = path();
    match std::fs::read_to_string(&p) {
        Ok(raw) => toml::from_str(&raw).map_err(|e| format!("parse {}: {e}", p.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(format!("read {}: {e}", p.display())),
    }
}

pub fn save(cfg: &Config) -> Result<(), String> {
    let p = path();
    if let Some(dir) = p.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir).map_err(|e| format!("mkdir {}: {e}", dir.display()))?;
        }
    }
    let body = toml::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    std::fs::write(&p, body).map_err(|e| format!("write {}: {e}", p.display()))
}
