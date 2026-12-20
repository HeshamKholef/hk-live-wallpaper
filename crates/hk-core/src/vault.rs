//! The vault: on-disk layout plus SQLite metadata.
//!
//! ```text
//! <root>/
//!   vault.sqlite3      metadata (wallpapers, playlists, settings)
//!   media/ab/ab12….png copied media, sharded by first 2 hex chars of SHA-256
//!   thumbs/ab12….jpg   thumbnails (decoded/cached by the GUI, M2)
//! ```
//!
//! Adding a file silently copies it into `media/`; the original is never
//! moved or modified. Identical contents (same SHA-256) are stored once.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension, Row};
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};
use crate::media::{AddOutcome, LibraryIssue, MediaKind, Playlist, Wallpaper};
use crate::settings::{Settings, SETTINGS_KEY};

pub(crate) fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// SHA-256 of a file's contents, streamed in 64 KiB chunks (never loads
/// a whole video into memory). Returns lowercase hex.
pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    sha256_reader(&mut file)
}

/// SHA-256 of everything readable from `reader`, streamed. Lowercase hex.
pub fn sha256_reader(reader: &mut impl Read) -> Result<String> {
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex_lower(&hasher.finalize()))
}

/// SHA-256 of an in-memory slice. Lowercase hex.
pub fn sha256_bytes(bytes: &[u8]) -> String {
    hex_lower(&Sha256::digest(bytes))
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// Vault-relative stored path for a hash + extension, forward slashes:
/// `media/<first2>/<sha256>.<ext>`.
pub(crate) fn stored_rel_path(sha256: &str, ext: &str) -> String {
    format!("media/{}/{}.{}", &sha256[..2], sha256, ext)
}

fn wallpaper_from_row(row: &Row<'_>) -> rusqlite::Result<Wallpaper> {
    let kind_raw: String = row.get("kind")?;
    let kind = kind_raw.parse::<MediaKind>().map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Text,
            Box::new(Error::Unsupported(format!(
                "unknown media kind '{kind_raw}' in database"
            ))),
        )
    })?;
    Ok(Wallpaper {
        id: row.get("id")?,
        sha256: row.get("sha256")?,
        original_name: row.get("original_name")?,
        stored_rel_path: row.get("stored_rel_path")?,
        kind,
        size_bytes: row.get::<_, i64>("size_bytes")?.max(0) as u64,
        added_at_unix: row.get("added_at_unix")?,
        favorite: row.get::<_, i64>("favorite")? != 0,
    })
}

const WALLPAPER_COLS: &str =
    "id, sha256, original_name, stored_rel_path, kind, size_bytes, added_at_unix, favorite";

/// An opened vault. All methods take `&self`; the SQLite connection is
/// the only state besides the root path.
pub struct Vault {
    root: PathBuf,
    pub(crate) conn: Connection,
}

