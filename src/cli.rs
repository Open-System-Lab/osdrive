//! Headless CLI (plan exit criterion: testable without a display). The GPUI window is opt-in
//! via `--gui` and shares the same provider/auth code paths.

use crate::auth::{google_client_config, mirror_client_to_keyring, oauth_pkce, TokenStore};
use crate::backends::active;
use crate::provider::ProviderError;
use std::path::PathBuf;
use std::process::ExitCode;

pub fn run() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Answered before any flag parsing so it works on a headless box (CI, ssh).
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("osdrive {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "--gui") {
        // The window runs before dispatch(), so the token file has to be picked up here —
        // otherwise `osdrive --gui --token-file …` silently ignores the file and the
        // window says "OS keyring unavailable" even when the tokens are on disk.
        if let Some(p) = flag_value(&args, "--token-file") {
            TokenStore::set_override(PathBuf::from(p));
        }
        return crate::gui::run();
    }
    // `--help` is a flag, so dispatch() would see no positionals; answer it here, exit 0.
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print_usage();
        return ExitCode::SUCCESS;
    }
    match dispatch(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("osdrive: {e}");
            ExitCode::FAILURE
        }
    }
}

fn dispatch(args: &[String]) -> Result<(), String> {
    // Minimal argv parsing: no clap — three subcommands, global flags with values.
    let token_file = flag_value(args, "--token-file");
    let store = TokenStore::from_opt_file(token_file.as_deref());
    // `--client-secret <path>` / `--client-file <path>`: the OAuth client JSON lives
    // wherever the user says, not only ~/.config/osdrive/google.json.
    if let Some(p) = flag_value(args, "--client-secret").or_else(|| flag_value(args, "--client-file")) {
        crate::auth::set_client_override(PathBuf::from(p));
    }
    // Backend selector + WebDAV input: `--config <path>` (else $OSDRIVE_CONFIG / XDG) and
    // `--cred-file <path>` (explicit headless creds, mirroring --token-file).
    if let Some(p) = flag_value(args, "--config") {
        crate::config::set_path_override(p);
    }
    if let Some(p) = flag_value(args, "--cred-file") {
        crate::config::set_cred_override(p);
    }
    // Positionals only: drop flags and the values that belong to them.
    let pos: Vec<&String> = {
        let mut out = Vec::new();
        let mut skip_next = false;
        for a in args {
            if skip_next {
                skip_next = false;
                continue;
            }
            if a == "--token-file" || a == "--db" {
                skip_next = true;
                continue;
            }
            if a == "--client-secret" || a == "--client-file" {
                skip_next = true;
                continue;
            }
            if a == "--config" || a == "--cred-file" {
                skip_next = true;
                continue;
            }
            if a.starts_with("--") {
                continue;
            }
            out.push(a);
        }
        out
    };

    let Some(cmd) = pos.first().map(|s| s.as_str()) else {
        print_usage();
        return Err("no command given".into());
    };
    match cmd {
        "--help" | "-h" | "help" => {
            print_usage();
            Ok(())
        }
        "list" => cmd_list(&store, pos.get(1).map(|s| s.as_str())),
        "upload" => match pos.get(1..).unwrap_or(&[]) {
            [local, rest @ ..] => cmd_upload(&store, local, rest.first().map(|s| s.as_str()), args),
            _ => Err("usage: osdrive upload <LOCAL_PATH> [PARENT_ID] [--queue]".into()),
        },
        "transfers" => match pos.get(1).map(|s| s.as_str()) {
            Some("list") => cmd_transfers_list(args),
            Some("resume") => match pos.get(2) {
                Some(id) => cmd_transfers_run(&store, Some(id), args),
                None => Err("usage: osdrive transfers resume <ID>".into()),
            },
            Some("run") => cmd_transfers_run(&store, None, args),
            Some(other) => Err(format!("unknown transfers command `{other}` (try list|resume|run)")),
            None => Err("usage: osdrive transfers <list|resume <ID>|run>".into()),
        },
        "download" => match pos.get(1..).unwrap_or(&[]) {
            [file_id, dest] => cmd_download(&store, file_id, dest, args),
            _ => Err("usage: osdrive download <FILE_ID> <DEST>".into()),
        },
        "auth" => match pos.get(1).map(|s| s.as_str()) {
            Some("login") => cmd_login(&store),
            Some("webdav") => cmd_auth_webdav(pos.get(2).map(|s| s.as_str())),
            Some(other) => Err(format!("unknown auth command `{other}` (try `auth login`|`auth webdav`)")),
            None => Err("usage: osdrive auth <login|webdav> [--token-file <path>]".into()),
        },
        "backend" => cmd_backend(pos.get(1).map(|s| s.as_str()), pos.get(2).map(|s| s.as_str())),
        "sync" => cmd_sync(args),
        "search" => match pos.get(1..) {
            Some(rest) if !rest.is_empty() => cmd_search(rest, args),
            _ => Err("usage: osdrive search <QUERY>".into()),
        },
        "browse" => cmd_browse(pos.get(1).map(|s| s.as_str()), args),
        "rm" | "delete" => {
            cmd_rm(pos.get(1).map(|s| s.as_str()), flag_present(args, "--permanent"), args)
        }
        other => Err(format!("unknown command `{other}` (try --help)")),
    }
}

