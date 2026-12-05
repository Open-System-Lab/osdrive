//! Provider boundary (plan §2). UI/CLI may import this module, never `backends` or `auth`.
//!
//! ponytail: methods are synchronous rather than `async_trait` boxes — the v1 CLI drives them from
//! one thread and GPUI work is a background executor call. Upgrade path: add `async_trait` boxing
//! when the transfer engine (P2) needs concurrent in-flight downloads.

pub mod error;
pub mod model;

pub use error::ProviderError;
pub use model::{AuthStatus, ChangeEvent, ChangePage, ContentHash, ItemCapabilities, ItemId, ItemKind, RemoteFile};

use std::path::Path;

pub trait Provider: Send + Sync {
    /// Stable machine key for keychain/DB scoping (e.g. "gdrive").
    fn kind(&self) -> &'static str;
    /// Display label for the status bar (e.g. "Google Drive — alice@example.com").
    fn display_name(&self) -> String;

    fn auth_status(&self) -> AuthStatus;

    /// Single-folder listing; `None` means the backend root.
    fn list(&self, parent: Option<&ItemId>) -> Result<Vec<RemoteFile>, ProviderError>;

    fn get(&self, id: &ItemId) -> Result<RemoteFile, ProviderError>;

    /// Server-side name search (Drive `q = name contains ...`); merged with local FTS results.
    fn search(&self, _query: &str) -> Result<Vec<RemoteFile>, ProviderError> {
        Err(ProviderError::InvalidInput(format!("{}: search not implemented", self.kind())))
    }

    /// Cursor-based delta poll (plan §2.1). `None` cursor starts from the current remote head.
    fn poll_changes(&self, _cursor: Option<&str>) -> Result<ChangePage, ProviderError> {
        Err(ProviderError::InvalidInput(format!("{}: poll_changes not implemented", self.kind())))
    }

    /// Trash (`permanent = false`) or hard-delete an item.
    fn delete(&self, _id: &ItemId, _permanent: bool) -> Result<(), ProviderError> {
        Err(ProviderError::InvalidInput(format!("{}: delete not implemented", self.kind())))
    }

    /// Streams to `dest` and returns the number of bytes written.
    /// Writes `dest.part` and resumes from its length via `Range` + `If-Match`.
    fn download(&self, id: &ItemId, dest: &Path) -> Result<u64, ProviderError>;

    /// One-shot upload (plan §5): delegates to [`Provider::upload_resumable`] with no session.
    fn upload(&self, local_path: &Path, parent: Option<&ItemId>) -> Result<ItemId, ProviderError> {
        self.upload_resumable(local_path, parent, None, &mut |_, _| {})
    }

    /// Chunked resumable upload. `session` is a persisted session URI from an interrupted attempt;
    /// `progress` is invoked after the session starts and after every chunk with
    /// `(bytes_uploaded, session_uri)` so callers can checkpoint durably.
    fn upload_resumable(
        &self,
        local_path: &Path,
        parent: Option<&ItemId>,
        session: Option<&str>,
        progress: &mut dyn FnMut(u64, &str),
    ) -> Result<ItemId, ProviderError>;
}

#[cfg(test)]
mod tests {
    /// Guards the plan §1 boundary: no backend type leaks outside `backends/`.
    #[test]
    fn no_backend_type_outside_backends_dir() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        // Literals are split so this test file does not match itself.
        let needles = [["Google", "Drive"].concat(), ["Drive", "File"].concat()];
        let mut offenders = Vec::new();
        let mut stack = vec![root.clone()];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).expect("read src tree") {
                let path = entry.expect("dir entry").path();
                if path.is_dir() {
                    // `backends/` and `auth/` are host code, allowed to name Drive.
                    if !path.ends_with("backends") && !path.ends_with("auth") {
                        stack.push(path);
                    }
                    continue;
                }
                let src = std::fs::read_to_string(&path).unwrap_or_default();
                if needles.iter().any(|n| src.contains(n.as_str())) {
                    offenders.push(path.display().to_string());
                }
            }
        }
        assert!(offenders.is_empty(), "Drive types leaked outside backends/: {offenders:?}");
    }
}
