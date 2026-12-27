//! Instant restore: remember the user's static wallpaper before
//! first attach, put it back on detach/crash/kill-switch.
//!
//! HK rule from the wallpaper frictions: offline proof first, one
//! short watched test, instant restore on trouble, never a
//! foreground fallback. Dropping the surface window (shell::Window)
//! already reveals Explorer's static wallpaper; this module also
//! re-applies the recorded path so even if something changed the
//! static wallpaper underneath us, detach returns the desktop to
//! exactly what Hesham had.

use hk_core::{Error, Result};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SPI_GETDESKWALLPAPER,
    SPI_SETDESKWALLPAPER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

/// Current static wallpaper path, if Windows reports one.
pub fn current_wallpaper() -> Option<String> {
    let mut buf = [0u16; 1024];
    // SAFETY: buffer is valid for the call; SPI_GETDESKWALLPAPER
    // writes a NUL-terminated path into it.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buf.len() as u32,
            Some(buf.as_mut_ptr().cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok();
    if !ok {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    if len == 0 {
        None
    } else {
        Some(String::from_utf16_lossy(&buf[..len]))
    }
}

/// Re-apply a recorded static wallpaper path and broadcast the
/// change so Explorer repaints immediately.
pub fn restore_wallpaper(path: &str) -> Result<()> {
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: wide is NUL-terminated and outlives the call.
    unsafe {
        SystemParametersInfoW(
            SPI_SETDESKWALLPAPER,
            0,
            Some(wide.as_ptr() as *mut _),
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        )
    }
    .map_err(|e| Error::Unsupported(format!("restore static wallpaper: {e}")))
}

// --- persisted original (crash-proof) ---
// TranscodedWallpaper is overwritten by Windows whenever the static
// wallpaper changes, so recording only its path is NOT enough: after
// a crash the file itself may hold the wrong image. We therefore
// copy the original file into %APPDATA%\HKLiveWallpaper and persist
// its location. A later launch that finds this state knows the
// previous run died mid-play and restores the true original.
fn state_dir() -> std::path::PathBuf {
    let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    std::path::PathBuf::from(base).join("HKLiveWallpaper")
}
fn state_file() -> std::path::PathBuf { state_dir().join("original-wallpaper.txt") }
/// True if a previous run left a persisted original (crash recovery).
pub fn has_persisted_original() -> bool {
    persisted_backup().is_some()
}
fn persisted_backup() -> Option<String> {
    let text = std::fs::read_to_string(state_file()).ok()?;
    let backup = text.lines().nth(1)?.trim().to_string();
    (!backup.is_empty() && std::path::Path::new(&backup).is_file()).then_some(backup)
}
fn persist_original(original: &str) -> Option<String> {
    let dir = state_dir();
    std::fs::create_dir_all(&dir).ok()?;
    let ext = std::path::Path::new(original)
        .extension().and_then(|e| e.to_str())
        .filter(|e| ["jpg", "jpeg", "png", "bmp"].contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or("jpg");
    let backup = dir.join(format!("original-wallpaper-backup.{ext}"));
    std::fs::copy(original, &backup).ok()?;
    std::fs::write(state_file(), format!("{original}\n{}\n", backup.display())).ok()?;
    Some(backup.display().to_string())
}
fn clear_persisted() {
    let _ = std::fs::remove_file(state_file());
}

/// Snapshot taken before first attach; `restore()` is idempotent.
#[derive(Debug, Default)]
pub struct RestorePoint {
    original: Option<String>,
    restored: bool,
}

impl RestorePoint {
    pub fn capture() -> Self {
        // Crash recovery first: a persisted backup is the true
        // original; current_wallpaper() may already be wrong.
        if let Some(backup) = persisted_backup() {
            return Self { original: Some(backup), restored: false };
        }
        let original = current_wallpaper();
        let original = match &original {
            Some(path) => persist_original(path).or_else(|| Some(path.clone())),
            None => None,
        };
        Self { original, restored: false }
    }

    pub fn original(&self) -> Option<&str> {
        self.original.as_deref()
    }

    /// Put the recorded wallpaper back. No recorded path = Explorer's
    /// own static layer is already the truth; nothing to do.
    pub fn restore(&mut self) -> Result<()> {
        if self.restored {
            return Ok(());
        }
        self.restored = true;
        let result = match &self.original {
            Some(path) => restore_wallpaper(path),
            None => Ok(()),
        };
        if result.is_ok() {
            // Clean restore: next play may capture afresh (user may
            // change static wallpaper while we are stopped). A crash
            // never reaches here, so state survives for recovery.
            clear_persisted();
        }
        result
    }
}

impl Drop for RestorePoint {
    fn drop(&mut self) {
        // Best-effort: daemon exit/crash path must not leave the
        // desktop altered. Errors are swallowed here; explicit
        // restore() callers get the typed result.
        let _ = self.restore();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_with_no_recorded_path_is_idempotent_noop() {
        let mut point = RestorePoint::default();
        assert_eq!(point.original(), None);
        assert!(point.restore().is_ok());
        assert!(point.restore().is_ok());
    }

    #[test]
    fn capture_does_not_change_wallpaper() {
        let before = current_wallpaper();
        let point = RestorePoint::capture();
        assert_eq!(point.original(), before.as_deref());
        // Forget so Drop does not re-apply during the test.
        std::mem::forget(point);
        assert_eq!(current_wallpaper(), before);
    }
}