fn cmd_list(store: &TokenStore, folder: Option<&str>) -> Result<(), String> {
    let provider = active(store.clone())?;
    let parent = folder.map(|f| crate::provider::ItemId(f.to_string()));
    let items = provider.list(parent.as_ref()).map_err(fmt_err)?;
    println!("{} items in {} [{}]", items.len(), folder.unwrap_or("root"), provider.display_name());
    println!("{:<6} {:>12}  {:<36}  {}", "KIND", "SIZE", "NAME", "ID");
    for it in &items {
        let kind = match it.kind {
            crate::provider::ItemKind::Folder => "dir",
            crate::provider::ItemKind::File => "file",
        };
        let size = match (it.kind, it.size) {
            (crate::provider::ItemKind::Folder, _) => "-".to_string(),
            (_, Some(s)) => s.to_string(),
            (_, None) => "-".to_string(),
        };
        println!("{kind:<6} {size:>12}  {:<36}  {}", it.name, it.id);
    }
    Ok(())
}

fn cmd_download(store: &TokenStore, file_id: &str, dest: &str, args: &[String]) -> Result<(), String> {
    let provider = active(store.clone())?;
    let id = crate::provider::ItemId(file_id.to_string());
    let meta = provider.get(&id).map_err(fmt_err)?;
    if meta.is_cloud_native || !meta.capabilities.can_download {
        return Err(format!(
            "{} is a cloud-native document ({}); it cannot be downloaded raw",
            meta.name,
            meta.mime_type.as_deref().unwrap_or("unknown type")
        ));
    }
    println!("downloading {} ({})", meta.name, meta.size.map(|s| s.to_string()).unwrap_or_else(|| "size unknown".into()));
    // Recorded so an interrupted download is resumable through `transfers resume <id>`.
    let db = open_store(args)?;
    let job = db.create(crate::store::Kind::Download, file_id, dest, meta.size)?;
    crate::transfer::run_job(&db, provider.as_ref(), &job)
}

fn cmd_upload(
    tokens: &TokenStore,
    local: &str,
    parent: Option<&str>,
    args: &[String],
) -> Result<(), String> {
    let store = open_store(args)?;
    let parent = parent.unwrap_or("root");
    let path = PathBuf::from(local);
    let size = std::fs::metadata(&path)
        .map_err(|e| format!("stat {}: {e}", path.display()))?
        .len();
    let id = store.create(
        crate::store::Kind::Upload,
        &path.to_string_lossy(),
        parent,
        Some(size),
    )?;
    println!("queued upload {id}: {} -> {parent} ({size} bytes)", path.display());
    if args.iter().any(|a| a == "--queue") {
        return Ok(());
    }
    let provider = active(tokens.clone())?;
    crate::transfer::run_job(&store, provider.as_ref(), &id)
}

fn cmd_transfers_list(args: &[String]) -> Result<(), String> {
    let store = open_store(args)?;
    let rows = store.list()?;
    if rows.is_empty() {
        println!("no transfers ({})", store.path().display());
        return Ok(());
    }
    println!(
        "{:<32} {:<8} {:<9} {:>13}  {:<28} {}",
        "ID", "KIND", "STATE", "BYTES", "SOURCE", "DEST"
    );
    for t in &rows {
        let bytes = match t.size {
            Some(s) => format!("{}/{}", t.bytes_done, s),
            None => t.bytes_done.to_string(),
        };
        println!(
            "{:<32} {:<8} {:<9} {:>13}  {:<28} {}",
            t.id,
            t.kind.as_str(),
            t.state.as_str(),
            bytes,
            t.source,
            if t.dest.is_empty() { "-" } else { &t.dest }
        );
        if let Some(err) = &t.error {
            println!("    error: {err}");
        }
        if let Some(tok) = &t.resume_token {
            // Session URIs are bearer-ish; fingerprints only.
            let shown: String = tok.chars().take(24).collect();
            println!("    resume_token: {shown}… ({} chars)", tok.len());
        }
    }
    Ok(())
}

