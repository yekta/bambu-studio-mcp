//! The crate's error type.

use serde::Serialize;

/// Errors returned by `bambu-net`. Every variant carries a human-readable message so the
/// ops layer can hand it to agents as JSON (`{"kind": "...", "message": "..."}`).
#[derive(Debug, Clone, thiserror::Error, Serialize)]
#[serde(tag = "kind", content = "message", rename_all = "snake_case")]
pub enum Error {
    /// File system error.
    #[error("io: {0}")]
    Io(String),
    /// Malformed data (JSON, config files, protocol frames).
    #[error("parse error: {0}")]
    Parse(String),
    /// Transport-level HTTP failure (DNS, TLS, connection reset...).
    #[error("http: {0}")]
    Http(String),
    /// The cloud API answered with an error status / error envelope.
    #[error("cloud API error (HTTP {status}): {message}")]
    Api {
        /// HTTP status code.
        status: u16,
        /// Error text from the response (`error`/`message` field or body excerpt).
        message: String,
    },
    /// Not logged in, token expired or rejected.
    #[error("authentication: {0}")]
    Auth(String),
    /// TLS setup or certificate verification failed.
    #[error("tls: {0}")]
    Tls(String),
    /// MQTT connection or protocol failure.
    #[error("mqtt: {0}")]
    Mqtt(String),
    /// FTPS failure (includes the server's reply line when available).
    #[error("ftps: {0}")]
    Ftp(String),
    /// Camera stream failure.
    #[error("camera: {0}")]
    Camera(String),
    /// Operation did not complete in time.
    #[error("timed out: {0}")]
    Timeout(String),
    /// The connection is closed or was never established.
    #[error("not connected: {0}")]
    NotConnected(String),
    /// A state-changing printer command was refused because control is not enabled on this
    /// connection (see `mqtt::ConnectOptions::allow_control`).
    #[error("printer control is disabled on this connection; refusing to send `{0}`")]
    ControlNotAllowed(String),
    /// The printer rejected a command (`result: fail`, `err_code`, ...).
    #[error("printer rejected command: {0}")]
    Rejected(String),
    /// Feature not available for this printer/model/region, or not implemented natively.
    #[error("unsupported: {0}")]
    Unsupported(String),
    /// Invalid argument supplied by the caller.
    #[error("invalid argument: {0}")]
    Invalid(String),
}

/// Result alias used throughout the crate.
pub type Result<T, E = Error> = std::result::Result<T, E>;

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        if e.kind() == std::io::ErrorKind::TimedOut {
            Error::Timeout(e.to_string())
        } else {
            Error::Io(e.to_string())
        }
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error::Parse(e.to_string())
    }
}

impl From<reqwest::Error> for Error {
    fn from(e: reqwest::Error) -> Self {
        if e.is_timeout() {
            Error::Timeout(e.to_string())
        } else {
            Error::Http(e.to_string())
        }
    }
}

impl From<tokio::time::error::Elapsed> for Error {
    fn from(e: tokio::time::error::Elapsed) -> Self {
        Error::Timeout(e.to_string())
    }
}
