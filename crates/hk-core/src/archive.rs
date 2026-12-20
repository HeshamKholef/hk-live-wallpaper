//! `.hkvault` backup/restore: a zip holding `manifest.json` plus the
//! media files at their vault-relative paths.
//!
//! Cross-platform rules: every path in the archive and manifest is
//! relative and uses forward slashes. On import, every media file's
//! SHA-256 is verified against the manifest *before* anything is
//! inserted — a tampered or truncated archive inserts nothing at all.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

use rusqlite::params;
use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::error::{Error, Result};
use crate::media::MediaKind;
use crate::settings::Settings;
use crate::vault::{now_unix, sha256_reader, stored_rel_path, Vault};

/// Current `.hkvault` manifest format version.
pub const HKVAULT_FORMAT_VERSION: u32 = 1;
pub const MANIFEST_NAME: &str = "manifest.json";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub format_version: u32,
    /// Unix seconds when the backup was exported.
    pub exported_at: i64,
    pub wallpapers: Vec<ManifestWallpaper>,
    pub playlists: Vec<ManifestPlaylist>,
    pub settings: Settings,
}

/// Wallpaper metadata as stored in a manifest. No database id: ids are
/// remapped on import via `sha256`, which is the stable identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestWallpaper {
    pub sha256: String,
    pub original_name: String,
    pub stored_rel_path: String,
    pub kind: MediaKind,
    pub size_bytes: u64,
    pub added_at_unix: i64,
    pub favorite: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestPlaylist {
    pub name: String,
    pub created_at: i64,
    /// Member wallpapers by SHA-256, in playlist order.
    pub items: Vec<String>,
}

/// What an import actually did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportReport {
    pub imported: usize,
    pub duplicates_skipped: usize,
    pub playlists_restored: usize,
    pub settings_restored: bool,
}

/// Validate a manifest stored path and return its extension. The only
/// legal shape is exactly what `add_file` produces:
/// `media/<first2-of-sha>/<sha256>.<ext>` with forward slashes. Anything
/// else (absolute paths, `..`, backslashes, mismatched hash) is rejected,
/// which also makes zip-slip impossible.
fn validate_stored_rel_path(entry: &ManifestWallpaper) -> Result<String> {
    let path = &entry.stored_rel_path;
    let invalid = |why: &str| {
        Error::InvalidInput(format!(
            "manifest entry '{}' has unsafe stored path '{path}': {why}",
            entry.original_name
        ))
    };
    if entry.sha256.len() != 64
        || !entry
            .sha256
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    {
        return Err(invalid("sha256 is not 64 lowercase hex characters"));
    }
    if path.contains('\\') || path.starts_with('/') || path.split('/').any(|p| p == "..") {
        return Err(invalid("path must be relative with forward slashes"));
    }
    let ext = path
        .rsplit('.')
        .next()
        .filter(|e| !e.is_empty() && !e.contains('/'))
        .ok_or_else(|| invalid("missing extension"))?
        .to_ascii_lowercase();
    if MediaKind::from_extension(&ext)? != entry.kind {
        return Err(invalid("extension does not match recorded media kind"));
    }
    if *path != stored_rel_path(&entry.sha256, &ext) {
        return Err(invalid(
            "path does not match media/<first2>/<sha256>.<ext> layout",
        ));
    }
    Ok(ext)
}

