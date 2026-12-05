//! Drive JSON DTO mapping. The only place Drive-specific shapes are allowed (plan §3.2 table).
use crate::provider::{
    ContentHash, ItemCapabilities, ItemId, ItemKind, ProviderError, RemoteFile,
};
use serde::Deserialize;

pub const FOLDER_MIME: &str = "application/vnd.google-apps.folder";
const SHORTCUT_MIME: &str = "application/vnd.google-apps.shortcut";
const NATIVE_PREFIX: &str = "application/vnd.google-apps.";

/// Subset of a Drive v3 `files` resource we actually consume.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct DriveFile {
    pub id: String,
    pub name: String,
    pub mime_type: Option<String>,
    pub parents: Option<Vec<String>>,
    pub trashed: Option<bool>,
    /// String-encoded 64-bit integer in the Drive API.
    pub size: Option<String>,
    pub created_time: Option<String>,
    pub modified_time: Option<String>,
    pub sha256_checksum: Option<String>,
    pub md5_checksum: Option<String>,
    pub version: Option<String>,
    /// `changes.list` marks deleted entries.
    #[serde(default)]
    pub removed: Option<bool>,
    pub capabilities: Option<DriveCapabilities>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct DriveCapabilities {
    pub can_download: Option<bool>,
    pub can_delete: Option<bool>,
    pub can_trash: Option<bool>,
    pub can_add_children: Option<bool>,
}

/// Maps one Drive `files` resource onto the normalized model.
pub fn to_remote_file(f: DriveFile) -> Result<RemoteFile, ProviderError> {
    if f.id.is_empty() {
        return Err(ProviderError::InvalidInput("drive file without id".into()));
    }
    let mime = f.mime_type.clone();
    let is_folder = mime.as_deref() == Some(FOLDER_MIME);
    let is_native = mime
        .as_deref()
        .is_some_and(|m| m.starts_with(NATIVE_PREFIX) && m != FOLDER_MIME && m != SHORTCUT_MIME);

    let size = match f.size.as_deref() {
        // Drive omits `size` for folders and cloud-native docs.
        Some(s) if !is_folder => Some(
            s.parse::<u64>()
                .map_err(|e| ProviderError::InvalidInput(format!("drive size `{s}`: {e}")))?,
        ),
        _ => None,
    };

    // sha256Checksum wins over md5Checksum when both are present (stronger digest).
    let hash = f
        .sha256_checksum
        .as_deref()
        .and_then(hex32)
        .map(ContentHash::Sha256)
        .or_else(|| f.md5_checksum.as_deref().and_then(hex16).map(ContentHash::Md5));

    let caps = f.capabilities.clone().unwrap_or_default();
    Ok(RemoteFile {
        id: ItemId(f.id),
        name: f.name,
        kind: if is_folder { ItemKind::Folder } else { ItemKind::File },
        parent_id: f.parents.and_then(|p| p.into_iter().next()).map(ItemId),
        trashed: f.trashed.unwrap_or(false),
        is_cloud_native: is_native,
        capabilities: ItemCapabilities {
            can_download: caps.can_download.unwrap_or(!is_folder && !is_native),
            can_delete: caps.can_delete.unwrap_or(true),
            can_trash: caps.can_trash.unwrap_or(true),
            can_upload_children: caps.can_add_children.unwrap_or(is_folder),
        },
        size,
        mime_type: mime,
        created_at: f.created_time.as_deref().and_then(parse_rfc3339),
        modified_at: f.modified_time.as_deref().and_then(parse_rfc3339),
        hash,
        etag: f.version,
    })
}

fn parse_rfc3339(s: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::parse_from_rfc3339(s).ok().map(|d| d.with_timezone(&chrono::Utc))
}

fn hex16(s: &str) -> Option<[u8; 16]> {
    let v = hex(s)?;
    v.try_into().ok()
}

fn hex32(s: &str) -> Option<[u8; 32]> {
    let v = hex(s)?;
    v.try_into().ok()
}

