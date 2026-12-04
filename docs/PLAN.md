# osdrive — Architecture & Build Plan

> **Scope & constraints:** `osdrive` is a provider-agnostic desktop cloud drive client written in Rust with GPUI. The UI must **never** know which backend it talks to; Google Drive is only the first backend. Architecture follows the smallest viable design: single binary crate, no plugin system, no speculative abstractions beyond the `Provider` trait, and no user config file format until a second backend ships (P4). Crate choices pin **reasoning**, not version numbers.
>
> **Current repository baseline:** `Cargo.toml` (`edition = "2024"`, currently named `gpui-drive` — keep or rename the binary/package to `osdrive` in P0) with `src/main.rs` (`println!("Hello, world!")`) and no dependencies.

---

## 1. Crate & Module Layout

Single binary crate (`src/`) rather than a Cargo workspace. Module visibility enforces the backend boundary without multi-crate boilerplate in v1: `ui/` may import `provider::*`, `store::*`, and `transfer::*` (view-facing snapshots/commands), **never** `backends::*` or `auth::*`.

```text
osdrive/
├── Cargo.toml                  # Single binary crate; rename package/bin to `osdrive` in P0
├── docs/
│   └── PLAN.md                 # This architecture & build plan
└── src/
    ├── main.rs                 # Process bootstrap: tracing, Tokio runtime, GPUI Application::run
    ├── app.rs                  # App-level wiring: constructs TokioHandle, Store, TransferEngine, active Provider
    ├── provider/
    │   ├── mod.rs              # Re-exports Provider trait, model types, error enum, stream/progress types
    │   ├── r#trait.rs          # Object-safe `Provider` async trait + AuthCapability methods
    │   ├── model.rs            # Normalized `RemoteItem`, `ItemId`, `ContentHash`, `QuotaInfo`, `ChangeSet`
    │   └── error.rs            # Unified `ProviderError` enum + `is_retryable()` classification
    ├── auth/
    │   ├── mod.rs              # Auth orchestration helpers shared across OAuth-based providers
    │   ├── oauth_pkce.rs       # OAuth 2.0 Auth Code + PKCE (`oauth2` crate) + single-flight refresh guard
    │   ├── loopback.rs         # Ephemeral `127.0.0.1:0` HTTP callback listener for desktop OAuth redirects
    │   └── token_store.rs      # OS keychain persistence (`keyring` crate) + zeroized in-memory tokens (`secrecy`)
    ├── backends/
    │   ├── mod.rs              # Backend constructor registry (hardcoded enum/match in v1; no dynamic plugins)
    │   └── gdrive/
    │       ├── mod.rs          # `GoogleDriveProvider` struct implementing `Provider`
    │       ├── auth.rs         # Google Drive OAuth endpoints, scopes, and token source wiring
    │       ├── client.rs       # Drive REST v3 `reqwest` calls (list, get, delete, search, metadata, quota, changes)
    │       ├── mapper.rs       # Maps Drive JSON DTOs <-> normalized `RemoteItem` / `ProviderError`
    │       └── resumable.rs    # Drive v3 resumable upload session init, chunk PUTs, and offset recovery
    ├── transfer/
    │   ├── mod.rs              # Re-exports `TransferEngine`, `TransferJob`, `TransferStatus`, `TransferCmd`
    │   ├── queue.rs            # Concurrency-bounded scheduler (`tokio::sync::Semaphore`), priority & state machine
    │   ├── worker.rs           # Streaming download (HTTP Range + `.part`) and checkpointed upload execution
    │   ├── retry.rs            # Exponential backoff + full jitter + `Retry-After` handling
    │   └── cache.rs            # XDG cache/data directory layout (`directories`), `.part` staging, blob LRU cleanup
    ├── store/
    │   ├── mod.rs              # Re-exports `AppStore` GPUI entity and `StoreEvent` bridge messages
    │   ├── app_state.rs        # GPUI `Entity<AppStore>`: current folder, breadcrumb stack, items, search, transfers
    │   └── index.rs            # SQLite (`rusqlite`) persistence for `accounts`, `items` (+ FTS5), and `transfers`
    └── ui/
        ├── mod.rs              # Re-exports root `DriveWindow` view and theme constants
        ├── window.rs           # Root GPUI view: layout shell, keyboard shortcuts, modal/banner host
        ├── toolbar.rs          # Breadcrumbs, search input, refresh button, upload/download actions
        ├── sidebar.rs          # Root/navigation entries (`My Drive` / `Root`, `Starred/Recent`, `Trash`, quota bar)
        ├── file_list.rs        # Virtualized/scrollable normalized `RemoteItem` table + selection + double-click nav
        ├── auth_banner.rs      # Provider-agnostic sign-in / session-expired prompt (Sign In / Sign Out buttons only)
        └── transfer_drawer.rs  # Collapsible transfer queue panel: progress bars, pause/resume/cancel/retry controls
```

**Core crate stack (reasoning-pinned):**

