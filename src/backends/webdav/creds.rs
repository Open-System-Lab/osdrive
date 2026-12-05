//! WebDAV credentials (plan §P4: "Basic/Bearer creds in keyring"). Default store is the OS
//! keyring under `webdav:<url>`; an explicit `--cred-file <path>` JSON is the headless fallback,
//! mirroring the `--token-file` philosophy (explicit only, never implicit plaintext).
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Creds {
    /// `basic` or `bearer`; empty falls back to the config's `webdav.auth`.
    #[serde(default)]
    pub auth: String,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub token: Option<String>,
}

impl Creds {
    pub fn is_basic(&self) -> bool {
        !self.auth.eq_ignore_ascii_case("bearer")
    }
}

/// `--cred-file`, else keyring entry `webdav:<url>`.
pub fn load(url: &str) -> Result<Creds, String> {
    if let Some(path) = crate::config::cred_override() {
        let raw = std::fs::read_to_string(path)
            .map_err(|e| format!("read cred file {}: {e}", path.display()))?;
        return serde_json::from_str(&raw)
            .map_err(|e| format!("parse cred file {}: {e}", path.display()));
    }
    let entry = crate::auth::token_store::keyring_entry_for(&keyring_user(url))?;
    match entry.get_password() {
        Ok(json) => serde_json::from_str(&json).map_err(|e| format!("keyring payload: {e}")),
        Err(keyring::Error::NoEntry) => Err(format!(
            "not signed in to {url}: no keyring entry. Run `osdrive auth webdav <url> --cred-file <path>`, \
             or pass --cred-file <path> for a headless run."
        )),
        Err(e) => Err(format!(
            "OS keyring unavailable ({e}). Pass --cred-file <path> to use an explicit 0600 JSON credential file."
        )),
    }
}

pub fn save(url: &str, creds: &Creds) -> Result<(), String> {
    let json = serde_json::to_string(creds).map_err(|e| e.to_string())?;
    let entry = crate::auth::token_store::keyring_entry_for(&keyring_user(url))?;
    entry.set_password(&json).map_err(|e| {
        format!(
            "OS keyring write failed ({e}). Secret Service is likely missing on this host."
        )
    })
}

fn keyring_user(url: &str) -> String {
    format!("webdav:{url}")
}
