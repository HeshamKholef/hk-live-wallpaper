//! Shared library folder: the Linux equivalent of the Windows
//! `E:\HKMedia\LiveWallpaper` folder (see docs/LINUX-PARITY.md).
//!
//! Resolution order for the folder:
//! 1. `$HK_LIVE_WALLPAPER_LIBRARY_DIR` (one-off override),
//! 2. `library_dir` in `$XDG_CONFIG_HOME/hk-live-wallpaper/config.json`
//!    (default `~/.config/hk-live-wallpaper/config.json`),
//! 3. `~/HKMedia/LiveWallpaper` (same relative name as Windows, so a
//!    dual-boot user can point the config at the mounted NTFS folder,
//!    e.g. `/media/<user>/<volume>/HKMedia/LiveWallpaper`).
//!
//! Scanning is read-only and bounded: recursive to a fixed depth,
//! hidden entries and symlinked directories are not followed (no
//! loops, no wandering into `.git`/caches), results are sorted
//! deterministically, and a hard entry cap reports truncation
//! instead of silently returning a partial list as complete.
//! Only media kinds the Linux host can actually apply are returned
//! as items; video-like files it cannot apply yet (`.m4v`, `.wmv` —
//! accepted by the Windows test scan, not by `hk_core::MediaKind`)
//! are counted in `skipped_unsupported` so the gap is visible.

use std::fs;
use std::path::{Path, PathBuf};

use hk_core::{Error, MediaKind, Result};
use serde::{Deserialize, Serialize};

/// Environment override for the shared library folder.
pub const LIBRARY_DIR_ENV: &str = "HK_LIVE_WALLPAPER_LIBRARY_DIR";

/// Deepest directory level scanned below the root (root = 0).
/// Matches the Windows folder walk (`depth > 4` stops there).
pub const MAX_SCAN_DEPTH: usize = 4;

/// Hard cap on returned items; beyond it `truncated` is set.
pub const MAX_SCAN_ITEMS: usize = 10_000;

/// Extensions the Windows scan accepts that Linux cannot apply yet.
/// Counted, never returned as playable items.
const UNSUPPORTED_VIDEO_EXTS: &[&str] = &["m4v", "wmv"];

/// Persisted Linux-side preferences that are not part of the
/// cross-platform vault `Settings` (paths are machine-local).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LinuxConfig {
    /// Shared library folder; `None` = default `~/HKMedia/LiveWallpaper`.
    pub library_dir: Option<PathBuf>,
    /// Login-restore autostart preference. `None` = default
    /// behaviour (written on Apply, removed on Stop). `Some(false)`
    /// means Apply must not recreate the autostart entry.
    pub autostart: Option<bool>,
}

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

pub fn config_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("XDG_CONFIG_HOME") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir).join("hk-live-wallpaper");
        }
    }
    home_dir().join(".config").join("hk-live-wallpaper")
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.json")
}

/// Load the config; a missing file is defaults, a malformed file is
/// a typed error (never silently reset the user's folder choice).
pub fn load_config() -> Result<LinuxConfig> {
    load_config_from(&config_path())
}

pub fn load_config_from(path: &Path) -> Result<LinuxConfig> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(LinuxConfig::default()),
        Err(e) => {
            return Err(Error::Unsupported(format!(
                "cannot read {}: {e}",
                path.display()
            )))
        }
    };
    serde_json::from_str(&text).map_err(|e| {
        Error::Unsupported(format!(
            "{} is not valid HK config JSON: {e} (fix or delete it; \
             nothing was overwritten)",
            path.display()
        ))
    })
}

pub fn save_config(config: &LinuxConfig) -> Result<()> {
    save_config_to(&config_path(), config)
}

pub fn save_config_to(path: &Path, config: &LinuxConfig) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| Error::Unsupported(format!("cannot create {}: {e}", parent.display())))?;
    }
    let json = serde_json::to_string_pretty(config)
        .map_err(|e| Error::Unsupported(format!("config serialize failed: {e}")))?;
    // Write-then-rename so a crash mid-write cannot truncate the
    // only copy of the user's folder choice.
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json)
        .map_err(|e| Error::Unsupported(format!("cannot write {}: {e}", tmp.display())))?;
    fs::rename(&tmp, path)
        .map_err(|e| Error::Unsupported(format!("cannot replace {}: {e}", path.display())))
}

/// Expand a leading `~/` (config files are hand-edited by humans).
pub fn expand_home(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if text == "~" {
        return home_dir();
    }
    if let Some(rest) = text.strip_prefix("~/") {
        return home_dir().join(rest);
    }
    path.to_path_buf()
}

