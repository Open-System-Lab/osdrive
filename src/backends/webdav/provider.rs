//! `Provider` implementation over WebDAV (plan §P4). Proves the abstraction: `ui/` is untouched.
use super::client::WebDavClient;
use crate::config;
use crate::provider::{AuthStatus, ItemId, Provider, ProviderError, RemoteFile};
use reqwest::blocking::Client;
use std::path::Path;
use std::time::Duration;

pub struct WebDavProvider {
    client: WebDavClient,
}

impl WebDavProvider {
    pub fn open() -> Result<Self, String> {
        let cfg = config::load()?;
        let url = cfg.webdav.url.clone();
        let mut creds = super::creds::load(&url)?;
        if creds.auth.trim().is_empty() {
            creds.auth = cfg.webdav.auth.clone();
        }
        let http = Client::builder()
            .user_agent("osdrive/0.1")
            .timeout(Duration::from_secs(300))
            .connect_timeout(Duration::from_secs(15))
            .build()
            .map_err(|e| format!("http client: {e}"))?;
        let client = WebDavClient::new(http, &url, creds)?;
        Ok(Self { client })
    }

    /// Erased constructor so callers outside `backends::webdav` never name a WebDAV type.
    pub fn open_boxed() -> Result<Box<dyn Provider>, String> {
        Ok(Box::new(Self::open()?))
    }
}

impl Provider for WebDavProvider {
    fn kind(&self) -> &'static str {
        "webdav"
    }

    fn display_name(&self) -> String {
        format!("WebDAV — {}", self.client.base())
    }

    fn auth_status(&self) -> AuthStatus {
        // Credentials were resolved at open() time; reaching here means they exist.
        AuthStatus::SignedIn
    }

    fn list(&self, parent: Option<&ItemId>) -> Result<Vec<RemoteFile>, ProviderError> {
        self.client.list(parent)
    }

    fn get(&self, id: &ItemId) -> Result<RemoteFile, ProviderError> {
        self.client.stat(id)
    }

    fn delete(&self, id: &ItemId, _permanent: bool) -> Result<(), ProviderError> {
        // WebDAV has no trash: a DELETE is always permanent.
        self.client.delete(id)
    }

    fn download(&self, id: &ItemId, dest: &Path) -> Result<u64, ProviderError> {
        self.client.get(id, dest)
    }

    fn upload_resumable(
        &self,
        local_path: &Path,
        parent: Option<&ItemId>,
        _session: Option<&str>,
        progress: &mut dyn FnMut(u64, &str),
    ) -> Result<ItemId, ProviderError> {
        // WebDAV PUT is not resumable; the whole file goes in one atomic request.
        self.client.put(local_path, parent, progress)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backends::webdav::creds::Creds;
    use crate::provider::Provider;

    #[test]
    fn provider_is_object_safe_and_named() {
        // Constructing without network: base_url + dummy creds only build an HTTP client.
        let client = WebDavClient::new(
            Client::new(),
            "http://127.0.0.1:18080/dav/",
            Creds { auth: "basic".into(), username: Some("u".into()), password: Some("p".into()), token: None },
        )
        .unwrap();
        let p = WebDavProvider { client };
        let dyn_p: &dyn Provider = &p;
        assert_eq!(dyn_p.kind(), "webdav");
        assert!(dyn_p.display_name().contains("127.0.0.1:18080"));
    }
}