impl Vault {
    /// Open (creating if needed) the vault at `root`: creates `media/`
    /// and `thumbs/`, opens `vault.sqlite3` and ensures the schema.
    pub fn open(root: &Path) -> Result<Self> {
        std::fs::create_dir_all(root.join("media"))?;
        std::fs::create_dir_all(root.join("thumbs"))?;
        let conn = Connection::open(root.join("vault.sqlite3"))?;
        // WAL + busy timeout: the GUI opens short-lived Vault handles on
        // background threads (imports, verify, backup) while the UI
        // handle stays open, so concurrent readers/writers must wait
        // briefly instead of failing with SQLITE_BUSY.
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA busy_timeout = 5000;
             PRAGMA foreign_keys = ON;
             CREATE TABLE IF NOT EXISTS wallpapers (
                 id              INTEGER PRIMARY KEY,
                 sha256          TEXT NOT NULL UNIQUE,
                 original_name   TEXT NOT NULL,
                 stored_rel_path TEXT NOT NULL,
                 kind            TEXT NOT NULL,
                 size_bytes      INTEGER NOT NULL,
                 added_at_unix   INTEGER NOT NULL,
                 favorite        INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS playlists (
                 id         INTEGER PRIMARY KEY,
                 name       TEXT NOT NULL UNIQUE,
                 created_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS playlist_items (
                 playlist_id  INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
                 wallpaper_id INTEGER NOT NULL REFERENCES wallpapers(id) ON DELETE CASCADE,
                 position     INTEGER NOT NULL,
                 PRIMARY KEY (playlist_id, wallpaper_id)
             );
             CREATE TABLE IF NOT EXISTS settings (
                 key   TEXT PRIMARY KEY,
                 value TEXT NOT NULL
             );",
        )?;
        Ok(Vault {
            root: root.to_path_buf(),
            conn,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn media_dir(&self) -> PathBuf {
        self.root.join("media")
    }

    pub fn thumbs_dir(&self) -> PathBuf {
        self.root.join("thumbs")
    }

    pub fn db_path(&self) -> PathBuf {
        self.root.join("vault.sqlite3")
    }

    /// Absolute path of a wallpaper's stored copy.
    pub fn stored_path(&self, wallpaper: &Wallpaper) -> PathBuf {
        self.root.join(&wallpaper.stored_rel_path)
    }

    // -- thumbnails ----------------------------------------------------
    // hk-core reserves the path layout only; decoding/caching is the
    // GUI's job (M2) so the core stays codec-free.

    /// Where this wallpaper's thumbnail belongs: `thumbs/<sha256>.jpg`.
    /// The file may not exist yet (generated lazily by the GUI).
    pub fn thumbnail_path(&self, wallpaper: &Wallpaper) -> PathBuf {
        self.thumbs_dir().join(format!("{}.jpg", wallpaper.sha256))
    }

    /// Ensure `thumbs/` exists and return it.
    pub fn ensure_thumb_dir(&self) -> Result<PathBuf> {
        let dir = self.thumbs_dir();
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    // -- adding --------------------------------------------------------

    /// Copy `path` into the vault (silently; original untouched) and
    /// record its metadata. If the same contents are already vaulted,
    /// returns the existing record with `duplicate: true` and copies
    /// nothing (a missing stored copy is healed by re-copying).
    pub fn add_file(&self, path: &Path) -> Result<AddOutcome> {
        let metadata = match std::fs::metadata(path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(Error::NotFound(format!("file '{}'", path.display())));
            }
            Err(e) => return Err(Error::Io(e)),
        };
        if !metadata.is_file() {
            return Err(Error::InvalidInput(format!(
                "'{}' is not a regular file",
                path.display()
            )));
        }
        let kind = MediaKind::from_path(path)?;
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let sha256 = sha256_file(path)?;

        if let Some(existing) = self.get_by_sha256(&sha256)? {
            // Heal a stored copy that was deleted behind our back.
            let dest = self.stored_path(&existing);
            if !dest.exists() {
                self.copy_into_place(path, &dest)?;
            }
            return Ok(AddOutcome {
                wallpaper: existing,
                duplicate: true,
            });
        }

        let rel = stored_rel_path(&sha256, &ext);
        let dest = self.root.join(&rel);
        let created = self.copy_into_place(path, &dest)?;

        let original_name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| format!("{sha256}.{ext}"));
        let insert = self.conn.execute(
            "INSERT INTO wallpapers
                 (sha256, original_name, stored_rel_path, kind, size_bytes, added_at_unix, favorite)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0)",
            params![
                sha256,
                original_name,
                rel,
                kind.as_str(),
                metadata.len() as i64,
                now_unix()
            ],
        );
        if let Err(e) = insert {
            if created {
                let _ = std::fs::remove_file(&dest);
            }
            return Err(Error::Sqlite(e));
        }
        let wallpaper = self.get(self.conn.last_insert_rowid())?;
        Ok(AddOutcome {
            wallpaper,
            duplicate: false,
        })
    }

    /// Copy `src` to `dest` via a temp file in the same directory +
    /// rename, so a crash never leaves a truncated stored copy.
    /// Returns true if a new file was placed, false if a byte-identical
    /// file was already there.
    pub(crate) fn copy_into_place(&self, src: &Path, dest: &Path) -> Result<bool> {
        if dest.exists() {
            // Orphan from an earlier crash: keep it only if it is intact.
            let expected = dest
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_string();
            if sha256_file(dest)? == expected {
                return Ok(false);
            }
        }
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = dest.with_extension(format!("tmp-{}", std::process::id()));
        let copy_result = std::fs::copy(src, &tmp).and_then(|_| std::fs::rename(&tmp, dest));
        if let Err(e) = copy_result {
            let _ = std::fs::remove_file(&tmp);
            return Err(Error::Io(e));
        }
        Ok(true)
    }

    // -- querying ------------------------------------------------------

    /// All wallpapers, newest first.
    pub fn list_wallpapers(&self) -> Result<Vec<Wallpaper>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {WALLPAPER_COLS} FROM wallpapers ORDER BY added_at_unix DESC, id DESC"
        ))?;
        let rows = stmt.query_map([], wallpaper_from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Case-insensitive substring search over original file names.
    /// An empty query matches everything. `%`/`_` in the query are
    /// literal characters, not LIKE wildcards.
    pub fn search(&self, query: &str) -> Result<Vec<Wallpaper>> {
        let escaped = query
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let pattern = format!("%{}%", escaped.to_lowercase());
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {WALLPAPER_COLS} FROM wallpapers
             WHERE LOWER(original_name) LIKE ?1 ESCAPE '\\'
             ORDER BY added_at_unix DESC, id DESC"
        ))?;
        let rows = stmt.query_map(params![pattern], wallpaper_from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn get(&self, id: i64) -> Result<Wallpaper> {
        self.conn
            .query_row(
                &format!("SELECT {WALLPAPER_COLS} FROM wallpapers WHERE id = ?1"),
                params![id],
                wallpaper_from_row,
            )
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("wallpaper id {id}")))
    }

    pub fn get_by_sha256(&self, sha256: &str) -> Result<Option<Wallpaper>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {WALLPAPER_COLS} FROM wallpapers WHERE sha256 = ?1"),
                params![sha256],
                wallpaper_from_row,
            )
            .optional()?)
    }

    pub fn set_favorite(&self, id: i64, favorite: bool) -> Result<()> {
        let changed = self.conn.execute(
            "UPDATE wallpapers SET favorite = ?1 WHERE id = ?2",
            params![favorite as i64, id],
        )?;
        if changed == 0 {
            return Err(Error::NotFound(format!("wallpaper id {id}")));
        }
        Ok(())
    }

    /// Remove a wallpaper: playlist references, metadata row, stored
    /// file, and its thumbnail if one exists.
    pub fn remove(&self, id: i64) -> Result<()> {
        let wallpaper = self.get(id)?;
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM playlist_items WHERE wallpaper_id = ?1",
            params![id],
        )?;
        tx.execute("DELETE FROM wallpapers WHERE id = ?1", params![id])?;
        tx.commit()?;
        let stored = self.stored_path(&wallpaper);
        if stored.exists() {
            std::fs::remove_file(&stored)?;
        }
        let thumb = self.thumbnail_path(&wallpaper);
        if thumb.exists() {
            std::fs::remove_file(&thumb)?;
        }
        Ok(())
    }

    // -- playlists -----------------------------------------------------

    pub fn create_playlist(&self, name: &str) -> Result<Playlist> {
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::InvalidInput(
                "playlist name must not be empty".to_string(),
            ));
        }
        if self.playlist_by_name(name)?.is_some() {
            return Err(Error::InvalidInput(format!(
                "playlist '{name}' already exists"
            )));
        }
        self.conn.execute(
            "INSERT INTO playlists (name, created_at) VALUES (?1, ?2)",
            params![name, now_unix()],
        )?;
        self.get_playlist(self.conn.last_insert_rowid())
    }

    pub fn get_playlist(&self, id: i64) -> Result<Playlist> {
        self.conn
            .query_row(
                "SELECT id, name, created_at FROM playlists WHERE id = ?1",
                params![id],
                |row| {
                    Ok(Playlist {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        created_at: row.get(2)?,
                    })
                },
            )
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("playlist id {id}")))
    }

    pub fn playlist_by_name(&self, name: &str) -> Result<Option<Playlist>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, name, created_at FROM playlists WHERE name = ?1",
                params![name],
                |row| {
                    Ok(Playlist {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        created_at: row.get(2)?,
                    })
                },
            )
            .optional()?)
    }

    /// All playlists, oldest first.
    pub fn list_playlists(&self) -> Result<Vec<Playlist>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, name, created_at FROM playlists ORDER BY created_at, id")?;
        let rows = stmt.query_map([], |row| {
            Ok(Playlist {
                id: row.get(0)?,
                name: row.get(1)?,
                created_at: row.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn delete_playlist(&self, id: i64) -> Result<()> {
        self.get_playlist(id)?;
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM playlist_items WHERE playlist_id = ?1",
            params![id],
        )?;
        tx.execute("DELETE FROM playlists WHERE id = ?1", params![id])?;
        tx.commit()?;
        Ok(())
    }

    /// Rename a playlist. Empty names and name collisions are errors.
    pub fn rename_playlist(&self, id: i64, name: &str) -> Result<Playlist> {
        self.get_playlist(id)?;
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::InvalidInput(
                "playlist name must not be empty".to_string(),
            ));
        }
        if let Some(other) = self.playlist_by_name(name)? {
            if other.id != id {
                return Err(Error::InvalidInput(format!(
                    "playlist '{name}' already exists"
                )));
            }
        }
        self.conn.execute(
            "UPDATE playlists SET name = ?1 WHERE id = ?2",
            params![name, id],
        )?;
        self.get_playlist(id)
    }

    /// Set a playlist's exact item order. `ordered_ids` must be a
    /// permutation of the current items — anything else is rejected
    /// rather than silently dropping or inventing entries.
    pub fn reorder_playlist_items(&self, playlist_id: i64, ordered_ids: &[i64]) -> Result<()> {
        let current = self.playlist_item_ids(playlist_id)?;
        let mut sorted_new = ordered_ids.to_vec();
        let mut sorted_cur = current.clone();
        sorted_new.sort_unstable();
        sorted_cur.sort_unstable();
        if sorted_new != sorted_cur {
            return Err(Error::InvalidInput(
                "reorder list must contain exactly the playlist's current items".to_string(),
            ));
        }
        let tx = self.conn.unchecked_transaction()?;
        for (position, wid) in ordered_ids.iter().enumerate() {
            tx.execute(
                "UPDATE playlist_items SET position = ?1
                 WHERE playlist_id = ?2 AND wallpaper_id = ?3",
                params![position as i64, playlist_id, wid],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Append a wallpaper to a playlist. Adding one that is already in
    /// the playlist is a no-op (its position is kept).
    pub fn add_to_playlist(&self, playlist_id: i64, wallpaper_id: i64) -> Result<()> {
        self.get_playlist(playlist_id)?;
        self.get(wallpaper_id)?;
        let next_position: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(position) + 1, 0) FROM playlist_items WHERE playlist_id = ?1",
            params![playlist_id],
            |row| row.get(0),
        )?;
        self.conn.execute(
            "INSERT OR IGNORE INTO playlist_items (playlist_id, wallpaper_id, position)
             VALUES (?1, ?2, ?3)",
            params![playlist_id, wallpaper_id, next_position],
        )?;
        Ok(())
    }

    /// Remove a wallpaper from a playlist and close the position gap,
    /// preserving the order of the rest.
    pub fn remove_from_playlist(&self, playlist_id: i64, wallpaper_id: i64) -> Result<()> {
        self.get_playlist(playlist_id)?;
        let tx = self.conn.unchecked_transaction()?;
        let changed = tx.execute(
            "DELETE FROM playlist_items WHERE playlist_id = ?1 AND wallpaper_id = ?2",
            params![playlist_id, wallpaper_id],
        )?;
        if changed == 0 {
            return Err(Error::NotFound(format!(
                "wallpaper id {wallpaper_id} in playlist id {playlist_id}"
            )));
        }
        // Reindex positions 0..n in current order.
        let ids: Vec<i64> = {
            let mut stmt = tx.prepare(
                "SELECT wallpaper_id FROM playlist_items
                 WHERE playlist_id = ?1 ORDER BY position, wallpaper_id",
            )?;
            let rows = stmt.query_map(params![playlist_id], |row| row.get::<_, i64>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        for (position, wid) in ids.iter().enumerate() {
            tx.execute(
                "UPDATE playlist_items SET position = ?1
                 WHERE playlist_id = ?2 AND wallpaper_id = ?3",
                params![position as i64, playlist_id, wid],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Wallpapers in a playlist, in playlist order.
    pub fn playlist_items(&self, playlist_id: i64) -> Result<Vec<Wallpaper>> {
        self.get_playlist(playlist_id)?;
        let cols = WALLPAPER_COLS
            .split(", ")
            .map(|c| format!("w.{c}"))
            .collect::<Vec<_>>()
            .join(", ");
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {cols} FROM playlist_items pi
             JOIN wallpapers w ON w.id = pi.wallpaper_id
             WHERE pi.playlist_id = ?1
             ORDER BY pi.position, pi.wallpaper_id"
        ))?;
        let rows = stmt.query_map(params![playlist_id], wallpaper_from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Wallpaper ids in a playlist, in playlist order (cheap; for shuffle).
    pub fn playlist_item_ids(&self, playlist_id: i64) -> Result<Vec<i64>> {
        self.get_playlist(playlist_id)?;
        let mut stmt = self.conn.prepare(
            "SELECT wallpaper_id FROM playlist_items
             WHERE playlist_id = ?1 ORDER BY position, wallpaper_id",
        )?;
        let rows = stmt.query_map(params![playlist_id], |row| row.get::<_, i64>(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    // -- settings ------------------------------------------------------

    pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |row| row.get::<_, String>(0),
            )
            .optional()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        if key.trim().is_empty() {
            return Err(Error::InvalidInput(
                "setting key must not be empty".to_string(),
            ));
        }
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// Load typed settings from their JSON document in the settings
    /// table. Missing document = defaults; malformed JSON is an error,
    /// never silently reset.
    pub fn load_settings(&self) -> Result<Settings> {
        match self.get_setting(SETTINGS_KEY)? {
            None => Ok(Settings::default()),
            Some(json) => {
                let settings: Settings = serde_json::from_str(&json)?;
                settings.validate()?;
                Ok(settings)
            }
        }
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<()> {
        settings.validate()?;
        let json = serde_json::to_string(settings)?;
        self.set_setting(SETTINGS_KEY, &json)
    }

    // -- integrity -----------------------------------------------------

    /// Re-hash every stored file and report missing/corrupt entries.
    /// An empty vector means the library is healthy.
    pub fn verify_library(&self) -> Result<Vec<LibraryIssue>> {
        let mut issues = Vec::new();
        for wallpaper in self.list_wallpapers()? {
            let path = self.stored_path(&wallpaper);
            if !path.is_file() {
                issues.push(LibraryIssue::Missing {
                    wallpaper_id: wallpaper.id,
                    path: wallpaper.stored_rel_path.clone(),
                });
                continue;
            }
            let actual = sha256_file(&path)?;
            if actual != wallpaper.sha256 {
                issues.push(LibraryIssue::Corrupt {
                    wallpaper_id: wallpaper.id,
                    expected: wallpaper.sha256.clone(),
                    actual,
                });
            }
        }
        Ok(issues)
    }
}