/// Default shared folder: `~/HKMedia/LiveWallpaper`.
pub fn default_library_dir() -> PathBuf {
    home_dir().join("HKMedia").join("LiveWallpaper")
}

/// Resolve the shared library folder (env > config > default).
/// Does not create it and does not require it to exist — callers
/// report a missing folder honestly instead of inventing media.
pub fn resolve_library_dir() -> Result<PathBuf> {
    if let Ok(dir) = std::env::var(LIBRARY_DIR_ENV) {
        if !dir.trim().is_empty() {
            return Ok(expand_home(Path::new(dir.trim())));
        }
    }
    let config = load_config()?;
    Ok(match config.library_dir {
        Some(dir) => expand_home(&dir),
        None => default_library_dir(),
    })
}

/// One scanned, applyable media file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryItem {
    pub path: PathBuf,
    pub kind: MediaKind,
}

/// Result of a folder scan. `warnings` is bounded and names
/// unreadable directories; an empty `items` with no warnings means
/// the folder really contains no applyable media.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LibraryScan {
    pub root: PathBuf,
    pub items: Vec<LibraryItem>,
    /// `.m4v`/`.wmv` files seen (Windows-scan parity gap, counted).
    pub skipped_unsupported: usize,
    /// True when `MAX_SCAN_ITEMS` stopped the scan early.
    pub truncated: bool,
    pub warnings: Vec<String>,
}

impl LibraryScan {
    pub fn paths(&self) -> Vec<PathBuf> {
        self.items.iter().map(|i| i.path.clone()).collect()
    }

    /// One-line honest summary for GUI/CLI status text.
    pub fn summary(&self) -> String {
        let mut text = format!(
            "{} wallpaper(s) in {}",
            self.items.len(),
            self.root.display()
        );
        if self.skipped_unsupported > 0 {
            text.push_str(&format!(
                "; {} .m4v/.wmv skipped (not applyable on Linux yet)",
                self.skipped_unsupported
            ));
        }
        if self.truncated {
            text.push_str(&format!("; scan truncated at {MAX_SCAN_ITEMS} items"));
        }
        if !self.warnings.is_empty() {
            text.push_str(&format!("; {} unreadable folder(s)", self.warnings.len()));
        }
        text
    }
}

fn is_hidden(name: &str) -> bool {
    name.starts_with('.') && name.len() > 1
}

/// Scan `root` (a directory, or a single media file like the
/// Windows `--video-test <file>` form). Read-only.
pub fn scan_library(root: &Path) -> Result<LibraryScan> {
    let root = expand_home(root);
    let meta = fs::metadata(&root).map_err(|e| {
        Error::NotFound(format!(
            "shared library folder {} is not accessible: {e}. Create it, \
             or point HK at your folder (Settings → Shared library, or \
             ${LIBRARY_DIR_ENV})",
            root.display()
        ))
    })?;
    let mut scan = LibraryScan {
        root: root.clone(),
        ..LibraryScan::default()
    };
    if meta.is_file() {
        match MediaKind::from_path(&root) {
            Ok(kind) => scan.items.push(LibraryItem { path: root, kind }),
            Err(e) => return Err(e),
        }
        return Ok(scan);
    }
    if !meta.is_dir() {
        return Err(Error::InvalidInput(format!(
            "shared library path {} is neither a folder nor a media file",
            root.display()
        )));
    }
    walk(&root, 0, &mut scan);
    // Deterministic order regardless of filesystem enumeration:
    // case-insensitive full path, exact path as tie-break.
    scan.items.sort_by(|a, b| {
        a.path
            .to_string_lossy()
            .to_ascii_lowercase()
            .cmp(&b.path.to_string_lossy().to_ascii_lowercase())
            .then_with(|| a.path.cmp(&b.path))
    });
    Ok(scan)
}