| Crate | Purpose | Why this crate |
| --- | --- | --- |
| `gpui` | Desktop UI framework | Project requirement; hardware-accelerated Rust UI with `Entity` state and `calloop` event loop |
| `tokio` | Async I/O runtime | Required reactor for `reqwest`/HTTP2, `TcpListener`, `Semaphore`, timers, `spawn_blocking` |
| `tokio-util` | `CancellationToken` | Cooperative cancellation across HTTP streams, retries, and dropped UI tasks |
| `async-trait` | Object-safe async trait | Makes `Provider` `dyn`-compatible so `AppStore` holds `Arc<dyn Provider>` without generics |
| `async-channel` | Multi-producer async MPSC | Runtime-agnostic bridge between Tokio workers and GPUI foreground `cx.spawn` loop |
| `reqwest` | HTTP client (`rustls-tls`, `stream`, `json`) | Streaming uploads/downloads, Range requests, proxy/TLS via `rustls` (avoids OpenSSL cross-compile pain) |
| `bytes` / `futures` | Streaming byte chunks | Standard `Stream<Item = Result<Bytes, ProviderError>>` abstraction over `reqwest` |
| `serde` / `serde_json` | Serialization | Backend DTOs, token payloads, SQLite JSON columns if needed |
| `thiserror` / `anyhow` | Errors | Typed `ProviderError` for retry/UI matching; contextual errors at app boundary |
| `oauth2` | OAuth 2.0 + PKCE | Audited PKCE (`S256`), CSRF state, token exchange, refresh request types |
| `keyring` | Credential storage | Cross-platform OS keychain (Linux Secret Service, macOS Keychain, Windows Credential Manager) |
| `secrecy` | Token wrapper | Prevents accidental `Debug` logging of bearer/refresh tokens; zeroizes on drop |
| `open` | Launch system browser | Opens OS default browser during OAuth loopback sign-in |
| `rusqlite` (`bundled`) | Local index & transfer queue | Single-file ACID store, WAL mode, FTS5 search; `bundled` avoids system `libsqlite3` drift |
| `directories` | OS cache/data dirs | Standard XDG / macOS / Windows paths (`cache_dir`, `data_local_dir`) |
| `chrono` | Timestamps | RFC 3339 parsing and UTC normalization across backends |
| `uuid` / `rand` | IDs & jitter | Local `TransferId` generation and full-jitter backoff |
| `tracing` / `tracing-subscriber` | Diagnostics | Structured logs across GPUI and Tokio threads |

---

## 2. `Provider` Trait

Because GPUI entities (`AppStore`, views) must **never** be generic over a backend type, `Provider` must be object-safe (`Arc<dyn Provider>`). Rust 2024 `async fn` in traits is not `dyn`-compatible without boxing, so `Provider` uses `#[async_trait]`.

### 2.1 Exact Signatures, Streams, and Cancellation

```rust
use async_trait::async_trait;
use bytes::Bytes;
use futures::stream::BoxStream;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub type ByteStream = BoxStream<'static, Result<Bytes, ProviderError>>;

#[derive(Debug, Clone)]
pub struct TransferProgress {
    pub bytes_done: u64,
    pub total_bytes: Option<u64>,
    /// Opaque backend cursor/URI for resuming interrupted uploads (persisted in SQLite).
    pub resume_token: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ListRequest {
    pub folder_id: Option<ItemId>, // None = backend root
    pub cursor: Option<String>,
    pub page_size: u32,            // clamped by backend (e.g. 100)
    pub include_trashed: bool,
}

#[derive(Debug, Clone)]
pub struct ListPage {
    pub items: Vec<RemoteItem>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone)]
pub struct GetRequest {
    pub item_id: ItemId,
    pub offset: u64,               // 0 for fresh download; >0 issues HTTP Range
    pub if_match_etag: Option<String>,
}

pub struct GetResponse {
    pub item: RemoteItem,
    pub stream: ByteStream,
    pub total_bytes: Option<u64>,  // remaining or full size from Content-Length / Content-Range
    pub resumed_from_offset: u64,  // 0 if server ignored Range and returned 200
}

pub struct PutRequest {
    pub parent_id: Option<ItemId>,
    pub name: String,
    pub mime_type: Option<String>,
    pub total_bytes: u64,
    pub resume_token: Option<String>, // opaque session URI / upload ID from previous attempt
    pub resume_offset: u64,
    /// Factory or chunked reader invoked by backend so retries/offset seeks work cleanly.
    pub source: Box<dyn UploadSource>,
    pub progress_tx: mpsc::Sender<TransferProgress>,
}

#[async_trait]
pub trait UploadSource: Send + Sync {
    async fn read_chunk(&mut self, offset: u64, len: usize) -> std::io::Result<Bytes>;
}

#[derive(Debug, Clone)]
pub struct SearchRequest {
    pub query: String,
    pub folder_id: Option<ItemId>,
    pub cursor: Option<String>,
    pub page_size: u32,
}

#[derive(Debug, Clone)]
pub struct ChangePage {
    pub changes: Vec<ChangeEvent>,
    pub next_cursor: String,
    pub has_more: bool,
}

#[derive(Debug, Clone)]
pub enum ChangeEvent {
    Upsert(RemoteItem),
    Remove(ItemId),
    ResetRequired, // cursor expired; caller must re-list root
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthStatus {
    SignedOut,
    SignedIn,
    NeedsReauth, // refresh token missing/revoked
}

#[async_trait]
pub trait Provider: Send + Sync {
    /// Stable machine key for keychain/DB scoping (e.g. "gdrive"); never shown to branch UI logic.
    fn kind(&self) -> &'static str;
    /// Display label for UI status bar (e.g. "Google Drive — alice@example.com").
    fn display_name(&self) -> String;

    // --- Auth behind the provider boundary ---
    async fn auth_status(&self) -> AuthStatus;
    async fn sign_in(&self, cancel: CancellationToken) -> Result<(), ProviderError>;
    async fn sign_out(&self) -> Result<(), ProviderError>;

    // --- Core 8 v1 operations ---
    async fn list(&self, req: ListRequest, cancel: CancellationToken) -> Result<ListPage, ProviderError>;

    async fn get(&self, req: GetRequest, cancel: CancellationToken) -> Result<GetResponse, ProviderError>;

    async fn put(&self, req: PutRequest, cancel: CancellationToken) -> Result<RemoteItem, ProviderError>;

    async fn delete(&self, item_id: &ItemId, permanent: bool, cancel: CancellationToken) -> Result<(), ProviderError>;

    async fn search(&self, req: SearchRequest, cancel: CancellationToken) -> Result<ListPage, ProviderError>;

    async fn metadata(&self, item_id: &ItemId, cancel: CancellationToken) -> Result<RemoteItem, ProviderError>;

    async fn quota(&self, cancel: CancellationToken) -> Result<QuotaInfo, ProviderError>;

    async fn poll_changes(
        &self,
        cursor: Option<&str>,
        cancel: CancellationToken,
    ) -> Result<ChangePage, ProviderError>;
}
```