fn hex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Real-shaped Drive v3 payloads: one folder, one binary with both checksums.
    const PAYLOAD: &str = r#"{
      "files": [
        {
          "id": "1FOLDERxxxxxxxxxxxxxxxxxxxx",
          "name": "Projects",
          "mimeType": "application/vnd.google-apps.folder",
          "parents": ["0ROOTxxxxxxxxxxxxxxxxxxxx"],
          "trashed": false,
          "createdTime": "2024-01-02T03:04:05.678Z",
          "modifiedTime": "2024-05-06T07:08:09.101Z",
          "capabilities": {"canDownload": false, "canDelete": true, "canTrash": true, "canAddChildren": true},
          "version": "7"
        },
        {
          "id": "1FILEyyyyyyyyyyyyyyyyyyyyy",
          "name": "notes.txt",
          "mimeType": "text/plain",
          "parents": ["1FOLDERxxxxxxxxxxxxxxxxxxxx"],
          "trashed": false,
          "size": "1234",
          "md5Checksum": "d41d8cd98f00b204e9800998ecf8427e",
          "sha256Checksum": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
          "capabilities": {"canDownload": true},
          "version": "42"
        },
        {
          "id": "1NATIVEdoczzzzzzzzzzzzzz",
          "name": "Budget",
          "mimeType": "application/vnd.google-apps.spreadsheet",
          "parents": ["1FOLDERxxxxxxxxxxxxxxxxxxxx"]
        }
      ]
    }"#;

    #[derive(Deserialize)]
    struct ListResponse {
        files: Vec<DriveFile>,
    }

    fn mapped() -> Vec<RemoteFile> {
        let resp: ListResponse = serde_json::from_str(PAYLOAD).expect("parse payload");
        resp.files.into_iter().map(|f| to_remote_file(f).expect("map")).collect()
    }

    #[test]
    fn folder_detected_by_mime_type_and_has_no_size() {
        let items = mapped();
        let folder = &items[0];
        assert_eq!(folder.kind, ItemKind::Folder);
        assert_eq!(folder.size, None, "Drive folders carry no size");
        assert_eq!(folder.id.0, "1FOLDERxxxxxxxxxxxxxxxxxxxx");
        assert_eq!(folder.parent_id.as_ref().map(|p| p.0.as_str()), Some("0ROOTxxxxxxxxxxxxxxxxxxxx"));
        assert!(!folder.trashed);
        assert!(!folder.is_cloud_native);
        assert!(!folder.capabilities.can_download);
        assert!(folder.capabilities.can_upload_children);
        assert_eq!(folder.etag.as_deref(), Some("7"));
        assert!(folder.created_at.is_some() && folder.modified_at.is_some());
    }

    #[test]
    fn file_size_and_sha256_preferred_over_md5() {
        let items = mapped();
        let file = &items[1];
        assert_eq!(file.kind, ItemKind::File);
        assert_eq!(file.size, Some(1234));
        assert_eq!(file.mime_type.as_deref(), Some("text/plain"));
        assert!(file.capabilities.can_download);
        match file.hash.as_ref().expect("hash") {
            ContentHash::Sha256(v) => {
                assert_eq!(hex32("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"), Some(*v))
            }
            other => panic!("expected Sha256, got {other:?}"),
        }
    }

    #[test]
    fn md5_used_when_sha256_absent() {
        let dto = DriveFile {
            id: "1".into(),
            name: "a.bin".into(),
            mime_type: Some("application/octet-stream".into()),
            size: Some("9".into()),
            md5_checksum: Some("d41d8cd98f00b204e9800998ecf8427e".into()),
            ..Default::default()
        };
        let item = to_remote_file(dto).expect("map");
        assert!(matches!(item.hash, Some(ContentHash::Md5(_))));
        assert_eq!(item.size, Some(9));
    }

    #[test]
    fn cloud_native_document_is_flagged_not_downloadable() {
        let items = mapped();
        let doc = &items[2];
        assert!(doc.is_cloud_native, "google-apps.spreadsheet is cloud-native");
        assert_eq!(doc.kind, ItemKind::File);
        assert_eq!(doc.size, None);
        assert!(!doc.capabilities.can_download);
    }
}
