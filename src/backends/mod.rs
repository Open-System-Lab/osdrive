pub mod gdrive;
pub mod webdav;

use crate::auth::TokenStore;
use crate::config::{self, Backend};
use crate::provider::Provider;

/// Backend registry (plan §1: hardcoded match in v1, no dynamic plugins). The selector lives in
/// `config.toml` (`--config` / `$OSDRIVE_CONFIG`); UI never sees this.
pub fn active(store: TokenStore) -> Result<Box<dyn Provider>, String> {
    match config::load()?.backend {
        Backend::Gdrive => gdrive::GoogleDriveProvider::open_boxed(store),
        Backend::Webdav => webdav::WebDavProvider::open_boxed(),
    }
}