### 2.2 `ProviderError`

```rust
#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    #[error("authentication required")]
    Unauthorized,
    #[error("permission denied: {0}")]
    Forbidden(String),
    #[error("item not found: {0}")]
    NotFound(String),
    #[error("conflict or precondition failed: {0}")]
    Conflict(String),
    #[error("rate limited")]
    RateLimited { retry_after: Option<std::time::Duration> },
    #[error("storage quota exceeded")]
    QuotaExceeded,
    #[error("cloud-native document requires export (not raw downloadable)")]
    NotDownloadable,
    #[error("operation cancelled")]
    Cancelled,
    #[error("invalid request: {0}")]
    InvalidInput(String),
    #[error("network error: {0}")]
    Network(#[from] reqwest::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("backend error ({status:?}): {message}")]
    Backend { status: Option<u16>, message: String },
}

impl ProviderError {
    pub fn is_retryable(&self) -> bool {
        matches!(
            self,
            Self::RateLimited { .. } | Self::Network(_) | Self::Backend { status: Some(500..=599), .. }
        )
    }
}
```

### 2.3 Justification of Each Method & Deliberate v1 Exclusions

- **`list`**: Paginated single-folder listing (`next_cursor`) drives lazy directory browsing without fetching the entire account tree upfront.
- **`get`**: Returns a streaming `ByteStream` with byte `offset` + `If-Match` support so the transfer engine can resume interrupted downloads without buffering whole files in RAM.
- **`put`**: Accepts an `UploadSource` + opaque `resume_token` + `progress_tx` so each backend maps upload persistence onto its native protocol (Drive resumable URI, S3 multipart `UploadId`, Dropbox `session_id`) while the transfer engine remains backend-blind.
- **`delete`**: Supports `permanent: bool` (move to trash vs hard delete); backends without trash (S3, plain WebDAV) return `InvalidInput` or document hard-delete semantics via `capabilities`.
- **`search`**: Server-side query (`q` in Drive, `files/search_v2` in Dropbox, Graph `search` in OneDrive) for P3 online search, paired with local SQLite FTS5 when indexed (backends without native search like S3/WebDAV fall back to prefix/FTS5).
- **`metadata`**: Refreshes a single item's attributes, ETag, and downloadability before transfer or after external edits.
- **`quota`**: Populates sidebar storage usage (`used / total`) in a single lightweight RPC.
- **`poll_changes`**: Cursor-based delta sync (`changes.list` in Drive, `list_folder/continue` in Dropbox, Graph `delta` in OneDrive) is chosen over a push `watch` stream because desktop clients sit behind NAT without webhook endpoints and every major drive API natively exposes cursors. Backends lacking change logs (S3/WebDAV) return `ResetRequired` on stale poll or synthesize diffs via listing.

**Deliberately excluded from `Provider` in v1:**
- `create_folder`, `move`, `rename`, `copy` (v1 is browse/download/upload-to-folder/delete; avoids folder-mutation UX and S3 prefix-rename storms until post-v1).
- `share` / `set_permissions` / ACL listing (explicit v1 non-goal).
- `list_revisions` / `restore_revision` (explicit v1 non-goal).
- `export_native_doc` format-conversion matrix (Google Docs/Sheets return `NotDownloadable` cleanly in v1 rather than building a MIME conversion picker).
- `batch` mutations and server-push `watch` streams.

---

## 3. Provider-Agnostic Data Model

### 3.1 Normalized Types

```rust
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct ItemId(pub String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ItemKind {
    File,
    Folder,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ContentHash {
    Md5([u8; 16]),
    Sha256([u8; 32]),
    QuickXor([u8; 20]),
    DropboxContentHash([u8; 32]),
    /// Opaque HTTP/S3 ETag (kept separate because S3 multipart ETags are not plain MD5).
    ETag(String),
}

#[derive(Debug, Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub struct ItemCapabilities {
    pub can_download: bool,
    pub can_delete: bool,
    pub can_trash: bool,
    pub can_upload_children: bool, // true on writable folders
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RemoteItem {
    // --- Required (every backend MUST populate) ---
    pub id: ItemId,
    pub name: String,
    pub kind: ItemKind,
    pub parent_id: Option<ItemId>,
    pub trashed: bool,
    pub is_cloud_native: bool, // e.g. Google Doc/Sheet/Slide; false elsewhere
    pub capabilities: ItemCapabilities,

    // --- Optional (backend-dependent) ---
    pub size: Option<u64>,
    pub mime_type: Option<String>,
    pub created_at: Option<chrono::DateTime<chrono::Utc>>,
    pub modified_at: Option<chrono::DateTime<chrono::Utc>>,
    pub hash: Option<ContentHash>,
    pub etag: Option<String>, // used for HTTP Range If-Match validation
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct QuotaInfo {
    pub used_bytes: u64,
    pub total_bytes: Option<u64>, // None for unlimited plans or S3/WebDAV
    pub trash_bytes: Option<u64>,
}
```