impl Vault {
    /// Write a `.hkvault` backup of the whole vault to `dest`
    /// (parent directories are created). Fails rather than writing a
    /// backup that is missing a stored file.
    pub fn export_hkvault(&self, dest: &Path) -> Result<()> {
        let wallpapers = self.list_wallpapers()?;
        let mut manifest_wallpapers = Vec::with_capacity(wallpapers.len());
        for w in &wallpapers {
            let stored = self.stored_path(w);
            if !stored.is_file() {
                return Err(Error::NotFound(format!(
                    "stored file '{}' for wallpaper id {} (run verify_library)",
                    w.stored_rel_path, w.id
                )));
            }
            manifest_wallpapers.push(ManifestWallpaper {
                sha256: w.sha256.clone(),
                original_name: w.original_name.clone(),
                stored_rel_path: w.stored_rel_path.clone(),
                kind: w.kind,
                size_bytes: w.size_bytes,
                added_at_unix: w.added_at_unix,
                favorite: w.favorite,
            });
        }
        let mut manifest_playlists = Vec::new();
        for playlist in self.list_playlists()? {
            let items = self
                .playlist_items(playlist.id)?
                .into_iter()
                .map(|w| w.sha256)
                .collect();
            manifest_playlists.push(ManifestPlaylist {
                name: playlist.name,
                created_at: playlist.created_at,
                items,
            });
        }
        let manifest = Manifest {
            format_version: HKVAULT_FORMAT_VERSION,
            exported_at: now_unix(),
            wallpapers: manifest_wallpapers,
            playlists: manifest_playlists,
            settings: self.load_settings()?,
        };

        if let Some(parent) = dest.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let file = File::create(dest)?;
        let mut zip = ZipWriter::new(file);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        zip.start_file(MANIFEST_NAME, options)?;
        zip.write_all(serde_json::to_string_pretty(&manifest)?.as_bytes())?;

        for w in &wallpapers {
            zip.start_file(&w.stored_rel_path, options)?;
            let mut stored = File::open(self.stored_path(w))?;
            std::io::copy(&mut stored, &mut zip)?;
        }
        zip.finish()?;
        Ok(())
    }

