//! Background jobs: everything that touches files, network or decoders
//! runs off the UI thread and reports back over a channel.
//!
//! The UI spawns a job, keeps rendering, and polls [`JobMsg`]s each
//! frame. Progress messages update the status line; completion
//! messages carry honest success/error text for the toast. No job
//! reports success it did not achieve.

use std::path::PathBuf;
use std::sync::mpsc::Sender;

use hk_core::{LibraryIssue, MediaKind, Wallpaper};

use crate::core_adapter::CoreAdapter;
use crate::thumbs::{self, GifFrame, MediaMeta};
use crate::url_import;

/// Messages from background threads to the UI.
pub enum JobMsg {
    /// Import progress: `done` of `total` files processed.
    ImportProgress {
        done: usize,
        total: usize,
        current: String,
    },
    /// A file import batch finished. `refresh` = library changed.
    ImportDone {
        is_error: bool,
        message: String,
        refresh: bool,
    },
    /// URL download progress in bytes.
    DownloadProgress { bytes: u64 },
    /// Thumbnail ready (or failed) for a wallpaper id.
    ThumbReady {
        wallpaper_id: i64,
        result: Result<(PathBuf, MediaMeta), String>,
    },
    /// Animated GIF preview frames for a wallpaper id.
    GifPreviewReady {
        wallpaper_id: i64,
        result: Result<Vec<GifFrame>, String>,
    },
    /// Backup export finished.
    BackupDone { is_error: bool, message: String },
    /// Backup restore finished; `refresh` = library changed.
    RestoreDone {
        is_error: bool,
        message: String,
        refresh: bool,
    },
    /// Library verification report.
    VerifyDone {
        result: Result<Vec<LibraryIssue>, String>,
    },
    /// `hk-renderer --check` output (or why it could not run).
    RendererCheckDone { message: String },
    /// File dialog result: chosen paths (empty = cancelled).
    FilesPicked {
        expected: MediaKind,
        paths: Vec<PathBuf>,
    },
    /// Save-dialog result for backup export.
    BackupPathPicked { path: Option<PathBuf> },
    /// Open-dialog result for backup restore.
    RestorePathPicked { path: Option<PathBuf> },
    /// Apply/Stop/Apply-playlist finished on the host thread.
    ApplyDone { is_error: bool, message: String },
    /// Shared-library folder picker result (Linux Settings).
    LibraryFolderPicked { path: Option<PathBuf> },
}

fn outcome_message(name: &str, duplicate: bool) -> String {
    if duplicate {
        format!("'{name}' is already in the vault — nothing copied again")
    } else {
        format!("Added '{name}' to the vault")
    }
}

/// Import files on a background thread, one progress message per file,
/// dedupe feedback per file, summary at the end.
pub fn spawn_import(
    tx: Sender<JobMsg>,
    vault_dir: PathBuf,
    paths: Vec<PathBuf>,
    expected: MediaKind,
) {
    std::thread::spawn(move || {
        let core = CoreAdapter::open_at(vault_dir);
        let total = paths.len();
        let mut added = 0usize;
        let mut duplicates = 0usize;
        let mut failures: Vec<String> = Vec::new();
        for (index, path) in paths.iter().enumerate() {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            let _ = tx.send(JobMsg::ImportProgress {
                done: index,
                total,
                current: name.clone(),
            });
            match core.add_file_checked(path, expected) {
                Ok(outcome) => {
                    if outcome.duplicate {
                        duplicates += 1;
                    } else {
                        added += 1;
                    }
                    if total == 1 {
                        let _ = tx.send(JobMsg::ImportDone {
                            is_error: false,
                            message: outcome_message(
                                &outcome.wallpaper.original_name,
                                outcome.duplicate,
                            ),
                            refresh: true,
                        });
                        return;
                    }
                }
                Err(e) => failures.push(format!("{name}: {e}")),
            }
        }
        let mut message = format!("Import finished: {added} added");
        if duplicates > 0 {
            message.push_str(&format!(", {duplicates} already in the vault"));
        }
        if !failures.is_empty() {
            message.push_str(&format!(
                ", {} failed ({})",
                failures.len(),
                failures.join("; ")
            ));
        }
        let _ = tx.send(JobMsg::ImportDone {
            is_error: !failures.is_empty() && added == 0,
            message,
            refresh: added > 0,
        });
    });
}

