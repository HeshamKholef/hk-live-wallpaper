//! The single module that talks to `hk-core` (and the platform hosts).
//!
//! All vault/settings calls from the GUI go through [`CoreAdapter`]. If
//! the vault cannot be opened, the adapter keeps the real error and
//! every operation reports it instead of pretending to work.
//!
//! Threading: the UI owns one adapter. Background jobs (imports,
//! backup/restore, verify) open their own short-lived adapter on the
//! same vault directory via [`CoreAdapter::open_at`]; hk-core uses WAL
//! plus busy-timeout so the handles coexist. Nothing here blocks the UI
//! thread on file IO except quick SQLite metadata operations.

use std::path::{Path, PathBuf};

use hk_core::{
    AddOutcome, DisplayInfo, Error, HostCapabilities, ImportReport, LibraryIssue, MediaKind,
    Playlist, Result, Settings, Vault, Wallpaper,
};

/// Where the vault lives. `HK_VAULT_DIR` overrides (useful for testing);
/// otherwise the per-user data directory. There is no bundled/demo
/// library: a fresh vault is honestly empty.
pub fn default_vault_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("HK_VAULT_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            return PathBuf::from(appdata).join("HKLiveWallpaper").join("vault");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("hk-live-wallpaper")
            .join("vault");
    }
    PathBuf::from("hk-vault")
}

pub struct CoreAdapter {
    vault: Option<Vault>,
    vault_dir: PathBuf,
    open_error: Option<String>,
}

impl CoreAdapter {
    pub fn open_default() -> Self {
        Self::open_at(default_vault_dir())
    }

    /// Open (creating if needed) the vault at `vault_dir`. Failure is
    /// stored, not hidden: [`Self::open_error`] is shown in the UI and
    /// operations return it.
    pub fn open_at(vault_dir: PathBuf) -> Self {
        match Vault::open(&vault_dir) {
            Ok(vault) => Self {
                vault: Some(vault),
                vault_dir,
                open_error: None,
            },
            Err(e) => Self {
                vault: None,
                vault_dir,
                open_error: Some(e.to_string()),
            },
        }
    }

    pub fn is_open(&self) -> bool {
        self.vault.is_some()
    }

    pub fn vault_dir(&self) -> &PathBuf {
        &self.vault_dir
    }

    pub fn open_error(&self) -> Option<&str> {
        self.open_error.as_deref()
    }

    fn vault(&self) -> Result<&Vault> {
        self.vault.as_ref().ok_or_else(|| {
            Error::Unsupported(format!(
                "vault is not open ({}): {}",
                self.vault_dir.display(),
                self.open_error.as_deref().unwrap_or("unknown error")
            ))
        })
    }

    // -- library -------------------------------------------------------

    pub fn wallpapers(&self, query: &str) -> Result<Vec<Wallpaper>> {
        let vault = self.vault()?;
        let query = query.trim();
        if query.is_empty() {
            vault.list_wallpapers()
        } else {
            vault.search(query)
        }
    }

    /// Import one file, checking it matches what the button promised
    /// ("Add Photo" must not silently import a video). Background-job
    /// friendly: returns the raw outcome for dedupe feedback.
    pub fn add_file_checked(&self, path: &Path, expected: MediaKind) -> Result<AddOutcome> {
        let kind = MediaKind::from_path(path)?;
        let matches = match expected {
            MediaKind::Image => matches!(kind, MediaKind::Image | MediaKind::Gif),
            MediaKind::Video => kind == MediaKind::Video,
            MediaKind::Gif => kind == MediaKind::Gif,
        };
        if !matches {
            return Err(Error::InvalidInput(format!(
                "'{}' is a {kind}, not a {}; use the matching Add button",
                path.display(),
                expected
            )));
        }
        self.vault()?.add_file(path)
    }

    /// Import one file of any supported kind (shared-library scan
    /// import; the scan already classified it).
    pub fn add_file_any(&self, path: &Path) -> Result<AddOutcome> {
        self.vault()?.add_file(path)
    }