### 3.2 Design Decisions & Cross-Backend Mapping

- **IDs vs. paths:** `ItemId` is an opaque string, never assumed to be a slash-delimited path. Drive and OneDrive assign stable immutable IDs; Dropbox accepts `id:...` or lowercased path; S3 uses the full object key / prefix; WebDAV uses the percent-decoded `href` path (or `DAV:resource-id` if supported). UI breadcrumbs track a stack of `(ItemId, String)` pairs visited during navigation rather than parsing `/` out of `ItemId`.
- **Implicit vs. explicit folders:** Drive, OneDrive, Dropbox, and WebDAV expose explicit folder entities. S3 has only flat keys; the S3 backend passes `delimiter=/` and synthesizes `RemoteItem { kind: ItemKind::Folder, id: ItemId(prefix), size: None, modified_at: None, ... }` for every `CommonPrefixes` entry so the UI treats all folders identically.
- **Single `parent_id`:** Modern Drive replaces multi-parent items with shortcuts (`application/vnd.google-apps.shortcut`); keeping a single `parent_id: Option<ItemId>` matches Dropbox, OneDrive, S3, and WebDAV cleanly. (Drive shortcuts map as non-downloadable or resolved target in P1.)
- **Hashes vs. ETags:** S3 multipart ETags (`"<md5>-<parts>"`) are not whole-file MD5s, so `ContentHash::ETag` is explicitly distinct from cryptographic hashes (`Md5`, `Sha256`, `QuickXor`, `DropboxContentHash`).

| Field | Google Drive v3 | Dropbox v2 | OneDrive (Graph) | S3 | WebDAV |
| --- | --- | --- | --- | --- | --- |
| `id` (req) | `file.id` | `metadata.id` | `driveItem.id` | Object key or prefix | `DAV:href` |
| `name` (req) | `file.name` | `metadata.name` | `driveItem.name` | Last key segment | Basename of `href` |
| `kind` (req) | `mimeType == "...folder"` | `.tag == "folder"` | `folder` facet present | `CommonPrefixes` -> `Folder` | `DAV:collection` |
| `parent_id` (req) | `parents.first()` | `path_lower` parent | `parentReference.id` | Key prefix up to `/` | Parent `href` |
| `trashed` (req) | `trashed` | `false` (deleted -> removed) | `deleted` facet | `false` | `false` |
| `is_cloud_native` (req) | `application/vnd.google-apps.*` (excl. folder/shortcut) | `false` | `false` (or OneNote) | `false` | `false` |
| `capabilities` (req) | `capabilities.*` | Always writable/deletable | `shared`/role flags | Bucket IAM / writable | `DAV:current-user-privilege-set` (or true) |
| `size` (opt) | `size` (`None` for folders/Docs) | `size` (`None` for folders) | `size` | `Size` (`None` for prefix) | `getcontentlength` |
| `mime_type` (opt) | `mimeType` | `None` (derive on UI if needed) | `file.mimeType` | `HeadObject` `ContentType` | `getcontenttype` |
| `created_at` (opt) | `createdTime` | `None` | `createdDateTime` | `None` | `creationdate` |
| `modified_at` (opt) | `modifiedTime` | `server_modified` | `lastModifiedDateTime` | `LastModified` | `getlastmodified` |
| `hash` (opt) | `sha256Checksum` or `md5Checksum` | `content_hash` | `file.hashes.quickXorHash` / `sha256Hash` | `ETag(etag)` | `ETag(getetag)` |
| `etag` (opt) | `headRevisionId` / `version` | `rev` | `eTag` / `cTag` | `ETag` | `getetag` |

---

## 4. Auth Strategy

### 4.1 OAuth PKCE Loopback vs. Device Code

- **Primary flow: OAuth 2.0 Authorization Code + PKCE (`S256`) with loopback listener.**
  1. `auth/loopback.rs` binds `tokio::net::TcpListener::bind("127.0.0.1:0")` to obtain an ephemeral free port, constructing `http://127.0.0.1:<port>/callback`.
  2. `auth/oauth_pkce.rs` generates a CSPRNG `CsrfToken` + `PkceCodeChallenge::new_random_sha256()`, builds the authorization URL via `oauth2::Client`, and launches the user's browser with `open::that(url)`.
  3. The loopback listener accepts one HTTP request (bounded by `CancellationToken` + 5-minute timeout), validates `state`, writes a minimal `"Sign-in complete — you may close this tab"` HTML response, extracts `code`, and exchanges `code + code_verifier` for `access_token` + `refresh_token`.
- **Why loopback PKCE over Device Authorization Grant for v1:** Google's OAuth 2.0 TV/Device endpoint restricts allowed scopes and **does not support Google Drive scopes** (`https://www.googleapis.com/auth/drive` / `drive.readonly`). Google explicitly mandates loopback IP (`http://127.0.0.1:<port>`) with PKCE for native desktop apps. Device code remains available as a secondary fallback path inside `auth/` only for future backends that allow it (e.g., OneDrive) when no browser callback is possible.

### 4.2 Token Storage & Refresh Loop

