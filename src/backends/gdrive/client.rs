//! Drive REST v3 calls (list, get, download, resumable upload). Plan §1 `backends/gdrive/client.rs`.
use super::mapper::{DriveFile, to_remote_file};
use crate::provider::{ChangeEvent, ChangePage, ItemId, ProviderError, RemoteFile};
use crate::transfer::retry::{parse_retry_after, should_retry, wait_for};
use reqwest::blocking::{Client, Response};
use reqwest::header::{CONTENT_RANGE, IF_MATCH, LOCATION, RANGE, RETRY_AFTER};
use serde::Deserialize;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub struct DriveClient {
    http: Client,
    access_token: String,
}

const API: &str = "https://www.googleapis.com/drive/v3";
const UPLOAD_API: &str = "https://www.googleapis.com/upload/drive/v3/files";

/// Plan §5: 8 MiB resumable chunks (Drive wants a multiple of 256 KiB).
const CHUNK_SIZE: u64 = 8 * 1024 * 1024;

// ponytail: one page of up to 1000 children, no `nextPageToken` loop — P1 browses folders, not
// whole accounts. Upgrade path: follow `nextPageToken` when the list UI needs >1000 children.
const FILE_FIELDS: &str = "id,name,mimeType,parents,trashed,size,createdTime,modifiedTime,sha256Checksum,md5Checksum,version,capabilities(canDownload,canDelete,canTrash,canAddChildren)";
const LIST_FIELDS: &str = "nextPageToken,files(id,name,mimeType,parents,trashed,size,createdTime,modifiedTime,sha256Checksum,md5Checksum,version,capabilities(canDownload,canDelete,canTrash,canAddChildren))";
const CHANGE_FIELDS: &str = "nextPageToken,newStartPageToken,changes(changeType,removed,fileId,file(id,name,mimeType,parents,trashed,size,createdTime,modifiedTime,sha256Checksum,md5Checksum,version,capabilities(canDownload,canDelete,canTrash,canAddChildren)))";

#[derive(Deserialize)]
struct ListResponse {
    #[serde(default)]
    files: Vec<DriveFile>,
}

#[derive(Deserialize)]
struct ChangeListResponse {
    #[serde(default)]
    changes: Vec<ChangeEntry>,
    next_page_token: Option<String>,
    new_start_page_token: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct ChangeEntry {
    removed: Option<bool>,
    file_id: Option<String>,
    file: Option<DriveFile>,
}

#[derive(Deserialize)]
struct StartPageToken {
    start_page_token: String,
}

/// Outcome of one resumable `PUT`.
enum Chunk {
    /// Server committed up to this byte offset; keep going.
    More(u64),
    Done(DriveFile),
}

/// Outcome of a `Content-Range: bytes */total` probe.
enum Probe {
    Offset(u64),
    Done(DriveFile),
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

