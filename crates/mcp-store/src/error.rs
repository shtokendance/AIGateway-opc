use thiserror::Error;

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("config error: {0}")]
    Config(#[from] mcp_config::error::ConfigError),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("store error: {0}")]
    Internal(String),
}