    pub fn set_favorite(&self, id: i64, favorite: bool) -> Result<()> {
        self.vault()?.set_favorite(id, favorite)
    }

    pub fn remove(&self, id: i64) -> Result<()> {
        self.vault()?.remove(id)
    }

    pub fn stored_path(&self, wallpaper: &Wallpaper) -> PathBuf {
        self.vault_dir.join(&wallpaper.stored_rel_path)
    }

    pub fn verify_library(&self) -> Result<Vec<LibraryIssue>> {
        self.vault()?.verify_library()
    }

    // -- backup / restore ----------------------------------------------

    pub fn export_backup(&self, dest: &Path) -> Result<()> {
        self.vault()?.export_hkvault(dest)
    }

    pub fn import_backup(&self, src: &Path) -> Result<ImportReport> {
        self.vault()?.import_hkvault(src)
    }

    // -- playlists -----------------------------------------------------

    pub fn playlists(&self) -> Result<Vec<Playlist>> {
        self.vault()?.list_playlists()
    }

    pub fn playlist_items(&self, playlist_id: i64) -> Result<Vec<Wallpaper>> {
        self.vault()?.playlist_items(playlist_id)
    }

    pub fn create_playlist(&self, name: &str) -> Result<Playlist> {
        self.vault()?.create_playlist(name)
    }

    pub fn rename_playlist(&self, id: i64, name: &str) -> Result<Playlist> {
        self.vault()?.rename_playlist(id, name)
    }

    pub fn delete_playlist(&self, id: i64) -> Result<()> {
        self.vault()?.delete_playlist(id)
    }

    pub fn add_to_playlist(&self, playlist_id: i64, wallpaper_id: i64) -> Result<()> {
        self.vault()?.add_to_playlist(playlist_id, wallpaper_id)
    }

    pub fn remove_from_playlist(&self, playlist_id: i64, wallpaper_id: i64) -> Result<()> {
        self.vault()?
            .remove_from_playlist(playlist_id, wallpaper_id)
    }

    pub fn reorder_playlist(&self, playlist_id: i64, ordered_ids: &[i64]) -> Result<()> {
        self.vault()?
            .reorder_playlist_items(playlist_id, ordered_ids)
    }

    // -- settings --------------------------------------------------------

    pub fn load_settings(&self) -> Result<Settings> {
        self.vault()?.load_settings()
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<()> {
        settings.validate()?;
        self.vault()?.save_settings(settings)
    }

    // -- platform host (displays/capabilities only in M2) ----------------

    /// Real displays from the platform host, or a typed error saying
    /// why they could not be enumerated. Never invented.
    pub fn displays(&self) -> Result<Vec<DisplayInfo>> {
        host_displays()
    }

    pub fn host_capabilities(&self) -> HostCapabilities {
        host_capabilities()
    }
}

#[cfg(target_os = "linux")]
fn host_displays() -> Result<Vec<DisplayInfo>> {
    use hk_core::WallpaperHost;
    hk_host_linux::LinuxHost::new().displays()
}

#[cfg(target_os = "linux")]
fn host_capabilities() -> HostCapabilities {
    use hk_core::WallpaperHost;
    hk_host_linux::LinuxHost::new().capabilities()
}

#[cfg(target_os = "windows")]
fn host_displays() -> Result<Vec<DisplayInfo>> {
    use hk_core::WallpaperHost;
    hk_host_windows::WindowsHost::new().displays()
}

#[cfg(target_os = "windows")]
fn host_capabilities() -> HostCapabilities {
    use hk_core::WallpaperHost;
    hk_host_windows::WindowsHost::new().capabilities()
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn host_displays() -> Result<Vec<DisplayInfo>> {
    Err(Error::Unsupported(
        "display enumeration is only implemented for Linux and Windows".to_string(),
    ))
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn host_capabilities() -> HostCapabilities {
    HostCapabilities::unverified(
        std::env::consts::OS,
        "no wallpaper host for this platform yet",
    )
}
