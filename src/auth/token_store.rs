//! Token persistence (plan §4.2): OS keyring first, explicit `--token-file` only when keyring is
//! unavailable. There is deliberately NO implicit plaintext fallback path.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const KEYRING_SERVICE: &str = "osdrive";
pub const KEYRING_USER: &str = "gdrive";
/// `--token-file` seen before flag dispatch (the `--gui` path) so the window uses it.
static TOKEN_OVERRIDE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
/// Second entry in the same service: the OAuth client JSON, mirrored at login so
/// later commands do not need the file on disk.
pub const KEYRING_USER_CLIENT: &str = "gdrive-client";

/// Best effort: returns `false` when the host has no Secret Service.
pub fn save_client_json(raw: &str) -> bool {
    match keyring_entry_for(KEYRING_USER_CLIENT) {
        Ok(e) => e.set_password(raw).is_ok(),
        Err(_) => false,
    }
}

pub fn load_client_json() -> Option<String> {
    keyring_entry_for(KEYRING_USER_CLIENT)
        .ok()?
        .get_password()
        .ok()
        .filter(|s| !s.trim().is_empty())
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Tokens {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    /// Unix seconds; `None` = unknown lifetime.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    /// May come from the pre-provisioned file as a JSON array of scopes.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_scope"
    )]
    pub scope: Option<String>,
    /// Informational only (account e-mail kept next to the credential for operators).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
}

fn de_scope<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    use serde::de::Error;
    let v = serde_json::Value::deserialize(d)?;
    let out = match v {
        serde_json::Value::Null => None,
        serde_json::Value::String(s) => Some(s),
        serde_json::Value::Array(a) => {
            let joined = a
                .iter()
                .filter_map(|x| x.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            if joined.is_empty() { None } else { Some(joined) }
        }
        other => {
            return Err(D::Error::custom(format!(
                "`scope` must be a string or an array of strings, got {other}"
            )))
        }
    };
    Ok(out)
}

#[derive(Clone)]
pub enum TokenStore {
    Keyring,
    File(PathBuf),
}

impl TokenStore {
    /// Keyring unless the operator passed an explicit file (headless boxes), or set
    /// `--token-file` for a command that parses flags elsewhere (the window).
    pub fn from_opt_file(path: Option<&Path>) -> Self {
        match path {
            Some(p) => TokenStore::File(p.to_path_buf()),
            None => match TOKEN_OVERRIDE.get() {
                Some(p) => TokenStore::File(p.clone()),
                None => TokenStore::Keyring,
            },
        }
    }

    /// Set once from `--token-file` so `--gui` (which runs before flag dispatch) uses
    /// the file the operator named instead of falling back to the OS keyring.
    pub fn set_override(path: PathBuf) {
        let _ = TOKEN_OVERRIDE.set(path);
    }

    pub fn describe(&self) -> String {
        match self {
            TokenStore::Keyring => "OS keyring (Secret Service)".to_string(),
            TokenStore::File(p) => format!("file {}", p.display()),
        }
    }

    pub fn load(&self) -> Result<Tokens, String> {
        match self {
            TokenStore::Keyring => {
                let entry = keyring_entry()?;
                match entry.get_password() {
                    Ok(json) => serde_json::from_str(&json).map_err(|e| format!("keyring payload: {e}")),
                    Err(keyring::Error::NoEntry) => Err(
                        "not signed in: no keyring entry. On a headless box pass \
                         --token-file <path> (there is no implicit plaintext fallback)."
                            .to_string(),
                    ),
                    Err(e) => Err(format!(
                        "OS keyring unavailable ({e}). Secret Service is likely missing on this \
                         host; pass --token-file <path> to use an explicit 0600 JSON token file."
                    )),
                }
            }
            TokenStore::File(p) => {
                let raw = std::fs::read_to_string(p)
                    .map_err(|e| format!("read token file {}: {e}", p.display()))?;
                serde_json::from_str(&raw).map_err(|e| format!("parse token file {}: {e}", p.display()))
            }
        }
    }

