//! Media kinds and the serialisable [`Wallpaper`] record.

use std::fmt;
use std::path::Path;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// What sort of media a wallpaper file is, detected by extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaKind {
    Image,
    Gif,
    Video,
}

impl MediaKind {
    /// Detect the kind from a file extension (with or without leading dot,
    /// case-insensitive). Unknown extensions are a typed error, never a guess.
    pub fn from_extension(ext: &str) -> Result<Self> {
        let ext = ext.trim_start_matches('.').to_ascii_lowercase();
        match ext.as_str() {
            "png" | "jpg" | "jpeg" | "webp" | "bmp" => Ok(MediaKind::Image),
            "gif" => Ok(MediaKind::Gif),
            "mp4" | "webm" | "mkv" | "mov" | "avi" => Ok(MediaKind::Video),
            "" => Err(Error::Unsupported(
                "file has no extension; cannot detect media kind".to_string(),
            )),
            other => Err(Error::Unsupported(format!(
                "unknown media extension '.{other}'"
            ))),
        }
    }

    /// Detect the kind from a path's extension.
    pub fn from_path(path: &Path) -> Result<Self> {
        match path.extension().and_then(|e| e.to_str()) {
            Some(ext) => Self::from_extension(ext),
            None => Err(Error::Unsupported(format!(
                "cannot detect media kind of '{}': no usable extension",
                path.display()
            ))),
        }
    }

    /// Stable lowercase name, as stored in SQLite and in archive manifests.
    pub fn as_str(&self) -> &'static str {
        match self {
            MediaKind::Image => "image",
            MediaKind::Gif => "gif",
            MediaKind::Video => "video",
        }
    }
}

impl fmt::Display for MediaKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for MediaKind {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self> {
        match s.to_ascii_lowercase().as_str() {
            "image" => Ok(MediaKind::Image),
            "gif" => Ok(MediaKind::Gif),
            "video" => Ok(MediaKind::Video),
            other => Err(Error::Unsupported(format!("unknown media kind '{other}'"))),
        }
    }
}

/// One wallpaper in the vault. `stored_rel_path` is relative to the vault
/// root and always uses forward slashes (e.g. `media/ab/ab12….png`), so it
/// is portable across platforms and safe to put in a `.hkvault` archive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wallpaper {
    pub id: i64,
    pub sha256: String,
    pub original_name: String,
    pub stored_rel_path: String,
    pub kind: MediaKind,
    pub size_bytes: u64,
    pub added_at_unix: i64,
    pub favorite: bool,
}

/// Result of [`crate::Vault::add_file`]: the wallpaper record plus whether
/// the file was already in the vault (same SHA-256) and nothing was copied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddOutcome {
    pub wallpaper: Wallpaper,
    pub duplicate: bool,
}

/// A named, ordered collection of wallpapers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Playlist {
    pub id: i64,
    pub name: String,
    /// Unix seconds when the playlist was created (`created_at` column).
    pub created_at: i64,
}

/// One integrity problem found by [`crate::Vault::verify_library`].
/// A healthy library yields an empty vector.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "issue", rename_all = "snake_case")]
pub enum LibraryIssue {
    /// The stored file for this wallpaper is gone from disk.
    /// `path` is the vault-relative stored path (forward slashes).
    Missing { wallpaper_id: i64, path: String },
    /// The stored file exists but its SHA-256 no longer matches the
    /// hash recorded when it was added.
    Corrupt {
        wallpaper_id: i64,
        expected: String,
        actual: String,
    },
}

impl LibraryIssue {
    pub fn wallpaper_id(&self) -> i64 {
        match self {
            LibraryIssue::Missing { wallpaper_id, .. }
            | LibraryIssue::Corrupt { wallpaper_id, .. } => *wallpaper_id,
        }
    }
}
