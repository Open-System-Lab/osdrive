//! Headless CLI (plan exit criterion: testable without a display). The GPUI window is opt-in
//! via `--gui` and shares the same provider/auth code paths.

use crate::auth::{google_client_config, oauth_pkce, TokenStore};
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
        crate::gui::run();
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
    // Positionals only: drop flags and the values that belong to them.
    let pos: Vec<&String> = {
        let mut out = Vec::new();
        let mut skip_next = false;
        for a in args {
            if skip_next {
                skip_next = false;
                continue;
            }
            if a == "--token-file" {
                skip_next = true;
                continue;
            }
            if a == "--client-secret" || a == "--client-file" {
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
        "download" => match pos.get(1..).unwrap_or(&[]) {
            [file_id, dest] => cmd_download(&store, file_id, dest),
            _ => Err("usage: osdrive download <FILE_ID> <DEST>".into()),
        },
        "auth" => match pos.get(1).map(|s| s.as_str()) {
            Some("login") => cmd_login(&store),
            Some(other) => Err(format!("unknown auth command `{other}` (try `auth login`)")),
            None => Err("usage: osdrive auth login [--token-file <path>]".into()),
        },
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

fn cmd_download(store: &TokenStore, file_id: &str, dest: &str) -> Result<(), String> {
    let provider = active(store.clone())?;
    let meta = provider.get(&crate::provider::ItemId(file_id.to_string())).map_err(fmt_err)?;
    if meta.is_cloud_native || !meta.capabilities.can_download {
        return Err(format!(
            "{} is a cloud-native document ({}); it cannot be downloaded raw",
            meta.name,
            meta.mime_type.as_deref().unwrap_or("unknown type")
        ));
    }
    let dest = PathBuf::from(dest);
    let n = provider
        .download(&crate::provider::ItemId(file_id.to_string()), &dest)
        .map_err(fmt_err)?;
    println!("downloaded {} -> {} ({n} bytes)", meta.name, dest.display());
    Ok(())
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
    println!(
        "signed in ({}; scope: {})",
        store.describe(),
        tokens.scope.as_deref().unwrap_or("unknown")
    );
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
         \x20 osdrive auth login [--token-file <path>]\n\
         \x20 osdrive --gui                     (launch the GPUI window)\n\
         \n\
         Credentials: $OSDRIVE_GOOGLE_CLIENT, --client-secret <path>, or ~/.config/osdrive/google.json (read at runtime).\n\
         --token-file <path>      where the access/refresh tokens live (JSON, mode 0600).\n\
         --client-secret <path>   the OAuth client JSON (client_id/client_secret/token_uri/scope).\n\
         Token store: OS keyring by default; --token-file is explicit-only, 0600, no implicit fallback."
    );
}