    /// Restore a `.hkvault` backup into this vault.
    ///
    /// Phase 1 verifies *every* media entry's SHA-256 (and size, path
    /// safety and playlist references) against the manifest; any
    /// mismatch aborts with a typed error and inserts nothing.
    /// Phase 2 copies new files in, inserts metadata (preserving
    /// favorites and added-at times), restores playlists by name with
    /// ids remapped via SHA-256, and restores settings. Wallpapers
    /// whose hash is already vaulted are counted as duplicates skipped.
    pub fn import_hkvault(&self, src: &Path) -> Result<ImportReport> {
        let file = File::open(src).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                Error::NotFound(format!("archive '{}'", src.display()))
            } else {
                Error::Io(e)
            }
        })?;
        let mut zip = ZipArchive::new(file)?;

        let manifest: Manifest = {
            let mut entry = zip
                .by_name(MANIFEST_NAME)
                .map_err(|_| Error::Archive(format!("'{MANIFEST_NAME}' missing from archive")))?;
            let mut json = String::new();
            entry.read_to_string(&mut json)?;
            serde_json::from_str(&json)?
        };
        if manifest.format_version > HKVAULT_FORMAT_VERSION {
            return Err(Error::Unsupported(format!(
                "hkvault format_version {} is newer than supported {}",
                manifest.format_version, HKVAULT_FORMAT_VERSION
            )));
        }
        manifest.settings.validate()?;

        // ---- Phase 1: verify everything, insert nothing. ----
        let mut seen_hashes: HashMap<&str, ()> = HashMap::new();
        for entry in &manifest.wallpapers {
            validate_stored_rel_path(entry)?;
            if seen_hashes.insert(entry.sha256.as_str(), ()).is_some() {
                return Err(Error::InvalidInput(format!(
                    "manifest lists sha256 {} more than once",
                    entry.sha256
                )));
            }
            let mut zip_entry = zip.by_name(&entry.stored_rel_path).map_err(|_| {
                Error::Archive(format!(
                    "media entry '{}' listed in manifest is missing from archive",
                    entry.stored_rel_path
                ))
            })?;
            if zip_entry.size() != entry.size_bytes {
                return Err(Error::Corrupt {
                    path: entry.stored_rel_path.clone().into(),
                    expected: format!("{} bytes", entry.size_bytes),
                    actual: format!("{} bytes", zip_entry.size()),
                });
            }
            let actual = sha256_reader(&mut zip_entry)?;
            if actual != entry.sha256 {
                return Err(Error::HashMismatch {
                    expected: entry.sha256.clone(),
                    actual,
                });
            }
        }
        // Playlist references must resolve to a manifest wallpaper or to
        // something already in this vault.
        for playlist in &manifest.playlists {
            if playlist.name.trim().is_empty() {
                return Err(Error::InvalidInput(
                    "manifest playlist has an empty name".to_string(),
                ));
            }
            for sha in &playlist.items {
                if !seen_hashes.contains_key(sha.as_str()) && self.get_by_sha256(sha)?.is_none() {
                    return Err(Error::Corrupt {
                        path: MANIFEST_NAME.into(),
                        expected: format!("playlist '{}' item present in manifest", playlist.name),
                        actual: format!("unknown sha256 {sha}"),
                    });
                }
            }
        }

        // ---- Phase 2: copy + insert. ----
        let mut report = ImportReport {
            imported: 0,
            duplicates_skipped: 0,
            playlists_restored: 0,
            settings_restored: false,
        };
        let mut copied: Vec<std::path::PathBuf> = Vec::new();
        let insert_result = (|| -> Result<()> {
            let tx = self.conn.unchecked_transaction()?;
            for entry in &manifest.wallpapers {
                let exists: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM wallpapers WHERE sha256 = ?1)",
                    params![entry.sha256],
                    |row| row.get(0),
                )?;
                if exists {
                    report.duplicates_skipped += 1;
                    continue;
                }
                // Extract to the stored location via temp + rename.
                let dest = self.root().join(&entry.stored_rel_path);
                if let Some(parent) = dest.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let tmp = dest.with_extension(format!("tmp-{}", std::process::id()));
                {
                    let mut zip_entry = zip.by_name(&entry.stored_rel_path)?;
                    let mut out = File::create(&tmp)?;
                    std::io::copy(&mut zip_entry, &mut out)?;
                }
                std::fs::rename(&tmp, &dest)?;
                copied.push(dest);
                tx.execute(
                    "INSERT INTO wallpapers
                         (sha256, original_name, stored_rel_path, kind, size_bytes, added_at_unix, favorite)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        entry.sha256,
                        entry.original_name,
                        entry.stored_rel_path,
                        entry.kind.as_str(),
                        entry.size_bytes as i64,
                        entry.added_at_unix,
                        entry.favorite as i64
                    ],
                )?;
                report.imported += 1;
            }
            tx.commit()?;
            Ok(())
        })();
        if let Err(e) = insert_result {
            // Roll back files we placed; the DB transaction rolled itself back.
            for path in &copied {
                let _ = std::fs::remove_file(path);
            }
            return Err(e);
        }

        // Playlists: restore by name (merge into an existing playlist of
        // the same name, appending items it does not already have, in
        // manifest order), remapping ids via SHA-256.
        for manifest_playlist in &manifest.playlists {
            let playlist = match self.playlist_by_name(&manifest_playlist.name)? {
                Some(existing) => existing,
                None => {
                    self.conn.execute(
                        "INSERT INTO playlists (name, created_at) VALUES (?1, ?2)",
                        params![manifest_playlist.name, manifest_playlist.created_at],
                    )?;
                    self.get_playlist(self.conn.last_insert_rowid())?
                }
            };
            for sha in &manifest_playlist.items {
                let wallpaper = self.get_by_sha256(sha)?.ok_or_else(|| {
                    Error::NotFound(format!("wallpaper sha256 {sha} after import"))
                })?;
                self.add_to_playlist(playlist.id, wallpaper.id)?;
            }
            report.playlists_restored += 1;
        }

        self.save_settings(&manifest.settings)?;
        report.settings_restored = true;
        Ok(report)
    }
}