fn cmd_transfers_run(tokens: &TokenStore, id: Option<&str>, args: &[String]) -> Result<(), String> {
    let store = std::sync::Arc::new(open_store(args)?);
    let provider: std::sync::Arc<dyn crate::provider::Provider> = active(tokens.clone())?.into();
    match id {
        Some(id) => crate::transfer::run_job(&store, provider.as_ref(), id),
        None => {
            let failed = crate::transfer::run_pending(&store, &provider)?;
            if failed > 0 {
                return Err(format!("{failed} transfer(s) failed; see `osdrive transfers list`"));
            }
            Ok(())
        }
    }
}

// --- P3: local index, delta sync, search (plan §7) ---

/// Stable per-provider account key (`gdrive:default`); `accounts.id`, plan §7.
fn account_id(provider: &dyn crate::provider::Provider) -> String {
    format!("{}:default", provider.kind())
}

fn token_store(args: &[String]) -> crate::auth::TokenStore {
    crate::auth::TokenStore::from_opt_file(flag_value(args, "--token-file").as_deref())
}

fn cmd_sync(args: &[String]) -> Result<(), String> {
    let store = open_store(args)?;
    let provider = active(token_store(args))?;
    let account = account_id(provider.as_ref());
    store.upsert_account(&account, provider.kind(), &provider.display_name())?;

    let Some(cursor) = store.sync_cursor(&account)? else {
        // First run: index the whole tree, then start from a fresh head cursor.
        let n = walk(&store, provider.as_ref(), &account, None, 0)?;
        let head = provider.poll_changes(None).map_err(fmt_err)?;
        store.set_sync_cursor(&account, Some(&head.next_cursor))?;
        println!("synced: indexed {n} items; cursor -> {}", head.next_cursor);
        return Ok(());
    };

    let page = provider.poll_changes(Some(&cursor)).map_err(fmt_err)?;
    let (ups, rem, reset) = store.apply_changes(&account, &page.changes)?;
    if reset {
        // Cursor expired (plan §2.1): full re-list, then a fresh head cursor.
        store.clear_items(&account)?;
        let n = walk(&store, provider.as_ref(), &account, None, 0)?;
        let head = provider.poll_changes(None).map_err(fmt_err)?;
        store.set_sync_cursor(&account, Some(&head.next_cursor))?;
        println!("reset: cursor expired; re-indexed {n} items; cursor -> {}", head.next_cursor);
        return Ok(());
    }
    store.set_sync_cursor(&account, Some(&page.next_cursor))?;
    println!("synced: {ups} upserted, {rem} removed; cursor -> {}", page.next_cursor);
    Ok(())
}

/// Full recursive list into `items`. Depth-capped: Drive shortcuts can cycle.
fn walk(
    store: &crate::store::Store,
    provider: &dyn crate::provider::Provider,
    account: &str,
    parent: Option<crate::provider::ItemId>,
    depth: usize,
) -> Result<usize, String> {
    if depth > 32 {
        return Err("folder depth exceeds 32; aborting full index".into());
    }
    let items = provider.list(parent.as_ref()).map_err(fmt_err)?;
    store.upsert_items(account, &items)?;
    let mut n = items.len();
    for it in &items {
        if it.kind == crate::provider::ItemKind::Folder && !it.trashed {
            n += walk(store, provider, account, Some(it.id.clone()), depth + 1)?;
        }
    }
    Ok(n)
}

/// Cache-first render + remote reconcile for one folder (acceptance: cached <50 ms).
fn cmd_browse(folder: Option<&str>, args: &[String]) -> Result<(), String> {
    let store = open_store(args)?;
    let provider = active(token_store(args))?;
    let account = account_id(provider.as_ref());
    store.upsert_account(&account, provider.kind(), &provider.display_name())?;

    let t0 = std::time::Instant::now();
    let cached = store.list_items(&account, folder)?;
    let elapsed = t0.elapsed();
    println!(
        "[cache] {} item(s) in {} rendered in {elapsed:?} ({})",
        cached.len(),
        folder.unwrap_or("root"),
        store.path().display()
    );
    for it in &cached {
        print_row(&it.item_id, &it.name, &it.kind, it.size);
    }

    // Reconcile with `list` and refresh the cache.
    let parent = folder.map(|f| crate::provider::ItemId(f.to_string()));
    let remote = provider.list(parent.as_ref()).map_err(fmt_err)?;
    store.upsert_items(&account, &remote)?;
    println!("[remote] {} item(s) reconciled in {:?}", remote.len(), t0.elapsed());
    Ok(())
}