- **Storage (`keyring` + `secrecy`):**
  - `auth/token_store.rs` persists a JSON-serialized `StoredTokens { access_token, refresh_token, expires_at, scope }` under `keyring::Entry::new("osdrive", &account_key)` (e.g. `"gdrive:default"`).
  - In memory, tokens live inside `secrecy::SecretString` so logs/panics cannot leak credentials.
  - **Headless / missing Secret Service fallback:** If D-Bus Secret Service (`gnome-keyring` / `kwallet`) is unavailable on Linux, `token_store` surfaces a clear `ProviderError::Backend` message explaining that a system keyring daemon is required — **never** silently falling back to plaintext JSON on disk in v1.
- **Single-flight refresh loop (`tokio::sync::Mutex`):**
  - Every `Provider` backend wraps its token cache in `Arc<TokenManager>` containing `tokio::sync::Mutex<Option<StoredTokens>>`.
  - Before any API call, `TokenManager::valid_access_token()` checks `expires_at - 90s`. If expired (or if a caller reports a `401 Unauthorized` with the stale token it used), it acquires the async mutex, re-checks if another task already refreshed the token, and performs **at most one** `refresh_token` exchange. This prevents concurrent transfer workers from invalidating rotating refresh tokens (critical for Dropbox/OneDrive and clean for Drive).
  - If refresh returns `invalid_grant`, `TokenManager` clears stored tokens, transitions `AuthStatus` to `NeedsReauth`, and notifies `AppStore` to display `auth_banner.rs`.

### 4.3 Per-Backend Auth Behind the Boundary

- Non-OAuth backends (S3 IAM/SigV4 keys, WebDAV Basic/Bearer) implement the exact same `Provider::auth_status / sign_in / sign_out` methods inside `backends/<name>/auth.rs`, reading/storing their secrets via `auth/token_store.rs`.
- `ui/auth_banner.rs` only observes `AuthStatus` and dispatches `AppCommand::SignIn` / `AppCommand::SignOut` — zero `oauth2` imports or token types ever cross into `store/` or `ui/`.

---

## 5. Async / GPUI Integration

### 5.1 Bridge Architecture

GPUI runs its own foreground event loop (`calloop` on Linux) and `BackgroundExecutor` (`async-task` thread pool) — **not** Tokio. `reqwest` and `tokio::net::TcpListener` require an active Tokio reactor.

```text
  [GPUI Main Thread (calloop)]                [Tokio Multi-Thread Runtime (2-4 workers)]
  ────────────────────────────                ──────────────────────────────────────────
  AppStore (Entity<AppStore>)                 Arc<dyn Provider> + TransferEngine
    │                                           ▲
    ├─ cx.spawn(async move |this, cx| {         │  1. Dispatch RPC / TransferCmd
    │    let res = tokio_handle                 │     via tokio_handle.spawn(...)
    │      .spawn(provider.list(...))           │     or transfer_cmd_tx.send(...)
    │      .await;                              │
    │    this.update(cx, |store, cx| {          │  2. Tokio workers emit StoreEvent
    │      store.apply_list(res);               │     (Progress coalesced @ ~15 Hz,
    │      cx.notify();                         │      AuthChanged, ListDelta)
    │    }).ok();                               │     into async_channel::Sender
    │  })                                       │
    │                                           ▼
    └─ Store event pump: cx.spawn(...) ◄── async_channel::Receiver<StoreEvent>
         drains events -> store.update(cx, ...) -> cx.notify()
```

- **`TokioHandle` GPUI Global:** Created once in `main.rs` (`tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()`) and stored as a GPUI `Global` (`struct TokioHandle(Handle)`). The `Runtime` owner lives in `main.rs` outside `Application::run` and shuts down cleanly after `Application::run` exits.
- **One-shot UI actions (`list`, `search`, `metadata`, `delete`, `quota`):** Views call methods on `Entity<AppStore>`, which capture inputs synchronously, call `cx.spawn(async move |this, cx| { ... })`, await `tokio_handle.spawn(async move { ... })`, and update `AppStore` via `WeakEntity::update`.
- **Long-lived push updates (transfers, polling):** `TransferEngine` emits `StoreEvent` values on an `async_channel::Sender` (bounded, e.g. capacity 256). A single `AppStore` listener spawned via `cx.spawn` awaits `rx.recv().await` and applies state mutations + `cx.notify()`.

### 5.2 Pitfalls & Mitigations

1. **Missing Tokio reactor panic:** Calling `reqwest`, `tokio::time::sleep`, or `tokio::net` directly inside GPUI `cx.spawn` or `cx.background_spawn` panics (`there is no reactor running`). **Rule:** every `Provider` and `TransferEngine` future runs strictly inside `tokio_handle.spawn(...)`.
2. **Dropping `gpui::Task` silently cancels work:** `cx.spawn(...)` returns `#[must_use] Task<R>`; dropping it aborts the future. Store active navigation tasks (`active_list_task: Option<Task<()>>`) on `AppStore` so navigating into a new folder intentionally cancels the stale load, and tie a `CancellationToken` drop-guard inside the task so the underlying Tokio HTTP call aborts too.
3. **Render storm from chunk progress:** Calling `cx.notify()` per 64 KiB network chunk floods the UI thread. **Rule:** coalesce `TransferProgress` events in `TransferEngine` (emit at most once per `66 ms` / ~15 Hz per transfer, plus final 100% completion).
4. **Blocking the GPUI foreground thread:** `rusqlite::Connection` and `keyring::Entry` (which performs synchronous D-Bus IPC!) block the calling thread. **Rule:** always execute SQLite and `keyring` calls inside `tokio::task::spawn_blocking`.
5. **Borrowing entity state across `.await`:** Read/clone request arguments inside `cx.update` *before* `.await`, hold no `App` / `Entity` borrows across `.await`, and always re-enter via `WeakEntity::update` (handling `Err` gracefully if the window closed).
6. **Shutdown hang:** Hung HTTP streams can stall `Runtime::drop`. On app exit, cancel a root `CancellationToken` and call `runtime.shutdown_timeout(Duration::from_secs(2))`.