    /// `files.list?q = name contains '<term>' and trashed = false` (plan §2.3 `search`).
    pub fn search(&self, query: &str) -> Result<Vec<RemoteFile>, ProviderError> {
        let term = query.replace('\\', "\\\\").replace('\'', "\\'");
        let q = format!("name contains '{term}' and trashed = false");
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

    /// `files.delete` (permanent) or `files.update?addParents=trash` (soft), per plan §2.3.
    pub fn delete_file(&self, id: &ItemId, permanent: bool) -> Result<(), ProviderError> {
        let resp = if permanent {
            self.http
                .delete(format!("{API}/files/{}", id.0))
                .bearer_auth(&self.access_token)
                .send()
                .map_err(|e| ProviderError::Network(e.to_string()))?
        } else {
            self.http
                .patch(format!("{API}/files/{}", id.0))
                .bearer_auth(&self.access_token)
                .query(&[("addParents", "trash")])
                .body(Vec::new())
                .send()
                .map_err(|e| ProviderError::Network(e.to_string()))?
        };
        let resp = check_status(resp)?;
        // Drain the body so the connection can be reused.
        let _ = resp.text().map_err(|e| ProviderError::Network(e.to_string()))?;
        Ok(())
    }

    /// Drive `changes.list`. A `None` cursor bootstraps from the current head
    /// (`changes/startPageToken`) and returns no changes — the next poll carries the deltas.
    pub fn list_changes(&self, cursor: Option<&str>) -> Result<ChangePage, ProviderError> {
        let Some(cursor) = cursor else {
            return Ok(ChangePage {
                changes: Vec::new(),
                next_cursor: self.start_page_token()?,
                has_more: false,
            });
        };
        let mut attempt = 0u32;
        loop {
            let resp = match self
                .http
                .get(format!("{API}/changes"))
                .bearer_auth(&self.access_token)
                .query(&[
                    ("pageToken", cursor),
                    ("pageSize", "100"),
                    ("includeItemsFromAllChanges", "true"),
                    ("includeRemoved", "true"),
                    ("spaces", "drive"),
                    ("fields", CHANGE_FIELDS),
                ])
                .send()
            {
                Ok(r) => r,
                Err(e) => {
                    let err = ProviderError::Network(e.to_string());
                    if !should_retry(&err, attempt) {
                        return Err(err);
                    }
                    std::thread::sleep(wait_for(attempt, None, jitter));
                    attempt += 1;
                    continue;
                }
            };
            // 410 Gone: the cursor expired; the caller must re-list from the root.
            if resp.status().as_u16() == 410 {
                return Ok(ChangePage {
                    changes: vec![ChangeEvent::ResetRequired],
                    next_cursor: String::new(),
                    has_more: false,
                });
            }
            let resp = check_status(resp)?;
            let page: ChangeListResponse =
                resp.json().map_err(|e| ProviderError::Backend { status: None, message: e.to_string() })?;
            let mut changes = Vec::new();
            for entry in &page.changes {
                match (&entry.file, entry.removed.unwrap_or(false)) {
                    (_, true) | (None, _) => {
                        let id = entry
                            .file
                            .as_ref()
                            .map(|f| ItemId(f.id.clone()))
                            .or_else(|| entry.file_id.clone().map(ItemId));
                        if let Some(id) = id {
                            changes.push(ChangeEvent::Remove(id));
                        }
                    }
                    (Some(f), false) => match to_remote_file(f.clone()) {
                        Ok(item) => changes.push(ChangeEvent::Upsert(item)),
                        // A file without an id cannot be indexed; skip it, don't abort the page.
                        Err(_) => {}
                    },
                }
            }
            let has_more = page.next_page_token.is_some();
            let next_cursor = page
                .next_page_token
                .or(page.new_start_page_token)
                .unwrap_or_default();
            return Ok(ChangePage { changes, next_cursor, has_more });
        }
    }

    /// `changes/startPageToken` — the cursor a first `poll_changes` should be given.
    fn start_page_token(&self) -> Result<String, ProviderError> {
        let resp = self
            .http
            .get(format!("{API}/changes/startPageToken"))
            .bearer_auth(&self.access_token)
            .query(&[("spaces", "drive")])
            .send()
            .map_err(|e| ProviderError::Network(e.to_string()))?;
        let resp = check_status(resp)?;
        let token: StartPageToken =
            resp.json().map_err(|e| ProviderError::Backend { status: None, message: e.to_string() })?;
        Ok(token.start_page_token)
    }

    /// `files.get?alt=media` streamed to `dest`; returns the final byte count.
    ///
    /// Plan §5 resume: bytes land in `dest.part`, and the next attempt asks for
    /// `Range: bytes=<part len>-` guarded by `If-Match: <etag>`. A moved etag (412) or a stale
    /// range (416) restarts the part instead of appending garbage.
    pub fn download(&self, id: &ItemId, dest: &Path) -> Result<u64, ProviderError> {
        let (size, etag) = self.media_meta(id)?;
        if let Some(dir) = dest.parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir)?;
            }
        }
        let part = part_path(dest);
        let mut offset = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        // A part longer than the remote file is from another revision: never append to it.
        if size.is_some_and(|s| offset > s) {
            offset = 0;
        }
        // Resuming is guarded by `If-Match: "<version>"`; a bumped version restarts the part.
        let mut resp = self.media_get(id, offset, etag.as_deref())?;
        if resp.status().as_u16() == 403 {
            return Err(ProviderError::NotDownloadable);
        }
        if offset > 0 {
            eprintln!(
                "resume: {} has {offset} bytes, asking Range: bytes={offset}- with If-Match: {} (status {})",
                part.display(),
                etag.as_deref().unwrap_or("-"),
                resp.status().as_u16()
            );
        }
        if offset > 0 && resp.status().as_u16() != 206 {
            // 200 = range ignored, 412/416 = part no longer matches: start the part over.
            let _ = std::fs::remove_file(&part);
            offset = 0;
            if resp.status().as_u16() != 200 {
                resp = self.media_get(id, 0, None)?;
                if resp.status().as_u16() == 403 {
                    return Err(ProviderError::NotDownloadable);
                }
            }
        }
        let mut resp = check_status(resp)?;
        let mut file = std::fs::OpenOptions::new().create(true).append(true).open(&part)?;
        let mut written = 0u64;
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = Read::read(&mut resp, &mut buf)?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n])?;
            written += n as u64;
        }
        file.flush()?;
        drop(file);

        let total = offset + written;
        if let Some(expected) = size {
            if total != expected {
                // Keep a short part for the next resume; drop an over-long one as corrupt.
                if total > expected {
                    let _ = std::fs::remove_file(&part);
                }
                return Err(ProviderError::Backend {
                    status: None,
                    message: format!("short download: wrote {total} of {expected} bytes"),
                });
            }
        }
        std::fs::rename(&part, dest)?;
        Ok(total)
    }

    /// Plan §5 resumable upload: 8 MiB chunks; `progress` fires after the session opens and after
    /// every committed chunk so the caller can persist the session URI + byte offset.
    pub fn upload_resumable(
        &self,
        path: &Path,
        parent: Option<&ItemId>,
        session: Option<&str>,
        progress: &mut dyn FnMut(u64, &str),
    ) -> Result<ItemId, ProviderError> {
        let total = std::fs::metadata(path)?.len();
        let uri = match session {
            Some(s) => s.to_string(),
            None => self.start_session(path, parent, total)?,
        };
        // Report the session before a byte moves: a kill right here must stay resumable.
        progress(0, &uri);

        let mut offset = match session {
            Some(_) => match self.probe(&uri, total)? {
                Probe::Done(f) => return Ok(ItemId(f.id)),
                Probe::Offset(n) => {
                    eprintln!("resume: session already has {n} of {total} bytes (308 offset probe)");
                    n
                }
            },
            None => 0,
        };
        progress(offset, &uri);

        let mut file = std::fs::File::open(path)?;
        let mut buf = vec![0u8; CHUNK_SIZE as usize];
        loop {
            if offset >= total {
                // Empty file, or the last chunk already landed: confirm before finishing.
                match self.probe(&uri, total)? {
                    Probe::Done(f) => return Ok(ItemId(f.id)),
                    Probe::Offset(n) if n > offset => offset = n,
                    Probe::Offset(n) => {
                        return Err(ProviderError::Backend {
                            status: None,
                            message: format!("resumable session stuck at byte {n} of {total}"),
                        })
                    }
                }
                continue;
            }
            let want = total.saturating_sub(offset).min(CHUNK_SIZE) as usize;
            file.seek(SeekFrom::Start(offset))?;
            let mut read = 0usize;
            while read < want {
                let n = file.read(&mut buf[read..want])?;
                if n == 0 {
                    return Err(ProviderError::Backend {
                        status: None,
                        message: format!("{} shrank while uploading", path.display()),
                    });
                }
                read += n;
            }
            let end = offset + read as u64 - 1;
            match self.put_chunk(&uri, &buf[..read], offset, end, total)? {
                Chunk::More(next) => {
                    offset = next;
                    // Durable checkpoint: a kill costs at most the chunk in flight.
                    progress(offset, &uri);
                }
                Chunk::Done(f) => {
                    progress(total, &uri);
                    return Ok(ItemId(f.id));
                }
            }
        }
    }

    fn start_session(
        &self,
        path: &Path,
        parent: Option<&ItemId>,
        total: u64,
    ) -> Result<String, ProviderError> {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "upload.bin".to_string());
        let mut meta = serde_json::Map::new();
        meta.insert("name".into(), name.into());
        if let Some(p) = parent {
            meta.insert("parents".into(), serde_json::json!([p.0]));
        }
        let resp = self
            .http
            .post(format!("{UPLOAD_API}?uploadType=resumable&fields=id,size"))
            .bearer_auth(&self.access_token)
            .header("Content-Type", "application/json; charset=UTF-8")
            .header("X-Upload-Content-Type", "application/octet-stream")
            .header("X-Upload-Content-Length", total.to_string())
            .body(serde_json::Value::Object(meta).to_string())
            .send()
            .map_err(|e| ProviderError::Network(e.to_string()))?;
        let resp = check_status(resp)?;
        resp.headers()
            .get(LOCATION)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
            .ok_or_else(|| ProviderError::Backend {
                status: None,
                message: "resumable session: response had no Location header".into(),
            })
    }

    /// `Content-Range: bytes */<total>` asks the server how much it already committed.
    fn probe(&self, uri: &str, total: u64) -> Result<Probe, ProviderError> {
        let mut attempt = 0u32;
        loop {
            let (err, retry_after) = match self
                .http
                .put(uri)
                .bearer_auth(&self.access_token)
                .header(CONTENT_RANGE, format!("bytes */{total}"))
                .header("Content-Length", "0")
                .body(Vec::new())
                .send()
            {
                Err(e) => (ProviderError::Network(e.to_string()), None),
                Ok(resp) => match resp.status().as_u16() {
                    308 => {
                        return Ok(Probe::Offset(range_end(resp.headers()).map(|e| e + 1).unwrap_or(0)))
                    }
                    200 | 201 => return Ok(Probe::Done(json_file(resp)?)),
                    _ => {
                        let ra = retry_after_of(&resp);
                        (status_error(resp), ra)
                    }
                },
            };
            if !should_retry(&err, attempt) {
                return Err(err);
            }
            std::thread::sleep(wait_for(attempt, retry_after, jitter));
            attempt += 1;
        }
    }

    /// One chunk `PUT`, retried on 429/5xx/network errors with jittered backoff + `Retry-After`.
    fn put_chunk(
        &self,
        uri: &str,
        data: &[u8],
        start: u64,
        end: u64,
        total: u64,
    ) -> Result<Chunk, ProviderError> {
        let mut attempt = 0u32;
        loop {
            let (err, retry_after) = match self
                .http
                .put(uri)
                .bearer_auth(&self.access_token)
                .header("Content-Type", "application/octet-stream")
                .header(CONTENT_RANGE, format!("bytes {start}-{end}/{total}"))
                .body(data.to_vec())
                .send()
            {
                Err(e) => (ProviderError::Network(e.to_string()), None),
                Ok(resp) => match resp.status().as_u16() {
                    308 => {
                        return Ok(Chunk::More(
                            range_end(resp.headers()).map(|e| e + 1).unwrap_or(end + 1),
                        ))
                    }
                    200 | 201 => return Ok(Chunk::Done(json_file(resp)?)),
                    _ => {
                        let ra = retry_after_of(&resp);
                        (status_error(resp), ra)
                    }
                },
            };
            if !should_retry(&err, attempt) {
                return Err(err);
            }
            std::thread::sleep(wait_for(attempt, retry_after, jitter));
            attempt += 1;
        }
    }

    fn media_version(&self, id: &ItemId) -> Result<(Option<u64>, Option<String>), ProviderError> {
        let resp = self
            .http
            .get(format!("{API}/files/{}", id.0))
            .bearer_auth(&self.access_token)
            .query(&[("fields", "id,size,version")])
            .send()
            .map_err(|e| ProviderError::Network(e.to_string()))?;
        let resp = check_status(resp)?;
        let dto: DriveFile =
            resp.json().map_err(|e| ProviderError::Backend { status: None, message: e.to_string() })?;
        Ok((dto.size.and_then(|s| s.parse().ok()), dto.version))
    }

    /// Size + revision validator in one metadata call (used by `download`).
    fn media_meta(&self, id: &ItemId) -> Result<(Option<u64>, Option<String>), ProviderError> {
        let (size, version) = self.media_version(id)?;
        Ok((size, version.map(|v| format!("\"{v}\""))))
    }

    fn media_get(&self, id: &ItemId, offset: u64, etag: Option<&str>) -> Result<Response, ProviderError> {
        let mut req = self
            .http
            .get(format!("{API}/files/{}", id.0))
            .bearer_auth(&self.access_token)
            .query(&[("alt", "media")]);
        if offset > 0 {
            req = req.header(RANGE, format!("bytes={offset}-"));
            if let Some(e) = etag {
                req = req.header(IF_MATCH, e);
            }
        }
        req.send().map_err(|e| ProviderError::Network(e.to_string()))
    }
}

