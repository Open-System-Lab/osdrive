//! Drive REST v3 calls (list, get, download). Plan §1 `backends/gdrive/client.rs`.
use super::mapper::{DriveFile, to_remote_file};
use crate::provider::{ItemId, ProviderError, RemoteFile};
use reqwest::blocking::{Client, Response};
use serde::Deserialize;
use std::io::Write;
use std::path::Path;

pub struct DriveClient {
    http: Client,
    access_token: String,
}

const API: &str = "https://www.googleapis.com/drive/v3";

// ponytail: one page of up to 1000 children, no `nextPageToken` loop — P1 browses folders, not
// whole accounts. Upgrade path: follow `nextPageToken` when the list UI needs >1000 children.
const FILE_FIELDS: &str = "id,name,mimeType,parents,trashed,size,createdTime,modifiedTime,sha256Checksum,md5Checksum,version,capabilities(canDownload,canDelete,canTrash,canAddChildren)";
const LIST_FIELDS: &str = "nextPageToken,files(id,name,mimeType,parents,trashed,size,createdTime,modifiedTime,sha256Checksum,md5Checksum,version,capabilities(canDownload,canDelete,canTrash,canAddChildren))";

#[derive(Deserialize)]
struct ListResponse {
    #[serde(default)]
    files: Vec<DriveFile>,
}

impl DriveClient {
    pub fn with_http(http: Client, access_token: String) -> Self {
        Self { http, access_token }
    }

    pub fn list(&self, parent: Option<&ItemId>) -> Result<Vec<RemoteFile>, ProviderError> {
        let parent = parent.map(|p| p.0.as_str()).unwrap_or("root");
        let q = format!("'{parent}' in parents and trashed = false");
        let resp = self
            .http
            .get(format!("{API}/files"))
            .bearer_auth(&self.access_token)
            .query(&[
                ("q", q.as_str()),
                ("fields", LIST_FIELDS),
                ("pageSize", "100"),
                ("orderBy", "folder,name"),
            ])
            .send()
            .map_err(|e| ProviderError::Network(e.to_string()))?;
        let resp = check_status(resp)?;
        let body: ListResponse =
            resp.json().map_err(|e| ProviderError::Backend { status: None, message: e.to_string() })?;
        body.files.into_iter().map(to_remote_file).collect()
    }

    pub fn get_file(&self, id: &ItemId) -> Result<RemoteFile, ProviderError> {
        let resp = self
            .http
            .get(format!("{API}/files/{}", id.0))
            .bearer_auth(&self.access_token)
            .query(&[("fields", FILE_FIELDS)])
            .send()
            .map_err(|e| ProviderError::Network(e.to_string()))?;
        let resp = check_status(resp)?;
        let dto: DriveFile =
            resp.json().map_err(|e| ProviderError::Backend { status: None, message: e.to_string() })?;
        to_remote_file(dto)
    }

    /// `files.get?alt=media` streamed to `dest`; returns bytes written.
    pub fn download(&self, id: &ItemId, dest: &Path) -> Result<u64, ProviderError> {
        let resp = self
            .http
            .get(format!("{API}/files/{}", id.0))
            .bearer_auth(&self.access_token)
            .query(&[("alt", "media")])
            .send()
            .map_err(|e| ProviderError::Network(e.to_string()))?;
        if resp.status().as_u16() == 403 {
            return Err(ProviderError::NotDownloadable);
        }
        let mut resp = check_status(resp)?;
        if let Some(dir) = dest.parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir)?;
            }
        }
        let mut file = std::fs::File::create(dest)?;
        let mut written = 0u64;
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = std::io::Read::read(&mut resp, &mut buf)?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n])?;
            written += n as u64;
        }
        file.flush()?;
        Ok(written)
    }
}

fn check_status(resp: Response) -> Result<Response, ProviderError> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let code = status.as_u16();
    let body = resp.text().unwrap_or_default();
    Err(match code {
        401 => ProviderError::Unauthorized,
        403 => ProviderError::Forbidden(body),
        404 => ProviderError::NotFound(body),
        _ => ProviderError::Backend { status: Some(code), message: body },
    })
}