---

## 6. Transfer Engine

### 6.1 Resumable Downloads & Uploads

- **Downloads (HTTP Range + `.part` staging):**
  1. Worker checks `transfers` table for an existing `.part` file at `<cache_dir>/part/<transfer_id>.part` and reads its byte length `offset`.
  2. Calls `provider.get(GetRequest { item_id, offset, if_match_etag })`.
  3. If `resumed_from_offset == 0` (fresh start, server ignored `Range`, or `412 Precondition Failed` because remote `etag` changed), worker truncates `.part` and restarts from 0; otherwise opens `.part` in append mode.
  4. Streams `ByteStream` through a `BufWriter` (flush every 1 MiB). On EOF, verifies `bytes_written == expected_size` (and `ContentHash` when non-`ETag` hash is available), then atomically renames (or copies+removes across filesystems) `.part` to the user's destination path.
- **Uploads (Google Drive v3 Resumable Protocol & Generic Shape):**
  - **Generic contract:** `Provider::put` receives `resume_token: Option<String>`, `resume_offset: u64`, `UploadSource`, and `progress_tx`. Whenever a backend confirms durable remote byte progress, it sends `TransferProgress { bytes_done, total_bytes, resume_token: Some(opaque_token) }`, which `worker.rs` persists to SQLite (`transfers.resume_token`, `transfers.transferred_bytes`).
  - **Google Drive v3 mapping (`backends/gdrive/resumable.rs`):**
    1. *Session init:* If `resume_token` is `None`, `POST https://www.googleapis.com/upload/drive/v3/files?uploadType=resumable` with JSON metadata (`name`, `parents`, `mimeType`) and `X-Upload-Content-Length`. Capture the `Location` header as `resume_token` (Drive keeps session URIs valid for ~1 week).
    2. *Resume probe (on restart/retry):* If `resume_token` is `Some(uri)`, send `PUT <uri>` with `Content-Length: 0` and `Content-Range: bytes */<total_bytes>`. Drive replies `308 Resume Incomplete` with `Range: bytes=0-<last_byte>` (or `200/201` if already finished, or `404/410` if expired -> clear token and restart from byte 0).
    3. *Chunked upload:* Send **8 MiB** chunks (must be a multiple of 256 KiB per Drive spec, except the final chunk) with `Content-Range: bytes <start>-<end>/<total>`. Handle `308` -> advance offset + emit checkpoint; `200`/`201` -> parse returned `RemoteItem` JSON.
  - **How future backends map to the same contract:**
    - *S3:* `resume_token` = JSON `{"upload_id": "...", "parts": [{"part": 1, "etag": "..."}]}`; `UploadPart` in 8 MiB chunks -> `CompleteMultipartUpload`.
    - *Dropbox:* `resume_token` = `session_id`; `upload_session/start` -> `upload_session/append_v2` -> `upload_session/finish`.
    - *OneDrive:* `resume_token` = Graph `uploadUrl`; identical `Content-Range` chunk `PUT`s + `GET uploadUrl` status probe.

### 6.2 Concurrency Limits, Retry/Backoff, and Cache Layout

- **Dual semaphores (anti-starvation):**
  - `transfer_sem`: **3** concurrent transfer slots total (queued FIFO, paused jobs release their permit immediately).
  - `metadata_sem`: **6** concurrent lightweight RPC slots (`list`, `metadata`, `search`, `quota`) completely separate from `transfer_sem` so large uploads/downloads never freeze folder navigation.
- **Retry & backoff (`transfer/retry.rs`):**
  - Retry only when `ProviderError::is_retryable()` is true (`RateLimited`, `Network`, `5xx`).
  - **401 handling:** `TokenManager` performs 1 transparent token refresh + single retry; second `401` fails the job as `NeedsReauth`.
  - **Backoff formula:** Exponential with full jitter: `sleep = rng(0 .. min(60s, 500ms * 2^attempt))`, overridden by `max(sleep, retry_after)` when `RateLimited { retry_after: Some(d) }` is returned. Max **6 attempts** per transient failure streak (attempt counter resets after any chunk makes forward progress).
- **Local directory layout (`directories::ProjectDirs::from("org", "opensystemlab", "osdrive")`):**
  - `<cache_dir>/part/<transfer_id>.part` — active & paused download staging files (deleted on cancel or completion).
  - `<cache_dir>/blobs/<account_id>/<safe_item_id>_<etag>` — optional "Open/Preview" temporary files (LRU-evicted above `512 MiB`).
  - `<data_local_dir>/db/osdrive.sqlite` — SQLite database (WAL + `-shm` / `-wal`).

---

## 7. Local Index & Cache (SQLite via `rusqlite`)

**Decision:** Run **in-memory only in P0–P1** (keeps P1 fast and focused on Drive + UI), then introduce SQLite (`rusqlite` with `bundled` feature, WAL mode, `PRAGMA synchronous = NORMAL`) in **P2** (`transfers` durability) and **P3** (`items` cache + `items_fts` + `sync_cursor`). All DB calls execute on a dedicated `spawn_blocking` actor or `Mutex<Connection>` via `tokio::task::spawn_blocking`.

