pub mod gdrive;
pub mod webdav;

use crate::auth::TokenStore;
use crate::provider::Provider;

/// Single-entry backend registry (plan §1: hardcoded match in v1, no dynamic plugins).
pub fn active(store: TokenStore) -> Result<Box<dyn Provider>, String> {
    gdrive::GoogleDriveProvider::open_boxed(store)
}
