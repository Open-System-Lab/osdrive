//! Auth orchestration shared by OAuth-based providers (plan §4).
pub mod loopback;
pub mod oauth_pkce;
pub mod token_store;

pub use oauth_pkce::ClientConfig;
pub use token_store::{TokenStore, Tokens};

/// Client credentials are READ AT RUNTIME only:
///   1. `$OSDRIVE_GOOGLE_CLIENT` (path to JSON), else
///   2. `~/.config/osdrive/google.json`
/// Keys: `client_id`, `client_secret`, `token_uri`, `scope` (string or array), `account`.
/// Never hardcoded, never committed.
pub fn google_client_config() -> Result<ClientConfig, String> {
    let path = match std::env::var_os("OSDRIVE_GOOGLE_CLIENT") {
        Some(p) if !p.is_empty() => std::path::PathBuf::from(p),
        _ => home_dir()?.join(".config/osdrive/google.json"),
    };
    let raw = std::fs::read_to_string(&path)
        .map_err(|e| format!("read client credentials {}: {e}", path.display()))?;
    let v: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| format!("parse {}: {e}", path.display()))?;
    let get = |k: &str| -> Result<String, String> {
        v.get(k)
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .ok_or_else(|| format!("{}: missing key `{k}`", path.display()))
    };
    let scope = match v.get("scope") {
        Some(serde_json::Value::String(s)) if !s.is_empty() => s.clone(),
        Some(serde_json::Value::Array(a)) => {
            let joined = a
                .iter()
                .filter_map(|x| x.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            if joined.is_empty() {
                return Err(format!("{}: key `scope` is an empty array", path.display()));
            }
            joined
        }
        _ => return Err(format!("{}: missing key `scope` (needs drive)", path.display())),
    };
    Ok(ClientConfig {
        client_id: get("client_id")?,
        client_secret: get("client_secret")?,
        token_uri: get("token_uri").unwrap_or_else(|_| oauth_pkce::DEFAULT_TOKEN_URI.to_string()),
        scope,
        account: v.get("account").and_then(|x| x.as_str()).map(|s| s.to_string()),
    })
}

pub fn home_dir() -> Result<std::path::PathBuf, String> {
    std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .ok_or_else(|| "HOME is not set".to_string())
}