```sql
PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;

CREATE TABLE accounts (
    id              TEXT PRIMARY KEY,        -- e.g. "gdrive:default"
    provider_kind   TEXT NOT NULL,           -- "gdrive", "webdav", ...
    display_name    TEXT NOT NULL,
    sync_cursor     TEXT,                    -- last poll_changes cursor
    quota_used      INTEGER,
    quota_total     INTEGER,
    updated_at      INTEGER NOT NULL         -- unix seconds
);

CREATE TABLE items (
    account_id      TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    item_id         TEXT NOT NULL,
    parent_id       TEXT,                    -- NULL = root
    name            TEXT NOT NULL,
    kind            TEXT NOT NULL CHECK (kind IN ('file', 'folder')),
    size            INTEGER,
    mime_type       TEXT,
    created_at      INTEGER,
    modified_at     INTEGER,
    hash_alg        TEXT,                    -- "md5" | "sha256" | "quickxor" | "dropbox" | "etag"
    hash_val        TEXT,                    -- hex/string
    etag            TEXT,
    trashed         INTEGER NOT NULL DEFAULT 0,
    is_cloud_native INTEGER NOT NULL DEFAULT 0,
    capabilities    INTEGER NOT NULL,        -- bitmask of ItemCapabilities
    fetched_at      INTEGER NOT NULL,
    PRIMARY KEY (account_id, item_id)
);

CREATE INDEX idx_items_parent ON items (account_id, parent_id, trashed, name);

CREATE VIRTUAL TABLE items_fts USING fts5(
    account_id UNINDEXED,
    item_id UNINDEXED,
    name,
    content='items',
    content_rowid='rowid'
);

CREATE TABLE transfers (
    id                TEXT PRIMARY KEY,      -- UUID
    account_id        TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    direction         TEXT NOT NULL CHECK (direction IN ('download', 'upload')),
    item_id           TEXT,                  -- remote item_id (for download, or result of upload)
    parent_id         TEXT,                  -- destination folder for upload
    file_name         TEXT NOT NULL,
    local_path        TEXT NOT NULL,
    total_bytes       INTEGER,
    transferred_bytes INTEGER NOT NULL DEFAULT 0,
    state             TEXT NOT NULL CHECK (state IN ('queued','running','paused','completed','failed','cancelled')),
    resume_token      TEXT,                  -- opaque Drive Location URI / S3 upload_id / etc.
    etag              TEXT,                  -- download Range integrity guard
    attempts          INTEGER NOT NULL DEFAULT 0,
    last_error        TEXT,
    created_at        INTEGER NOT NULL,
    updated_at        INTEGER NOT NULL
);

CREATE INDEX idx_transfers_active ON transfers (account_id, state, created_at);
```

---

## 8. Implementation Phases

| Phase | Goal | Checkable Exit Criteria | Rough Size |
| --- | --- | --- | --- |
| **P0: Skeleton + Window** | Bootable GPUI window wired to Tokio runtime, module boundaries, and mock/in-memory `Provider` stub. | 1. `cargo check && cargo test` passes with zero warnings.<br>2. App opens GPUI window with sidebar, toolbar, empty file list, and transfer drawer placeholder.<br>3. `ui/` compiles with zero imports from `backends/` or `auth/` (verified via `rg`).<br>4. Mock `Provider` test proves GPUI `cx.spawn` -> `TokioHandle` -> `async_channel` -> `cx.notify()` round-trip and task cancellation on drop. | **S** (1–2 days) |
| **P1: GDrive Read-Only Browse + Download** | Sign in to Google Drive via PKCE loopback, browse folders/pagination, inspect quota, and stream-download files. | 1. OAuth PKCE loopback acquires tokens, stores them in OS `keyring`, and silently refreshes an expired access token via single-flight guard.<br>2. File list renders root + nested folders with breadcrumb navigation and pagination ("Load more" or scroll fetch).<br>3. Selecting a file and clicking Download streams it to disk via `.part` -> atomic rename with live progress bar.<br>4. Google Docs/Sheets display as `is_cloud_native` and return a friendly non-fatal UI message instead of crashing on download.<br>5. `AuthStatus::SignedOut` / `NeedsReauth` shows `auth_banner.rs` and Sign Out clears keychain entry. | **M** (4–6 days) |
| **P2: Upload + Transfer Queue** | Persistent transfer queue (`rusqlite`), resumable Drive v3 chunked uploads, Range-resumable downloads, pause/resume/cancel/retry. | 1. SQLite `transfers` table persists queued/paused/running jobs across app restart.<br>2. Uploading a >50 MiB file uses Drive 8 MiB resumable chunks, persists `resume_token`, survives a simulated mid-transfer network drop/pause, and resumes via `308` offset probe.<br>3. Downloading a >50 MiB file resumes from `.part` byte offset via HTTP `Range` + `If-Match`.<br>4. Transfer semaphore caps active transfers at 3 while folder `list` remains responsive (`<500 ms` queue delay).<br>5. Unit tests verify exponential jitter backoff and `Retry-After` parsing on `429`/`503`. | **M** (4–5 days) |
| **P3: Search + Local Index** | Local SQLite `items` cache + FTS5 instant search + `poll_changes` delta sync + remote search merge. | 1. Navigating to a cached folder renders cached `items` immediately (`<50 ms`) then reconciles with `list`/`poll_changes`.<br>2. Background/manual `poll_changes` updates `items` and `accounts.sync_cursor` incrementally, handling `ResetRequired`.<br>3. Typing in toolbar search queries `items_fts` instantaneously and merges results from `Provider::search`.<br>4. Deleting a file removes/trashes it remotely and updates `items` + UI without full-tree reload. | **M** (3–4 days) |
| **P4: Second Backend (WebDAV)** | Prove the `Provider` abstraction by shipping a non-OAuth WebDAV backend with zero changes to `ui/`. | 1. Implement `backends/webdav/` (`PROPFIND`, `GET`, `PUT`, `DELETE`, Basic/Bearer creds in `keyring`).<br>2. Add minimal backend selector at sign-in/account setup (and only now introduce a minimal `config.toml` if persistence of server URL/backend choice is needed).<br>3. Browse, download, upload, and delete against a local WebDAV test server (e.g. `rclone serve webdav` or Nextcloud) with **zero edits to `ui/*.rs`**. | **M** (3–5 days) |

