//! WebDAV calls (PROPFIND/GET/PUT/DELETE). Plan §P4. Backend-specific types stay in this module.
use super::creds::Creds;
use crate::provider::{ItemCapabilities, ItemId, ItemKind, ProviderError, RemoteFile};
use chrono::{DateTime, Utc};
use reqwest::blocking::{Client, Response};
use reqwest::header::AUTHORIZATION;
use reqwest::Method;
use std::io::{Read, Write};

const PROPFIND_BODY: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<d:propfind xmlns:d="DAV:"><d:prop><d:resourcetype/><d:getcontentlength/><d:getlastmodified/><d:displayname/></d:prop></d:propfind>"#;

pub struct WebDavClient {
    http: Client,
    /// Configured server URL with trailing `/` trimmed (`http://host/dav`).
    base: String,
    /// Path component of `base` without trailing slash (`""` or `/dav`).
    base_path: String,
    creds: Creds,
}

#[derive(Debug, Default, Clone)]
struct Entry {
    href: String,
    is_collection: bool,
    size: Option<u64>,
    last_modified: Option<String>,
    display_name: Option<String>,
}

impl WebDavClient {
    pub fn new(http: Client, url: &str, creds: Creds) -> Result<Self, String> {
        if url.trim().is_empty() {
            return Err("webdav.url is empty; run `osdrive backend webdav <url>`".into());
        }
        let trimmed = url.trim().trim_end_matches('/');
        let path = trimmed
            .split_once("://")
            .and_then(|(_, rest)| rest.split_once('/'))
            .map(|(_, p)| format!("/{p}"))
            .unwrap_or_default();
        Ok(Self {
            http,
            base: trimmed.to_string(),
            base_path: path.trim_end_matches('/').to_string(),
            creds,
        })
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    fn root_url(&self) -> String {
        format!("{}/", self.base)
    }

    fn item_url(&self, id: &ItemId) -> String {
        format!("{}{}", self.base, id.0)
    }

    fn auth_header(&self) -> String {
        if self.creds.is_basic() {
            use base64::Engine;
            let raw = format!(
                "{}:{}",
                self.creds.username.as_deref().unwrap_or_default(),
                self.creds.password.as_deref().unwrap_or_default()
            );
            format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(raw))
        } else {
            format!("Bearer {}", self.creds.token.as_deref().unwrap_or_default())
        }
    }

    /// Maps an absolute response href to the relative, `/`-prefixed id; `None` for the root itself.
    fn rel_id(&self, href: &str) -> Option<String> {
        let path = split_path(href);
        let rel = path.strip_prefix(&self.base_path).unwrap_or(&path);
        let rel = if rel.is_empty() {
            "/".to_string()
        } else if rel.starts_with('/') {
            rel.to_string()
        } else {
            format!("/{rel}")
        };
        // Collections come back with a trailing `/`; strip it so folder ids match child parent_id.
        let rel = rel.trim_end_matches('/');
        if rel.is_empty() { None } else { Some(rel.to_string()) }
    }

    fn to_remote_file(&self, e: &Entry, parent: Option<&ItemId>) -> Option<RemoteFile> {
        let id = self.rel_id(&e.href)?;
        let name = match e.display_name.as_ref().filter(|s| !s.is_empty()) {
            Some(n) => n.clone(),
            None => last_segment(&id),
        };
        let kind = if e.is_collection { ItemKind::Folder } else { ItemKind::File };
        Some(RemoteFile {
            id: ItemId(id),
            name,
            kind,
            parent_id: parent.cloned(),
            trashed: false,
            is_cloud_native: false,
            capabilities: ItemCapabilities {
                can_download: kind == ItemKind::File,
                can_delete: true,
                can_trash: false,
                can_upload_children: kind == ItemKind::Folder,
            },
            size: if kind == ItemKind::File { e.size } else { None },
            mime_type: None,
            created_at: None,
            modified_at: e
                .last_modified
                .as_deref()
                .and_then(|s| DateTime::parse_from_rfc2822(s).ok())
                .map(|d| d.with_timezone(&Utc)),
            hash: None,
            etag: None,
        })
    }

    fn propfind(&self, url: &str, depth: &str) -> Result<Vec<Entry>, ProviderError> {
        let resp = self
            .http
            .request(Method::from_bytes(b"PROPFIND").expect("static method"), url)
            .header(AUTHORIZATION, self.auth_header())
            .header("Depth", depth)
            .header("Content-Type", "application/xml; charset=utf-8")
            .body(PROPFIND_BODY)
            .send()
            .map_err(|e| ProviderError::Network(e.to_string()))?;
        let resp = check_status(resp)?;
        let body = resp.bytes().map_err(|e| ProviderError::Network(e.to_string()))?;
        parse_multistatus(&body)
    }