fn walk(dir: &Path, depth: usize, scan: &mut LibraryScan) {
    if scan.truncated {
        return;
    }
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            if scan.warnings.len() < 20 {
                scan.warnings
                    .push(format!("cannot read {}: {e}", dir.display()));
            }
            return;
        }
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if scan.truncated {
            return;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if is_hidden(name) {
            continue;
        }
        // file_type() does not follow symlinks: symlinked dirs are
        // not descended (loop safety); symlinked files count if
        // their target is a real file.
        let Ok(file_type) = path.symlink_metadata().map(|m| m.file_type()) else {
            continue;
        };
        if file_type.is_dir() {
            if depth < MAX_SCAN_DEPTH {
                walk(&path, depth + 1, scan);
            }
            continue;
        }
        let is_file = file_type.is_file() || (file_type.is_symlink() && path.is_file());
        if !is_file {
            continue;
        }
        match MediaKind::from_path(&path) {
            Ok(kind) => {
                if scan.items.len() >= MAX_SCAN_ITEMS {
                    scan.truncated = true;
                    return;
                }
                scan.items.push(LibraryItem { path, kind });
            }
            Err(_) => {
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if UNSUPPORTED_VIDEO_EXTS.contains(&ext.as_str()) {
                    scan.skipped_unsupported += 1;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_tree(tag: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("hk-library-test-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn touch(path: &Path) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, b"x").unwrap();
    }

    #[test]
    fn scan_recursive_sorted_and_classified() {
        let root = temp_tree("scan");
        touch(&root.join("b.mp4"));
        touch(&root.join("A.JPG"));
        touch(&root.join("sub/c.webm"));
        touch(&root.join("sub/deep/d.gif"));
        touch(&root.join("notes.txt"));
        touch(&root.join("old.wmv"));
        touch(&root.join("clip.m4v"));
        touch(&root.join(".hidden.mp4"));
        touch(&root.join(".cache/e.mp4"));

        let scan = scan_library(&root).unwrap();
        let names: Vec<String> = scan
            .items
            .iter()
            .map(|i| {
                i.path
                    .strip_prefix(&root)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(names, ["A.JPG", "b.mp4", "sub/c.webm", "sub/deep/d.gif"]);
        assert_eq!(scan.items[0].kind, MediaKind::Image);
        assert_eq!(scan.items[1].kind, MediaKind::Video);
        assert_eq!(scan.items[3].kind, MediaKind::Gif);
        assert_eq!(scan.skipped_unsupported, 2);
        assert!(!scan.truncated);
        assert!(scan.summary().contains("4 wallpaper(s)"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn scan_depth_cap_and_single_file_and_missing() {
        let root = temp_tree("depth");
        // root/a/b/c/d = depth 4 dir is scanned; one deeper is not.
        touch(&root.join("a/b/c/d/at-cap.mp4"));
        touch(&root.join("a/b/c/d/e/too-deep.mp4"));
        let scan = scan_library(&root).unwrap();
        assert_eq!(scan.items.len(), 1);
        assert!(scan.items[0].path.ends_with("at-cap.mp4"));

        let single = scan_library(&root.join("a/b/c/d/at-cap.mp4")).unwrap();
        assert_eq!(single.items.len(), 1);

        let missing = scan_library(&root.join("nope"));
        assert!(matches!(missing, Err(Error::NotFound(_))));
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn scan_does_not_follow_symlinked_dirs() {
        let root = temp_tree("links");
        let outside = temp_tree("links-outside");
        touch(&outside.join("outside.mp4"));
        touch(&root.join("inside.mp4"));
        std::os::unix::fs::symlink(&outside, root.join("linked")).unwrap();
        std::os::unix::fs::symlink(outside.join("outside.mp4"), root.join("linked-file.mp4"))
            .unwrap();
        let scan = scan_library(&root).unwrap();
        let names: Vec<String> = scan
            .items
            .iter()
            .map(|i| i.path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["inside.mp4", "linked-file.mp4"]);
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn config_roundtrip_and_malformed_is_error() {
        let root = temp_tree("config");
        let path = root.join("config.json");
        assert_eq!(load_config_from(&path).unwrap(), LinuxConfig::default());
        let config = LinuxConfig {
            library_dir: Some(PathBuf::from("~/HKMedia/LiveWallpaper")),
            autostart: Some(false),
        };
        save_config_to(&path, &config).unwrap();
        assert_eq!(load_config_from(&path).unwrap(), config);

        fs::write(&path, "{not json").unwrap();
        assert!(load_config_from(&path).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn expand_home_only_leading_tilde() {
        assert_eq!(expand_home(Path::new("~")), home_dir());
        assert_eq!(
            expand_home(Path::new("~/HKMedia/LiveWallpaper")),
            home_dir().join("HKMedia/LiveWallpaper")
        );
        assert_eq!(
            expand_home(Path::new("/media/x/HKMedia/LiveWallpaper")),
            PathBuf::from("/media/x/HKMedia/LiveWallpaper")
        );
        assert_eq!(
            default_library_dir(),
            home_dir().join("HKMedia").join("LiveWallpaper")
        );
    }
}