    /// Persists tokens. For files, MERGES token keys into the existing JSON object so sibling
    /// keys (`client_id`, `client_secret`, `token_uri`, `scope`, `account`) are never clobbered —
    /// the same file often doubles as client-credential storage.
    pub fn save(&self, tokens: &Tokens) -> Result<(), String> {
        match self {
            TokenStore::Keyring => {
                let json = serde_json::to_string(tokens).map_err(|e| e.to_string())?;
                let entry = keyring_entry()?;
                entry.set_password(&json).map_err(|e| {
                    format!(
                        "OS keyring write failed ({e}). Secret Service is likely missing; \
                         pass --token-file <path> to persist explicitly."
                    )
                })
            }
            TokenStore::File(p) => {
                use serde_json::Value;
                let mut obj: serde_json::Map<String, Value> = if p.exists() {
                    let raw = std::fs::read_to_string(p)
                        .map_err(|e| format!("read token file {}: {e}", p.display()))?;
                    let parsed: Value = serde_json::from_str(&raw)
                        .map_err(|e| format!("parse token file {}: {e}", p.display()))?;
                    match parsed {
                        Value::Object(m) => m,
                        _ => return Err(format!("token file {} is not a JSON object", p.display())),
                    }
                } else {
                    serde_json::Map::new()
                };
                let tok = serde_json::to_value(tokens).map_err(|e| e.to_string())?;
                if let Value::Object(entries) = tok {
                    for (k, v) in entries {
                        obj.insert(k, v);
                    }
                }
                let out = Value::Object(obj);
                write_private_file(
                    p,
                    format!("{out}\n").as_bytes(),
                )
            }
        }
    }
}

fn keyring_entry() -> Result<keyring::Entry, String> {
    keyring_entry_for(KEYRING_USER)
}

/// Per-account keyring entry (e.g. `webdav:<url>`), service stays [`KEYRING_SERVICE`].
pub fn keyring_entry_for(user: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(KEYRING_SERVICE, user).map_err(|e| format!("keyring open: {e}"))
}

/// Writes atomically with mode 0600.
fn write_private_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        }
    }
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(|e| format!("open {}: {e}", tmp.display()))?;
    f.write_all(bytes).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    f.flush().map_err(|e| format!("flush {}: {e}", tmp.display()))?;
    drop(f);
    std::fs::rename(&tmp, path).map_err(|e| format!("rename into {}: {e}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_roundtrip_is_0600() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("osdrive-ts-{}", std::process::id()));
        let path = dir.join("tok.json");
        let store = TokenStore::File(path.clone());
        store
            .save(&Tokens {
                refresh_token: Some("r".into()),
                access_token: Some("a".into()),
                ..Default::default()
            })
            .expect("save");
        let mode = std::fs::metadata(&path).expect("stat").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "token file must be 0600");
        assert_eq!(store.load().expect("load").refresh_token.as_deref(), Some("r"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_merges_and_preserves_sibling_keys() {
        let dir = std::env::temp_dir().join(format!("osdrive-merge-{}", std::process::id()));
        let path = dir.join("google.json");
        std::fs::create_dir_all(&dir).expect("mkdir");
        std::fs::write(
            &path,
            r#"{"client_id":"cid","client_secret":"sec","token_uri":"https://t","scope":["a","b"],"account":"me@x"}"#,
        )
        .expect("seed");
        let store = TokenStore::File(path.clone());
        store
            .save(&Tokens { refresh_token: Some("rt".into()), ..Default::default() })
            .expect("save");
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).expect("read")).expect("parse");
        assert_eq!(v["client_id"], "cid");
        assert_eq!(v["client_secret"], "sec");
        assert_eq!(v["scope"], serde_json::json!(["a", "b"]));
        assert_eq!(v["refresh_token"], "rt");
        let t = store.load().expect("load");
        assert_eq!(t.account.as_deref(), Some("me@x"));
        assert_eq!(t.scope.as_deref(), Some("a b"), "array scope joins to string");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn scope_array_and_string_both_parse() {
        let a: Tokens =
            serde_json::from_str(r#"{"scope":["https://www.googleapis.com/auth/drive"]}"#).unwrap();
        assert_eq!(a.scope.as_deref(), Some("https://www.googleapis.com/auth/drive"));
        let b: Tokens = serde_json::from_str(r#"{"scope":"s1 s2"}"#).unwrap();
        assert_eq!(b.scope.as_deref(), Some("s1 s2"));
    }
}