/// Local FTS5 hit, then remote `Provider::search` merged in and cached.
fn cmd_search(terms: &[&String], args: &[String]) -> Result<(), String> {
    let query = terms.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(" ");
    let store = open_store(args)?;
    let provider = active(token_store(args))?;
    let account = account_id(provider.as_ref());
    store.upsert_account(&account, provider.kind(), &provider.display_name())?;

    let local = store.search(&account, &query, 100)?;
    println!("[local] {} hit(s) in the index ({})", local.len(), store.path().display());

    let remote = provider.search(&query).map_err(fmt_err)?;
    store.upsert_items(&account, &remote)?;
    println!("[remote] {} hit(s) merged from {}", remote.len(), provider.display_name());

    let local_ids: std::collections::HashSet<&str> =
        local.iter().map(|i| i.item_id.as_str()).collect();
    let mut total = 0usize;
    for it in &local {
        total += 1;
        print_row(&it.item_id, &it.name, &it.kind, it.size);
    }
    for f in &remote {
        if local_ids.contains(f.id.0.as_str()) {
            continue;
        }
        total += 1;
        let kind = match f.kind {
            crate::provider::ItemKind::Folder => "folder",
            crate::provider::ItemKind::File => "file",
        };
        print_row(&f.id.0, &f.name, kind, f.size);
    }
    if total == 0 {
        println!("no matches for `{query}`");
    }
    Ok(())
}

/// Trash (default) or permanently delete a remote item, then update the cache in place.
fn cmd_rm(id: Option<&str>, permanent: bool, args: &[String]) -> Result<(), String> {
    let Some(id) = id else {
        return Err("usage: osdrive rm <FILE_ID> [--permanent]".into());
    };
    let store = open_store(args)?;
    let provider = active(token_store(args))?;
    let account = account_id(provider.as_ref());
    provider
        .delete(&crate::provider::ItemId(id.to_string()), permanent)
        .map_err(fmt_err)?;
    store.remove_item(&account, id)?;
    println!("{} {id}; cache updated", if permanent { "deleted" } else { "trashed" });
    Ok(())
}

fn print_row(id: &str, name: &str, kind: &str, size: Option<u64>) {
    let size = size.map(|s| s.to_string()).unwrap_or_else(|| "-".into());
    println!("{kind:<7} {size:>12}  {id:<36}  {name}");
}

