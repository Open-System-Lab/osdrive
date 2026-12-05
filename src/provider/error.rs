use thiserror::Error;

#[derive(Debug, Error)]
pub enum ProviderError {
    #[error("authentication required")]
    Unauthorized,
    #[error("permission denied: {0}")]
    Forbidden(String),
    #[error("item not found: {0}")]
    NotFound(String),
    #[error("cloud-native document requires export (not raw downloadable)")]
    NotDownloadable,
    #[error("invalid request: {0}")]
    InvalidInput(String),
    #[error("network error: {0}")]
    Network(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("backend error ({status:?}): {message}")]
    Backend { status: Option<u16>, message: String },
}

impl ProviderError {
    pub fn is_retryable(&self) -> bool {
        matches!(self, Self::Network(_) | Self::Backend { status: Some(429 | 500..=599), .. })
    }
}