    pub fn list(&self, parent: Option<&ItemId>) -> Result<Vec<RemoteFile>, ProviderError> {
        let (url, self_id) = match parent {
            None => (self.root_url(), None),
            Some(p) => (self.item_url(p), Some(p.0.clone())),
        };
        let entries = self.propfind(&url, "1")?;
        Ok(entries
            .iter()
            .filter_map(|e| {
                let rf = self.to_remote_file(e, parent)?;
                // `Depth: 1` also returns the requested folder; drop it.
                if Some(rf.id.0.clone()) == self_id {
                    return None;
                }
                Some(rf)
            })
            .collect())
    }

    pub fn stat(&self, id: &ItemId) -> Result<RemoteFile, ProviderError> {
        let entries = self.propfind(&self.item_url(id), "0")?;
        entries
            .iter()
            .filter_map(|e| self.to_remote_file(e, None))
            .next()
            .ok_or_else(|| ProviderError::NotFound(id.0.clone()))
    }

    pub fn delete(&self, id: &ItemId) -> Result<(), ProviderError> {
        let resp = self
            .http
            .delete(self.item_url(id))
            .header(AUTHORIZATION, self.auth_header())
            .send()
            .map_err(|e| ProviderError::Network(e.to_string()))?;
        check_status(resp)?;
        Ok(())
    }

    /// GET to `dest.part`, then rename into place (atomic; never a truncated `dest`).
    pub fn get(&self, id: &ItemId, dest: &std::path::Path) -> Result<u64, ProviderError> {
        let part = dest.with_extension("part");
        let resp = self
            .http
            .get(self.item_url(id))
            .header(AUTHORIZATION, self.auth_header())
            .send()
            .map_err(|e| ProviderError::Network(e.to_string()))?;
        let mut resp = check_status(resp)?;
        let mut file = std::fs::File::create(&part)?;
        let mut buf = [0u8; 64 * 1024];
        let mut written = 0u64;
        loop {
            let n = resp.read(&mut buf).map_err(|e| ProviderError::Network(e.to_string()))?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n])?;
            written += n as u64;
        }
        file.flush()?;
        drop(file);
        std::fs::rename(&part, dest)?;
        Ok(written)
    }

    /// Whole-file PUT (WebDAV PUT is atomic per request, not chunk-resumable).
    pub fn put(
        &self,
        local: &std::path::Path,
        parent: Option<&ItemId>,
        progress: &mut dyn FnMut(u64, &str),
    ) -> Result<ItemId, ProviderError> {
        let name = percent_encode(
            &local.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
        );
        let rel = match parent {
            // CLI passes the Drive-style `root` sentinel for top-level uploads (and `list(None)`
            // is root too); treat both as the server root.
            None => format!("/{name}"),
            Some(p) if p.0.is_empty() || p.0 == "/" || p.0 == "root" => format!("/{name}"),
            Some(p) if p.0.starts_with('/') => format!("{}/{name}", p.0),
            Some(p) => format!("/{}/{name}", p.0),
        };
        let url = self.item_url(&ItemId(rel.clone()));
        let mut body = Vec::new();
        std::fs::File::open(local)?.read_to_end(&mut body)?;
        let len = body.len() as u64;
        progress(0, &url);
        let resp = self
            .http
            .put(&url)
            .header(AUTHORIZATION, self.auth_header())
            .body(body)
            .send()
            .map_err(|e| ProviderError::Network(e.to_string()))?;
        check_status(resp)?;
        progress(len, &url);
        Ok(ItemId(rel))
    }
}

fn check_status(resp: Response) -> Result<Response, ProviderError> {
    let status = resp.status();
    if status.is_success() || status.as_u16() == 207 {
        return Ok(resp);
    }
    let err = match status.as_u16() {
        401 => ProviderError::Unauthorized,
        403 => ProviderError::Forbidden("server refused the request".into()),
        404 => ProviderError::NotFound("remote path".into()),
        code => {
            let body = resp.text().unwrap_or_default();
            let snippet: String = body.chars().take(200).collect();
            ProviderError::Backend {
                status: Some(code),
                message: if snippet.is_empty() { format!("HTTP {code}") } else { snippet },
            }
        }
    };
    Err(err)
}

fn split_path(href: &str) -> String {
    let after_scheme = href.split_once("://").map(|(_, rest)| rest).unwrap_or(href);
    let path = match after_scheme.split_once('/') {
        Some((_, p)) => format!("/{p}"),
        None => "/".to_string(),
    };
    path.split(['?', '#']).next().unwrap_or("/").to_string()
}

fn last_segment(id: &str) -> String {
    let seg = id.trim_end_matches('/').rsplit('/').next().unwrap_or(id);
    percent_decode(seg)
}

