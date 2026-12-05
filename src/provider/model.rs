//! Normalized, provider-agnostic item model (plan §3.1). Nothing here may name a backend.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ItemId(pub String);

impl std::fmt::Display for ItemId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ItemKind {
    File,
    Folder,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContentHash {
    Md5([u8; 16]),
    Sha256([u8; 32]),
    /// Opaque HTTP/S3 ETag (multipart ETags are not plain MD5).
    ETag(String),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemCapabilities {
    pub can_download: bool,
    pub can_delete: bool,
    pub can_trash: bool,
    pub can_upload_children: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteFile {
    // --- required ---
    pub id: ItemId,
    pub name: String,
    pub kind: ItemKind,
    pub parent_id: Option<ItemId>,
    pub trashed: bool,
    pub is_cloud_native: bool,
    pub capabilities: ItemCapabilities,

    // --- optional ---
    pub size: Option<u64>,
    pub mime_type: Option<String>,
    pub created_at: Option<chrono::DateTime<chrono::Utc>>,
    pub modified_at: Option<chrono::DateTime<chrono::Utc>>,
    pub hash: Option<ContentHash>,
    pub etag: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthStatus {
    SignedOut,
    SignedIn,
    NeedsReauth,
}

/// One page of `Provider::poll_changes` deltas (plan §2.1 `ChangePage`).
#[derive(Debug, Clone)]
pub struct ChangePage {
    pub changes: Vec<ChangeEvent>,
    pub next_cursor: String,
    pub has_more: bool,
}

#[derive(Debug, Clone)]
pub enum ChangeEvent {
    Upsert(RemoteFile),
    Remove(ItemId),
    /// Cursor expired; the caller must re-list from the root.
    ResetRequired,
}
