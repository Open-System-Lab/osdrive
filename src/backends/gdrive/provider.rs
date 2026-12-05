//! `Provider` implementation over Drive REST v3. Drive-specific types stay inside this module.
use super::client::DriveClient;
use crate::auth::oauth_pkce::{self, ClientConfig};
use crate::auth::{google_client_config, TokenStore, Tokens};
use crate::provider::{AuthStatus, ChangePage, ItemId, Provider, ProviderError, RemoteFile};
use reqwest::blocking::Client;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const REFRESH_SKEW: i64 = 60;

pub struct GoogleDriveProvider {
    cfg: ClientConfig,
    http: Client,
    tokens: Mutex<Tokens>,
    store: TokenStore,
    /// Why the stored credential failed to load (None = fine).
    load_error: Option<String>,
}

impl GoogleDriveProvider {
    pub fn open(store: TokenStore) -> Result<Self, String> {
        let cfg = google_client_config()?;
        let (tokens, load_error) = match store.load() {
            Ok(t) => (t, None),
            Err(e) => (Tokens::default(), Some(e)),
        };
        let http = Client::builder()
            .user_agent("osdrive/0.1")
            .timeout(Duration::from_secs(300))
            .connect_timeout(Duration::from_secs(15))
            .build()
            .map_err(|e| format!("http client: {e}"))?;
        Ok(Self { cfg, http, tokens: Mutex::new(tokens), store, load_error })
    }

    /// Persists a token set back through the configured store (merge-preserves sibling keys
    /// like `client_id` when the store is a file shared with client credentials).
    pub fn persist(&self, tokens: &Tokens) -> Result<(), String> {
        self.store.save(tokens)
    }

    fn with_access_token(&self) -> Result<DriveClient, ProviderError> {
        if let Some(err) = &self.load_error {
            return Err(ProviderError::Backend { status: None, message: err.clone() });
        }
        let mut guard = self.tokens.lock().expect("tokens lock");
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64);
        let fresh = guard
            .access_token
            .is_some()
            && guard.expires_at.map(|e| now.map(|n| e - REFRESH_SKEW > n).unwrap_or(true)).unwrap_or(false);
        if !fresh {
            let refresh_token = guard.refresh_token.clone().ok_or_else(|| {
                ProviderError::Backend {
                    status: None,
                    message: "not signed in (no refresh token); run `osdrive auth login --token-file <path>`".into(),
                }
            })?;
            let new = oauth_pkce::refresh(&self.cfg, &refresh_token)
                .map_err(|m| ProviderError::Backend { status: None, message: m })?;
            // A rotated refresh token must not be lost (best-effort; warn loudly on failure).
            if new.refresh_token.as_deref() != Some(refresh_token.as_str()) {
                if let Err(e) = self.store.save(&new) {
                    eprintln!("warning: could not persist rotated refresh token: {e}");
                }
            }
            *guard = new;
        }
        let token = guard.access_token.clone().expect("access token present after refresh");
        Ok(DriveClient::with_http(self.http.clone(), token))
    }

    /// Erased constructor so callers outside `backends::gdrive` never name a Drive type.
    pub fn open_boxed(store: TokenStore) -> Result<Box<dyn Provider>, String> {
        Ok(Box::new(Self::open(store)?))
    }

    pub fn account(&self) -> Option<String> {
        self.tokens.lock().expect("tokens lock").account.clone()
    }
}

impl Provider for GoogleDriveProvider {
    fn kind(&self) -> &'static str {
        "gdrive"
    }

    fn display_name(&self) -> String {
        match self.account() {
            Some(a) => format!("Google Drive — {a}"),
            None => "Google Drive".to_string(),
        }
    }

    fn auth_status(&self) -> AuthStatus {
        let guard = self.tokens.lock().expect("tokens lock");
        if guard.refresh_token.is_some() && self.load_error.is_none() {
            AuthStatus::SignedIn
        } else {
            AuthStatus::SignedOut
        }
    }

    fn list(&self, parent: Option<&ItemId>) -> Result<Vec<RemoteFile>, ProviderError> {
        self.with_access_token()?.list(parent)
    }

    fn get(&self, id: &ItemId) -> Result<RemoteFile, ProviderError> {
        self.with_access_token()?.get_file(id)
    }

    fn search(&self, query: &str) -> Result<Vec<RemoteFile>, ProviderError> {
        self.with_access_token()?.search(query)
    }

    fn poll_changes(&self, cursor: Option<&str>) -> Result<ChangePage, ProviderError> {
        self.with_access_token()?.list_changes(cursor)
    }

    fn delete(&self, id: &ItemId, permanent: bool) -> Result<(), ProviderError> {
        self.with_access_token()?.delete_file(id, permanent)
    }

    fn download(&self, id: &ItemId, dest: &Path) -> Result<u64, ProviderError> {
        self.with_access_token()?.download(id, dest)
    }

    fn upload(
        &self,
        local_path: &Path,
        parent: Option<&ItemId>,
    ) -> Result<ItemId, ProviderError> {
        self.upload_resumable(local_path, parent, None, &mut |_, _| {})
    }

    fn upload_resumable(
        &self,
        local_path: &Path,
        parent: Option<&ItemId>,
        session: Option<&str>,
        progress: &mut dyn FnMut(u64, &str),
    ) -> Result<ItemId, ProviderError> {
        self.with_access_token()?.upload_resumable(local_path, parent, session, progress)
    }
}