---

## 9. Risks & Unknowns (Ranked)

1. **GPUI on Linux `aarch64` / Wayland rendering & portals (Severity: High, Likelihood: Medium)**
   - *Context:* `gpui` uses `blade-graphics` (Vulkan), `calloop-wayland-source`, and `ashpd` (XDG Desktop Portal). Headless automation (`agy`) cannot inspect rendered windows or GPU driver behavior on an `aarch64` Linux display server.
   - *What must be verified empirically by a human on the target desktop:* Window creation & resize without Vulkan/Mesa (`llvmpipe` or GPU) panics, HiDPI font clarity, clipboard paste, and native file open/save dialogs via `xdg-desktop-portal`.
   - *Cheap probe (30 min):* Before starting P0 UI layout, run a minimal `gpui` window binary on the target Wayland/X11 session, open a file dialog (`cx.prompt_for_paths`), resize rapidly, and check stderr for `blade-graphics` / `ashpd` warnings.

2. **Google OAuth Verification, Testing Cap & Audit Cost (Severity: High, Likelihood: High)**
   - *Context:* Google classifies `https://www.googleapis.com/auth/drive` and `drive.readonly` as **Restricted Scopes**. Unverified GCP OAuth apps stay in "Testing" mode (max 100 test users, scary unverified-app interstitial, **refresh tokens expire every 7 days**). Publishing to Production with restricted scopes requires Google app verification plus a third-party **CASA Tier 2 security assessment** (typically $500–$15,000+ annually).
   - *Cheap probe (1 hour):* Create the GCP OAuth Desktop client in Testing mode during P1, verify whether `drive.file` (non-restricted? — no, `drive.file` cannot browse pre-existing files!) vs `drive.readonly`/`drive` triggers the 7-day token expiry, and decide early whether v1 ships as BYO-OAuth-Client-ID or invests in verification.

3. **Google Drive API Rate Limits & Burst Throttling (Severity: Medium, Likelihood: High)**
   - *Context:* Drive v3 enforces per-project (~12,000 req/min) and per-user (~1,200 req/min) quotas, returning `403 userRateLimitExceeded` or `429 Too Many Requests` during deep folder walks or many concurrent small-file uploads.
   - *Cheap probe (30 min):* Write an integration test in P1/P2 that lists 20 nested folders + uploads 30 small files concurrently, confirming `retry.rs` handles both `429` (`Retry-After`) and `403` (`rateLimitExceeded` / `userRateLimitExceeded`) without dropping transfers.

4. **Linux Secret Service (`keyring`) Absence on Minimal Wayland Compositors (Severity: Medium, Likelihood: Medium)**
   - *Context:* On Sway/Hyprland/headless-forwarded sessions without `gnome-keyring-daemon` or `kwallet`, `keyring` D-Bus calls return `NoStorageAccess` / `PlatformFailure`.
   - *Cheap probe (15 min):* Run a 10-line Rust `keyring` set/get/delete test on the target Linux environment before P1 auth work.

5. **Google Workspace Native Files (`Docs` / `Sheets` / `Slides`) (Severity: Low–Medium, Likelihood: High)**
   - *Context:* Native Google files have no `size`, cannot be downloaded via `alt=media` (`403 fileNotDownloadable`), and would break naive progress bars if treated as regular binaries.
   - *Cheap probe (15 min):* Inspect `files.get` JSON on one Google Doc in P1 and confirm `mapper.rs` sets `is_cloud_native = true`, `capabilities.can_download = false`, `size = None`.

6. **GPUI / Tokio Cross-Executor Cancellation & Lifetimes (Severity: Medium, Likelihood: Medium)**
   - *Context:* Mixing `calloop` tasks with Tokio futures can leak background HTTP streams if `Task` drop is not propagated via `CancellationToken`.
   - *Cheap probe (30 min):* Covered in P0 exit criterion #4 (drop 50 in-flight `Task` handles on rapid folder switching and assert Tokio cancels all underlying futures).

---

## 10. Explicit Non-Goals for v1

- **Sharing & Permissions UI:** No ACL viewers, link-sharing dialogs, or permission editing.
- **Offline Editing / Two-Way Local Sync Daemon:** No filesystem watcher (`notify`), background local folder mirroring, or conflict-resolution merge UI (transfers are explicit user-initiated downloads/uploads).
- **File Revisions / Version History:** No revision listing, diffing, or rollback.
- **Multi-Account Support:** Single active account/backend at a time in v1; no parallel multi-account sidebar or cross-account copy.
- **Google Docs Export Matrix / Previewer:** No format-picker export flows (PDF/DOCX/XLSX) or embedded rich document viewer.
- **Plugin System & Premature Config Format:** All backends are compiled in behind `Provider`; no dynamic libraries, and no user config file schema before P4 introduces a second backend.
