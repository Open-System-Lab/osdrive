//! Google Drive OAuth endpoints and token-source wiring (plan §4.1).
pub use crate::auth::ClientConfig;

pub const AUTH_URI: &str = "https://accounts.google.com/o/oauth2/v2/auth";
pub const DEFAULT_TOKEN_URI: &str = "https://oauth2.googleapis.com/token";
pub const DRIVE_SCOPE: &str = "https://www.googleapis.com/auth/drive";

/// True if the granted scope set permits Drive access.
pub fn has_drive_scope(scope: &str) -> bool {
    scope.split_whitespace().any(|s| {
        matches!(
            s,
            "https://www.googleapis.com/auth/drive"
                | "https://www.googleapis.com/auth/drive.readonly"
                | "https://www.googleapis.com/auth/drive.metadata.readonly"
        )
    })
}

pub fn client_config() -> Result<ClientConfig, String> {
    crate::auth::google_client_config()
}
