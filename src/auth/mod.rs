//! Auth orchestration shared by OAuth-based providers (plan §4).
pub mod loopback;
pub mod oauth_pkce;
pub mod token_store;

pub use oauth_pkce::ClientConfig;
pub use token_store::{TokenStore, Tokens};

/// Client credentials are READ AT RUNTIME only:
///   1. `$OSDRIVE_GOOGLE_CLIENT` (path to JSON), else
///   2. `~/.config/osdrive/google.json`, else
///   3. the copy `auth login` mirrored into the OS keyring (so `list`/`browse`/
///      `search` keep working after the JSON file is gone — e.g. a `./google.com`
///      in a temp dir that has since been deleted).
/// Keys: `client_id`, `client_secret`, `token_uri`, `scope` (string or array), `account`.
/// Never hardcoded, never committed.
pub fn google_client_config() -> Result<ClientConfig, String> {
    if let Some(p) = CLIENT_OVERRIDE.get() {
        return google_client_config_from(p);
    }
    let path = match std::env::var_os("OSDRIVE_GOOGLE_CLIENT") {
        Some(p) if !p.is_empty() => std::path::PathBuf::from(p),
        _ => home_dir()?.join(".config/osdrive/google.json"),
    };
    if !path.exists() {
        if let Some(raw) = token_store::load_client_json() {
            return parse_client_raw(&raw, "OS keyring (mirrored by `auth login`)");
        }
    }
    google_client_config_from(&path)
}

/// Mirrors the resolved client JSON into the keyring. Best effort: a host without
/// Secret Service simply keeps needing the file.
pub fn mirror_client_to_keyring() {
    let raw = match CLIENT_OVERRIDE.get() {
        Some(p) => std::fs::read_to_string(p).ok(),
        None => {
            let path = match std::env::var_os("OSDRIVE_GOOGLE_CLIENT") {
                Some(p) if !p.is_empty() => std::path::PathBuf::from(p),
                _ => match home_dir() {
                    Ok(h) => h.join(".config/osdrive/google.json"),
                    Err(_) => return,
                },
            };
            std::fs::read_to_string(path).ok()
        }
    };
    if let Some(raw) = raw {
        let _ = token_store::save_client_json(&raw);
    }
}

/// Set once from the CLI (`--client-secret <path>`) so every later call —
/// including the backend's own — reads the same explicit file.
static CLIENT_OVERRIDE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

pub fn set_client_override(path: std::path::PathBuf) {
    let _ = CLIENT_OVERRIDE.set(path);
}

/// Same as [`google_client_config`] but for an explicit file — used by
/// `osdrive --client-secret <path>` so the tool runs on a machine that does not
/// have `~/.config/osdrive/google.json` (a second box, CI, a teammate).
pub fn google_client_config_from(path: &std::path::Path) -> Result<ClientConfig, String> {
    let raw = std::fs::read_to_string(&path)
        .map_err(|e| format!("read client credentials {}: {e}", path.display()))?;
    parse_client_raw(&raw, &path.display().to_string())
}

fn parse_client_raw(raw: &str, label: &str) -> Result<ClientConfig, String> {
    let v: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| format!("parse {label}: {e}"))?;
    let get = |k: &str| -> Result<String, String> {
        v.get(k)
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .ok_or_else(|| format!("{label}: missing key `{k}`"))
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
                return Err(format!("{label}: key `scope` is an empty array"));
            }
            joined
        }
        _ => return Err(format!("{label}: missing key `scope` (needs drive)")),
    };
    Ok(ClientConfig {
        client_id: get("client_id")?,
        client_secret: get("client_secret")?,
        token_uri: get("token_uri").unwrap_or_else(|_| oauth_pkce::DEFAULT_TOKEN_URI.to_string()),
        scope: expand_scopes(&scope),
        account: v.get("account").and_then(|x| x.as_str()).map(|s| s.to_string()),
    })
}

/// Google rejects the short scope names ("drive") with 400 `invalid_scope` and
/// wants the full URI. Accept the obvious short forms so a hand-written client
/// file still works; anything else passes through untouched.
fn expand_scopes(raw: &str) -> String {
    const MAP: &[(&str, &str)] = &[
        ("drive.readonly", "https://www.googleapis.com/auth/drive.readonly"),
        ("drive", "https://www.googleapis.com/auth/drive"),
        ("drive.file", "https://www.googleapis.com/auth/drive.file"),
        ("drive.metadata.readonly", "https://www.googleapis.com/auth/drive.metadata.readonly"),
        ("userinfo.email", "https://www.googleapis.com/auth/userinfo.email"),
    ];
    raw.split_whitespace()
        .map(|tok| MAP.iter().find(|(k, _)| *k == tok).map(|(_, v)| *v).unwrap_or(tok))
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn home_dir() -> Result<std::path::PathBuf, String> {
    std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .ok_or_else(|| "HOME is not set".to_string())
}

#[cfg(test)]
mod scope_tests {
    use super::expand_scopes;

    #[test]
    fn short_names_become_full_uris() {
        assert_eq!(expand_scopes("drive"), "https://www.googleapis.com/auth/drive");
        assert_eq!(
            expand_scopes("drive.readonly openid"),
            "https://www.googleapis.com/auth/drive.readonly openid"
        );
        assert_eq!(
            expand_scopes("https://www.googleapis.com/auth/drive"),
            "https://www.googleapis.com/auth/drive"
        );
        assert_eq!(
            expand_scopes("  drive  drive.file  "),
            "https://www.googleapis.com/auth/drive https://www.googleapis.com/auth/drive.file"
        );
    }
}

#[cfg(test)]
mod keyring_fallback_tests {
    use super::parse_client_raw;

    #[test]
    fn parses_mirrored_keyring_json() {
        let raw = r#"{"client_id":"cid","client_secret":"sec","scope":"drive"}"#;
        let cfg = parse_client_raw(raw, "OS keyring").unwrap();
        assert_eq!(cfg.client_id, "cid");
        assert_eq!(cfg.scope, "https://www.googleapis.com/auth/drive");
    }
}