/// Download a URL into the vault on a background thread.
pub fn spawn_url_import(tx: Sender<JobMsg>, vault_dir: PathBuf, url: String) {
    std::thread::spawn(move || {
        let vault = match hk_core::Vault::open(&vault_dir) {
            Ok(vault) => vault,
            Err(e) => {
                let _ = tx.send(JobMsg::ImportDone {
                    is_error: true,
                    message: format!("Could not open the vault: {e}"),
                    refresh: false,
                });
                return;
            }
        };
        let progress_tx = tx.clone();
        let last_reported = std::cell::Cell::new(0u64);
        let result = url_import::download_into_vault(&vault, &url, &|bytes| {
            // Throttle: report at most every 256 KiB.
            if bytes - last_reported.get() >= 256 * 1024 {
                last_reported.set(bytes);
                let _ = progress_tx.send(JobMsg::DownloadProgress { bytes });
            }
        });
        let _ = tx.send(match result {
            Ok(outcome) => JobMsg::ImportDone {
                is_error: false,
                message: outcome_message(&outcome.wallpaper.original_name, outcome.duplicate),
                refresh: true,
            },
            Err(e) => JobMsg::ImportDone {
                is_error: true,
                message: e.to_string(),
                refresh: false,
            },
        });
    });
}

/// Generate (or load from cache) one thumbnail on a background thread.
pub fn spawn_thumbnail(tx: Sender<JobMsg>, vault_dir: PathBuf, wallpaper: Wallpaper) {
    std::thread::spawn(move || {
        let result = thumbs::ensure_thumbnail(&vault_dir, &wallpaper);
        let _ = tx.send(JobMsg::ThumbReady {
            wallpaper_id: wallpaper.id,
            result,
        });
    });
}

/// Decode animated GIF preview frames on a background thread.
pub fn spawn_gif_preview(tx: Sender<JobMsg>, stored_path: PathBuf, wallpaper_id: i64) {
    std::thread::spawn(move || {
        let result = thumbs::gif_preview_frames(&stored_path);
        let _ = tx.send(JobMsg::GifPreviewReady {
            wallpaper_id,
            result,
        });
    });
}

pub fn spawn_backup(tx: Sender<JobMsg>, vault_dir: PathBuf, dest: PathBuf) {
    std::thread::spawn(move || {
        let core = CoreAdapter::open_at(vault_dir);
        let msg = match core.export_backup(&dest) {
            Ok(()) => JobMsg::BackupDone {
                is_error: false,
                message: format!("Backup written to {}", dest.display()),
            },
            Err(e) => JobMsg::BackupDone {
                is_error: true,
                message: format!("Backup failed: {e}"),
            },
        };
        let _ = tx.send(msg);
    });
}

pub fn spawn_restore(tx: Sender<JobMsg>, vault_dir: PathBuf, src: PathBuf) {
    std::thread::spawn(move || {
        let core = CoreAdapter::open_at(vault_dir);
        let msg = match core.import_backup(&src) {
            Ok(report) => JobMsg::RestoreDone {
                is_error: false,
                message: format!(
                    "Restore complete: {} imported, {} duplicates skipped, \
                     {} playlists restored{}",
                    report.imported,
                    report.duplicates_skipped,
                    report.playlists_restored,
                    if report.settings_restored {
                        ", settings restored"
                    } else {
                        ""
                    }
                ),
                refresh: true,
            },
            Err(e) => JobMsg::RestoreDone {
                is_error: true,
                message: format!("Restore failed (nothing was changed): {e}"),
                refresh: false,
            },
        };
        let _ = tx.send(msg);
    });
}

pub fn spawn_verify(tx: Sender<JobMsg>, vault_dir: PathBuf) {
    std::thread::spawn(move || {
        let core = CoreAdapter::open_at(vault_dir);
        let result = core.verify_library().map_err(|e| e.to_string());
        let _ = tx.send(JobMsg::VerifyDone { result });
    });
}

/// Locate `hk-renderer` (next to this executable first, then PATH) and
/// run its `--check`. Honest about every failure mode: not found, not
/// runnable, or its actual output.
pub fn spawn_renderer_check(tx: Sender<JobMsg>) {
    std::thread::spawn(move || {
        let message = renderer_check_message();
        let _ = tx.send(JobMsg::RendererCheckDone { message });
    });
}