/// Percent-encode one path segment (space, reserved chars, non-ASCII).
fn percent_encode(seg: &str) -> String {
    let mut out = String::new();
    for b in seg.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn percent_decode(seg: &str) -> String {
    let bytes = seg.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && bytes[i + 1].is_ascii_hexdigit()
            && bytes[i + 2].is_ascii_hexdigit()
        {
            out.push(u8::from_str_radix(&seg[i + 1..i + 3], 16).unwrap_or(b'?'));
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_multistatus(body: &[u8]) -> Result<Vec<Entry>, ProviderError> {
    use quick_xml::events::Event;
    use quick_xml::Reader;

    let mut reader = Reader::from_reader(body);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut entries = Vec::new();
    let mut cur: Option<Entry> = None;
    let mut in_collection = false;
    let mut text_target: Option<&'static str> = None;
    let mut text = String::new();
    loop {
        let ev = reader.read_event_into(&mut buf).map_err(|e| ProviderError::Backend {
            status: None,
            message: format!("xml: {e}"),
        })?;
        match ev {
            Event::Eof => break,
            Event::Start(e) => match e.local_name().as_ref() {
                "response" => {
                    cur = Some(Entry::default());
                    in_collection = false;
                }
                "href" => {
                    text_target = Some("href");
                    text.clear();
                }
                "getcontentlength" => {
                    text_target = Some("size");
                    text.clear();
                }
                "getlastmodified" => {
                    text_target = Some("mod");
                    text.clear();
                }
                "displayname" => {
                    text_target = Some("name");
                    text.clear();
                }
                _ => {}
            },
            Event::Empty(e) if e.local_name().as_ref() == "collection" => in_collection = true,
            Event::Text(e) => {
                if text_target.is_some() {
                    let raw: &str = &e;
                    let un = quick_xml::escape::unescape(raw)
                        .map(|c| c.into_owned())
                        .unwrap_or_else(|_| raw.to_string());
                    text.push_str(&un);
                }
            }
            Event::End(e) => match e.local_name().as_ref() {
                "href" => {
                    if let Some(c) = cur.as_mut() {
                        c.href = text.clone();
                    }
                    text_target = None;
                }
                "getcontentlength" => {
                    if let Some(c) = cur.as_mut() {
                        if let Ok(v) = text.trim().parse() {
                            c.size = Some(v);
                        }
                    }
                    text_target = None;
                }
                "getlastmodified" => {
                    if let Some(c) = cur.as_mut() {
                        let v = text.trim();
                        if !v.is_empty() {
                            c.last_modified = Some(v.to_string());
                        }
                    }
                    text_target = None;
                }
                "displayname" => {
                    if let Some(c) = cur.as_mut() {
                        c.display_name = Some(text.clone());
                    }
                    text_target = None;
                }
                "response" => {
                    if let Some(mut e) = cur.take() {
                        e.is_collection = in_collection;
                        entries.push(e);
                    }
                }
                _ => {}
            },
            _ => {}
        }
        buf.clear();
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multistatus_parses_files_and_folders() {
        let xml = r#"<?xml version="1.0"?>
        <d:multistatus xmlns:d="DAV:">
          <d:response><d:href>/dav/</d:href><d:propstat><d:prop>
            <d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response>
          <d:response><d:href>/dav/sub/</d:href><d:propstat><d:prop>
            <d:resourcetype><d:collection/></d:resourcetype><d:displayname>sub</d:displayname>
          </d:prop></d:propstat></d:response>
          <d:response><d:href>/dav/a%20b.txt</d:href><d:propstat><d:prop>
            <d:resourcetype/><d:getcontentlength>42</d:getcontentlength>
            <d:getlastmodified>Wed, 21 Oct 2015 07:28:00 GMT</d:getlastmodified>
            <d:displayname>a b.txt</d:displayname></d:prop></d:propstat></d:response>
        </d:multistatus>"#;
        let entries = parse_multistatus(xml.as_bytes()).unwrap();
        assert_eq!(entries.len(), 3);
        assert!(entries[0].is_collection);
        assert!(entries[1].is_collection);
        assert_eq!(entries[1].display_name.as_deref(), Some("sub"));
        assert!(!entries[2].is_collection);
        assert_eq!(entries[2].size, Some(42));
        assert!(entries[2].last_modified.is_some());
    }

    #[test]
    fn ids_are_relative_to_the_configured_base_path() {
        let c = WebDavClient::new(
            Client::new(),
            "http://127.0.0.1:18080/dav/",
            Creds { auth: "basic".into(), username: None, password: None, token: None },
        )
        .unwrap();
        assert_eq!(c.rel_id("/dav/sub/"), Some("/sub".to_string()));
        assert_eq!(c.rel_id("/dav/a%20b.txt"), Some("/a%20b.txt".to_string()));
        assert_eq!(c.rel_id("/dav/"), None); // the root itself
        assert_eq!(last_segment("/sub"), "sub");
        assert_eq!(last_segment("/a%20b.txt"), "a b.txt");
        assert_eq!(percent_encode("a b&c.txt"), "a%20b%26c.txt");
    }
}