fn flag_present(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

fn open_store(args: &[String]) -> Result<crate::store::Store, String> {
    match flag_value(args, "--db") {
        Some(path) => crate::store::Store::open(&path),
        None => crate::store::Store::open_default(),
    }
}

fn cmd_login(store: &TokenStore) -> Result<(), String> {
    let cfg = google_client_config()?;
    let existing = store.load().ok();

    // Refresh flow when a refresh token already exists (the headless/provisioned path).
    if let Some(rt) = existing.as_ref().and_then(|t| t.refresh_token.clone()) {
        let mut tokens = oauth_pkce::refresh(&cfg, &rt)?;
        tokens.account = tokens.account.or_else(|| existing.as_ref().and_then(|t| t.account.clone()));
        tokens.scope = tokens.scope.or_else(|| existing.as_ref().and_then(|t| t.scope.clone()));
        store.save(&tokens)?;
        // Keep the client JSON in the keyring too: `list`/`browse`/`search` run
        // later, often from a different cwd, and used to die on "No such file or
        // directory" when the JSON had been a temp file.
        mirror_client_to_keyring();
        println!(
            "refreshed token via {} (account: {}, scope present: {})",
            store.describe(),
            tokens.account.as_deref().unwrap_or("unknown"),
            tokens.scope.as_deref().map(|s| s.contains("drive")).unwrap_or(false),
        );
        return Ok(());
    }

    // Interactive PKCE loopback login (needs a browser; desktop path).
    let tokens = oauth_pkce::login(&cfg)?;
    store.save(&tokens)?;
    mirror_client_to_keyring();
    println!(
        "signed in ({}; scope: {})",
        store.describe(),
        tokens.scope.as_deref().unwrap_or("unknown")
    );
    Ok(())
}

/// Minimal backend selector (plan §P4 step 2). No args: show; with a name: persist.
fn cmd_backend(name: Option<&str>, url: Option<&str>) -> Result<(), String> {
    let mut cfg = crate::config::load()?;
    let Some(name) = name else {
        println!(
            "backend: {} (config: {})\nwebdav.url: {}",
            cfg.backend.as_str(),
            crate::config::path().display(),
            if cfg.webdav.url.is_empty() { "-" } else { &cfg.webdav.url }
        );
        return Ok(());
    };
    cfg.backend = match name {
        "gdrive" => crate::config::Backend::Gdrive,
        "webdav" => crate::config::Backend::Webdav,
        other => return Err(format!("unknown backend `{other}` (try gdrive|webdav)")),
    };
    if let Some(url) = url {
        cfg.webdav.url = url.to_string();
    }
    crate::config::save(&cfg)?;
    println!(
        "backend -> {} (config: {})",
        cfg.backend.as_str(),
        crate::config::path().display()
    );
    Ok(())
}

/// Stores WebDAV creds in the keyring. Reads `--cred-file <path>` JSON; the file stays the
/// headless source of truth if the keyring is unavailable.
fn cmd_auth_webdav(url: Option<&str>) -> Result<(), String> {
    let cfg = crate::config::load()?;
    let url = url.map(|s| s.to_string()).unwrap_or(cfg.webdav.url.clone());
    if url.is_empty() {
        return Err("usage: osdrive auth webdav <URL> --cred-file <path>".into());
    }
    let Some(path) = crate::config::cred_override() else {
        return Err("auth webdav needs --cred-file <path> (JSON: auth/username/password or auth/token)".into());
    };
    let raw = std::fs::read_to_string(path)
        .map_err(|e| format!("read cred file {}: {e}", path.display()))?;
    let creds: crate::backends::webdav::creds::Creds =
        serde_json::from_str(&raw).map_err(|e| format!("parse cred file: {e}"))?;
    crate::backends::webdav::creds::save(&url, &creds)?;
    println!("stored WebDAV credentials for {url} in the OS keyring");
    Ok(())
}

fn fmt_err(e: ProviderError) -> String {
    e.to_string()
}

fn flag_value(args: &[String], flag: &str) -> Option<PathBuf> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from)
}

fn print_usage() {
    println!(
        "osdrive — provider-agnostic cloud drive client\n\
         \n\
         USAGE:\n\
         \x20 osdrive list [FOLDER_ID] [--token-file <path>]\n\
         \x20 osdrive download <FILE_ID> <DEST> [--token-file <path>]\n\
         \x20 osdrive upload <LOCAL_PATH> [PARENT_ID] [--queue] [--token-file <path>]\n\
         \x20 osdrive transfers <list|run|resume <ID>> [--db <path>]\n\
         \x20 osdrive auth login [--token-file <path>]\n\
         \x20 osdrive --gui                     (launch the GPUI window)\n\
         \n\
         Credentials: $OSDRIVE_GOOGLE_CLIENT, --client-secret <path>, or ~/.config/osdrive/google.json (read at runtime).\n\
         --token-file <path>      where the access/refresh tokens live (JSON, mode 0600).\n\
         --client-secret <path>   the OAuth client JSON (client_id/client_secret/token_uri/scope).\n\
         Token store: OS keyring by default; --token-file is explicit-only, 0600, no implicit fallback."
    );
    println!();
    println!(
        "P3 (local index + search):\n\
         \x20 osdrive browse [FOLDER_ID] [--db <path>]   cache-first render, then reconcile\n\
         \x20 osdrive sync [--db <path>]                 poll_changes delta into the cache\n\
         \x20 osdrive search <QUERY> [--db <path>]      local FTS5 + remote merge\n\
         \x20 osdrive rm <FILE_ID> [--permanent] [--db <path>]"
    );
    println!();
    println!(
        "P4 (WebDAV backend + selector):\n\
         \x20 osdrive backend [gdrive|webdav] [URL] [--config <path>]   select + persist backend\n\
         \x20 osdrive auth webdav [URL] --cred-file <path>             store WebDAV creds in keyring\n\
         \x20 [--config <path>]   config.toml (else $OSDRIVE_CONFIG, else ~/.config/osdrive/config.toml)\n\
         \x20 [--cred-file <path>] explicit WebDAV credential JSON (headless; never implicit plaintext)"
    );
}