fn renderer_check_message() -> String {
    let exe_name = if cfg!(windows) {
        "hk-renderer.exe"
    } else {
        "hk-renderer"
    };
    let sibling = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(exe_name)));
    let candidates: Vec<PathBuf> = sibling.into_iter().collect();
    let mut last_error = String::new();
    for candidate in candidates
        .iter()
        .map(|p| p.as_os_str())
        .chain([std::ffi::OsStr::new(exe_name)])
    {
        match std::process::Command::new(candidate)
            .arg("--check")
            .output()
        {
            Ok(output) => {
                let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                let detail = if !stdout.is_empty() { stdout } else { stderr };
                return format!(
                    "hk-renderer --check ({}): {}",
                    candidate.to_string_lossy(),
                    if detail.is_empty() {
                        format!("exited with {}", output.status)
                    } else {
                        detail
                    }
                );
            }
            Err(e) => last_error = e.to_string(),
        }
    }
    format!(
        "hk-renderer not found next to the GUI or on PATH ({last_error}); \
         renderer health is unknown, not assumed"
    )
}

/// Native multi-select file dialog on a background thread (the dialog
/// itself is modal OS UI; the egui frame loop stays free).
pub fn spawn_file_picker(tx: Sender<JobMsg>, expected: MediaKind) {
    std::thread::spawn(move || {
        let (title, extensions): (&str, &[&str]) = match expected {
            MediaKind::Video => ("Add Video", &["mp4", "webm", "mkv", "mov", "avi"]),
            _ => ("Add Photo", &["png", "jpg", "jpeg", "webp", "bmp", "gif"]),
        };
        let paths = rfd::FileDialog::new()
            .set_title(title)
            .add_filter(title, extensions)
            .pick_files()
            .unwrap_or_default();
        let _ = tx.send(JobMsg::FilesPicked { expected, paths });
    });
}

pub fn spawn_backup_picker(tx: Sender<JobMsg>) {
    std::thread::spawn(move || {
        let path = rfd::FileDialog::new()
            .set_title("Export .hkvault backup")
            .set_file_name("hk-live-wallpaper-backup.hkvault")
            .add_filter("HK vault backup", &["hkvault"])
            .save_file();
        let _ = tx.send(JobMsg::BackupPathPicked { path });
    });
}

pub fn spawn_restore_picker(tx: Sender<JobMsg>) {
    std::thread::spawn(move || {
        let path = rfd::FileDialog::new()
            .set_title("Restore .hkvault backup")
            .add_filter("HK vault backup", &["hkvault"])
            .pick_file();
        let _ = tx.send(JobMsg::RestorePathPicked { path });
    });
}

/// Scan the shared library folder and import every applyable file
/// into the vault (hash-deduped, originals untouched). Linux only:
/// the scan/config live in hk-host-linux.
#[cfg(target_os = "linux")]
pub fn spawn_library_import(tx: Sender<JobMsg>, vault_dir: PathBuf, root: PathBuf) {
    std::thread::spawn(move || {
        let scan = match hk_host_linux::library::scan_library(&root) {
            Ok(scan) => scan,
            Err(e) => {
                let _ = tx.send(JobMsg::ImportDone {
                    is_error: true,
                    message: format!("Shared library scan failed: {e}"),
                    refresh: false,
                });
                return;
            }
        };
        if scan.items.is_empty() {
            let _ = tx.send(JobMsg::ImportDone {
                is_error: false,
                message: format!("Shared library: {} — nothing to import", scan.summary()),
                refresh: false,
            });
            return;
        }
        let core = CoreAdapter::open_at(vault_dir);
        let total = scan.items.len();
        let mut added = 0usize;
        let mut duplicates = 0usize;
        let mut failures: Vec<String> = Vec::new();
        for (index, item) in scan.items.iter().enumerate() {
            let name = item
                .path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| item.path.display().to_string());
            let _ = tx.send(JobMsg::ImportProgress {
                done: index,
                total,
                current: name.clone(),
            });
            match core.add_file_any(&item.path) {
                Ok(outcome) => {
                    if outcome.duplicate {
                        duplicates += 1;
                    } else {
                        added += 1;
                    }
                }
                Err(e) => failures.push(format!("{name}: {e}")),
            }
        }
        let mut message = format!(
            "Shared library import: {added} added, {duplicates} already in the vault ({})",
            scan.summary()
        );
        if !failures.is_empty() {
            message.push_str(&format!(
                ", {} failed ({})",
                failures.len(),
                failures.join("; ")
            ));
        }
        let _ = tx.send(JobMsg::ImportDone {
            is_error: !failures.is_empty() && added == 0,
            message,
            refresh: added > 0,
        });
    });
}

/// Native folder dialog for the shared library folder.
pub fn spawn_library_folder_picker(tx: Sender<JobMsg>) {
    std::thread::spawn(move || {
        let path = rfd::FileDialog::new()
            .set_title("Choose shared library folder (HKMedia/LiveWallpaper)")
            .pick_folder();
        let _ = tx.send(JobMsg::LibraryFolderPicked { path });
    });
}
