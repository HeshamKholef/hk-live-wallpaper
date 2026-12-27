//! Typed errors for hk-core. Every fallible operation returns [`Result`]
//! with one of these variants; nothing fails silently or fakes success.

use std::path::PathBuf;

/// Convenience alias used across hk-core and by platform implementors.
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Filesystem failure (create/copy/read/remove, …).
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// SQLite failure from the vault database.
    #[cfg(feature = "vault")]
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    /// JSON (de)serialisation failure (settings, archive manifest).
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    /// The request is well-formed but this build/platform cannot do it,
    /// e.g. an unknown media extension or a newer archive format version.
    #[error("unsupported: {0}")]
    Unsupported(String),

    /// A referenced entity (wallpaper, playlist, file, …) does not exist.
    /// The string describes what was looked up, e.g. `wallpaper id 7`.
    #[error("not found: {0}")]
    NotFound(String),

    /// Stored data exists but does not match what its metadata claims.
    #[error("corrupt data at {path}: expected {expected}, found {actual}")]
    Corrupt {
        path: PathBuf,
        expected: String,
        actual: String,
    },

    /// Caller supplied something invalid (empty playlist name, unsafe
    /// archive path, out-of-range setting, …).
    #[error("invalid input: {0}")]
    InvalidInput(String),

    /// Reading or writing a `.hkvault` zip archive failed.
    #[error("archive error: {0}")]
    Archive(String),

    /// A file's SHA-256 does not match the hash recorded for it.
    /// Raised during archive import before anything is inserted.
    #[error("hash mismatch: expected sha256 {expected}, computed {actual}")]
    HashMismatch { expected: String, actual: String },
}

#[cfg(feature = "vault")]
impl From<zip::result::ZipError> for Error {
    fn from(err: zip::result::ZipError) -> Self {
        Error::Archive(err.to_string())
    }
}
