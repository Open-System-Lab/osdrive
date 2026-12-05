//! OAuth 2.0 Authorization Code + PKCE (S256) with loopback redirect (plan §4.1).
use crate::auth::loopback::LoopbackServer;
use crate::auth::token_store::Tokens;
use base64::Engine;
use sha2::{Digest, Sha256};
use std::time::Duration;

pub const DEFAULT_TOKEN_URI: &str = "https://oauth2.googleapis.com/token";

#[derive(Debug, Clone)]
pub struct ClientConfig {
    pub client_id: String,
    pub client_secret: String,
    pub token_uri: String,
    /// Space-separated scope string as read from the credentials file.
    pub scope: String,
    /// Informational account label (kept in the credential file, never secret).
    pub account: Option<String>,
}

/// Generates a 43-char base64url code_verifier from the OS CSPRNG and its S256 challenge.
pub fn pkce_pair() -> (String, String) {
    let mut raw = [0u8; 32];
    getrandom::getrandom(&mut raw).expect("CSPRNG unavailable");
    let verifier = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw);
    let digest = Sha256::digest(verifier.as_bytes());
    let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest);
    (verifier, challenge)
}

fn authorize_url(cfg: &ClientConfig, redirect_uri: &str, state: &str, challenge: &str) -> String {
    format!(
        "https://accounts.google.com/o/oauth2/v2/auth?client_id={}&redirect_uri={}&response_type=code&scope={}&state={}&code_challenge={}&code_challenge_method=S256&access_type=offline&prompt=consent",
        urlencode(&cfg.client_id),
        urlencode(redirect_uri),
        urlencode(&cfg.scope),
        urlencode(state),
        urlencode(challenge),
    )
}

/// Full browser flow: bind loopback → open browser → exchange code → `Tokens`.
pub fn login(cfg: &ClientConfig) -> Result<Tokens, String> {
    let server = LoopbackServer::bind().map_err(|e| format!("bind loopback: {e}"))?;
    let (verifier, challenge) = pkce_pair();
    let mut state_raw = [0u8; 16];
    getrandom::getrandom(&mut state_raw).map_err(|e| format!("CSPRNG: {e}"))?;
    let state = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(state_raw);
    let url = authorize_url(cfg, &server.redirect_uri(), &state, &challenge);

    if let Err(e) = open_browser(&url) {
        return Err(format!("open browser failed ({e}); visit manually: {url}"));
    }
    eprintln!("waiting for redirect on {} …", server.redirect_uri());

    let (code, returned_state) = server
        .wait_for_code(Duration::from_secs(300))
        .map_err(|e| format!("loopback: {e}"))?;
    if returned_state.as_deref() != Some(state.as_str()) {
        return Err("OAuth state mismatch (possible CSRF); aborting".into());
    }
    exchange_code(cfg, &code, &verifier, &server.redirect_uri())
}

/// POSTs `grant_type=authorization_code` and parses the token response.
pub fn exchange_code(
    cfg: &ClientConfig,
    code: &str,
    verifier: &str,
    redirect_uri: &str,
) -> Result<Tokens, String> {
    let params = [
        ("code", code),
        ("client_id", cfg.client_id.as_str()),
        ("client_secret", cfg.client_secret.as_str()),
        ("redirect_uri", redirect_uri),
        ("grant_type", "authorization_code"),
        ("code_verifier", verifier),
    ];
    post_form(cfg, &params)
}

/// `grant_type=refresh_token` — the flow used by `osdrive auth login --token-file`.
pub fn refresh(cfg: &ClientConfig, refresh_token: &str) -> Result<Tokens, String> {
    let params = [
        ("refresh_token", refresh_token),
        ("client_id", cfg.client_id.as_str()),
        ("client_secret", cfg.client_secret.as_str()),
        ("grant_type", "refresh_token"),
    ];
    let mut tokens = post_form(cfg, &params)?;
    tokens.refresh_token = Some(refresh_token.to_string());
    tokens.account = tokens.account.or_else(|| cfg.account.clone());
    Ok(tokens)
}

fn post_form(cfg: &ClientConfig, params: &[(&str, &str)]) -> Result<Tokens, String> {
    let body = params
        .iter()
        .map(|(k, v)| format!("{}={}", urlencode(k), urlencode(v)))
        .collect::<Vec<_>>()
        .join("&");
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client
        .post(&cfg.token_uri)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .map_err(|e| format!("token request: {e}"))?;
    let status = resp.status();
    let text = resp.text().map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(format!("token endpoint {status}: {text}"));
    }
    #[derive(serde::Deserialize)]
    struct TokenResponse {
        access_token: String,
        expires_in: Option<u64>,
        refresh_token: Option<String>,
        scope: Option<String>,
    }
    let r: TokenResponse =
        serde_json::from_str(&text).map_err(|e| format!("token response parse: {e}; body: {text}"))?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    Ok(Tokens {
        access_token: Some(r.access_token),
        expires_at: Some(now + r.expires_in.unwrap_or(3600) as i64),
        refresh_token: r.refresh_token,
        scope: r.scope,
        account: cfg.account.clone(),
    })
}

fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn open_browser(url: &str) -> Result<(), String> {
    // Native-first: xdg-open on Linux; no extra crate.
    let status = std::process::Command::new("xdg-open")
        .arg(url)
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("xdg-open exited {status}"))
    }
}