/// `dest` + `.part` — the resumable body; the real name appears only when it is whole.
fn part_path(dest: &Path) -> PathBuf {
    let mut os = dest.as_os_str().to_os_string();
    os.push(".part");
    PathBuf::from(os)
}

/// Trailing byte index of a `Range: bytes=0-N` header.
fn range_end(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    headers
        .get(RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.rsplit('-').next())
        .and_then(|s| s.trim().parse().ok())
}

fn retry_after_of(resp: &Response) -> Option<std::time::Duration> {
    parse_retry_after(
        resp.headers().get(RETRY_AFTER).and_then(|v| v.to_str().ok()),
        chrono::Utc::now().timestamp(),
    )
}

fn jitter() -> f64 {
    let mut b = [0u8; 8];
    match getrandom::getrandom(&mut b) {
        Ok(()) => u64::from_le_bytes(b) as f64 / u64::MAX as f64,
        Err(_) => 0.5,
    }
}

fn json_file(resp: Response) -> Result<DriveFile, ProviderError> {
    resp.json().map_err(|e| ProviderError::Backend { status: None, message: e.to_string() })
}

fn status_error(resp: Response) -> ProviderError {
    let code = resp.status().as_u16();
    let body = resp.text().unwrap_or_default();
    match code {
        401 => ProviderError::Unauthorized,
        403 => ProviderError::Forbidden(body),
        404 => ProviderError::NotFound(body),
        _ => ProviderError::Backend { status: Some(code), message: body },
    }
}

fn check_status(resp: Response) -> Result<Response, ProviderError> {
    if resp.status().is_success() {
        return Ok(resp);
    }
    Err(status_error(resp))
}
