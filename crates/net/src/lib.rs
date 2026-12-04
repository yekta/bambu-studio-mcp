//! bambu-net: everything Bambu Studio does over the network.
pub mod local_config;
pub mod tls;

/// Errors returned by this crate.
#[derive(Debug, thiserror::Error, serde::Serialize)]
pub enum Error {
    /// File system error.
    #[error("io: {0}")]
    Io(String),
    /// Malformed data.
    #[error("parse: {0}")]
    Parse(String),
}
/// Result alias.
pub type Result<T, E = Error> = std::result::Result<T, E>;
