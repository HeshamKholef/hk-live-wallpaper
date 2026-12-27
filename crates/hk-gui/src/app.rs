//! HK Live Wallpaper GUI (M2: GUI complete).
//!
//! Real here: vault-backed gallery with generated thumbnails, native
//! file dialogs, Add URL download, search/favorites/sorting/context
//! menus, full playlist editing, preview panel (animated GIF preview,
//! video poster), real display enumeration with persisted assignment,
//! performance/settings pages, `.hkvault` backup/restore and library
//! verification — all file/network/decode work on background threads.
//!
//! M3/M4: on Linux, Apply drives the real supervisor + GNOME
//! extension path (renderer window cloned into the shell background
//! group; stills via file actor) on a background thread, with typed
//! errors surfaced honestly and no floating-window fallback. The
//! behind-icons result is not claimed verified until seen on a real
//! session. Windows WorkerW remains M5.

use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, Frame, RichText, Stroke};
use hk_core::{DisplayInfo, LibraryIssue, Playlist, Settings, Wallpaper};

use crate::core_adapter::CoreAdapter;
use crate::gallery::SortOrder;
use crate::jobs::{self, JobMsg};
use crate::theme;
use crate::thumbs::MediaMeta;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Page {
    Gallery,
    Playlist,
    Displays,
    Performance,
    Settings,
}

impl Page {
    pub(crate) const ALL: [Page; 5] = [
        Page::Gallery,
        Page::Playlist,
        Page::Displays,
        Page::Performance,
        Page::Settings,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Page::Gallery => "Gallery",
            Page::Playlist => "Playlist",
            Page::Displays => "Displays",
            Page::Performance => "Performance",
            Page::Settings => "Settings",
        }
    }
}

/// Thumbnail state per wallpaper id.
pub(crate) enum ThumbState {
    Loading,
    Ready(egui::TextureHandle, MediaMeta),
    Failed(String),
}

/// Decoded animated GIF preview for the selected wallpaper.
pub(crate) struct GifPreview {
    pub(crate) wallpaper_id: i64,
    pub(crate) frames: Vec<(egui::TextureHandle, u32)>, // (texture, delay_ms)
    pub(crate) started: Instant,
}

pub(crate) struct Status {
    pub(crate) is_error: bool,
    pub(crate) message: String,
    pub(crate) shown_at: Instant,
}

pub struct HkApp {
    pub(crate) core: CoreAdapter,
    pub(crate) page: Page,
    pub(crate) wallpapers: Vec<Wallpaper>,
    pub(crate) playlists: Vec<Playlist>,
    pub(crate) playlist_items: Vec<Wallpaper>,
    pub(crate) selected_playlist_id: Option<i64>,
    pub(crate) search: String,
    pub(crate) favorites_only: bool,
    pub(crate) sort: SortOrder,
    pub(crate) selected_id: Option<i64>,
    pub(crate) settings: Settings,
    pub(crate) settings_loaded: bool,
    pub(crate) status: Option<Status>,
    /// Background-work label shown with a spinner (import/download/…).
    pub(crate) busy: Option<String>,
    pub(crate) job_tx: Sender<JobMsg>,
    pub(crate) job_rx: Receiver<JobMsg>,
    pub(crate) thumbs: HashMap<i64, ThumbState>,
    pub(crate) gif_preview: Option<GifPreview>,
    pub(crate) gif_loading_for: Option<i64>,
    // Dialogs / transient edit state.
    pub(crate) url_dialog_open: bool,
    /// Focus the URL field once when the dialog opens (not every
    /// frame — repeated request_focus fights the user's clicks).
    pub(crate) url_dialog_focus_pending: bool,
    pub(crate) url_text: String,
    pub(crate) new_playlist_name: String,
    pub(crate) rename_playlist: Option<(i64, String)>,
    pub(crate) confirm_delete_playlist: Option<Playlist>,
    pub(crate) confirm_remove_wallpaper: Option<Wallpaper>,
    // Displays / performance / settings pages.
    pub(crate) displays: Option<Result<Vec<DisplayInfo>, String>>,
    pub(crate) selected_display_id: Option<String>,
    pub(crate) renderer_check: Option<String>,
    pub(crate) renderer_check_running: bool,
    pub(crate) verify_report: Option<Result<Vec<LibraryIssue>, String>>,
    pub(crate) verify_running: bool,
    /// Last daemon status poll (Linux). Playback is owned by the
    /// detached daemon, never by this GUI process.
    #[cfg(target_os = "linux")]
    pub(crate) last_daemon_poll: Option<Instant>,
    /// Human playback state for the preview panel.
    pub(crate) playback_label: String,
    /// True when the daemon reports paused (manual/fullscreen/battery).
    pub(crate) playback_paused: bool,
    /// Shared library folder text field (Linux Settings page).
    pub(crate) library_dir_text: String,
    pub(crate) applying: bool,
}

/// Arabic fallback font (2026-12-20 tofu fix): egui's default
/// font has no Arabic glyphs, so Arabic keyboard input rendered
/// as boxes in every text field. Load a system Arabic font
/// (Noto Sans Arabic, SIL OFL-1.1) at runtime and append it as
/// fallback to both families — Latin rendering is unchanged, no
/// font bytes are embedded in the binary. Honest limit: egui
/// does no Arabic shaping/RTL reordering, so glyphs render but
/// joining/order in mixed text is imperfect; Latin URLs are exact.
fn install_arabic_fallback(ctx: &egui::Context) {
    const CANDIDATES: &[&str] = &[
        "/usr/share/fonts/truetype/noto/NotoSansArabic-Regular.ttf",
        "/usr/share/fonts/noto/NotoSansArabic-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoKufiArabic-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ];
    for path in CANDIDATES {
        if let Ok(bytes) = std::fs::read(path) {
            let mut fonts = egui::FontDefinitions::default();
            fonts.font_data.insert(
                "hk-arabic-fallback".to_owned(),
                std::sync::Arc::new(egui::FontData::from_owned(bytes)),
            );
            for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                if let Some(list) = fonts.families.get_mut(&family) {
                    list.push("hk-arabic-fallback".to_owned());
                }
            }
            ctx.set_fonts(fonts);
            eprintln!("hk-gui: Arabic fallback font loaded from {path}");
            return;
        }
    }
    eprintln!("hk-gui: no system Arabic font found; Arabic text may show tofu");
}

#[cfg(target_os = "linux")]
fn default_library_dir_text() -> String {
    hk_host_linux::library::resolve_library_dir()
        .map(|dir| dir.display().to_string())
        .unwrap_or_default()
}

#[cfg(not(target_os = "linux"))]
fn default_library_dir_text() -> String {
    String::new()
}

impl HkApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        install_arabic_fallback(&cc.egui_ctx);
        cc.egui_ctx.set_theme(egui::Theme::Dark);
        cc.egui_ctx.set_style_of(egui::Theme::Dark, theme::style());
        let (job_tx, job_rx) = channel();
        let core = CoreAdapter::open_default();
        let mut app = Self {
            core,
            page: Page::Gallery,
            wallpapers: Vec::new(),
            playlists: Vec::new(),
            playlist_items: Vec::new(),
            selected_playlist_id: None,
            search: String::new(),
            favorites_only: false,
            sort: SortOrder::default(),
            selected_id: None,
            settings: Settings::default(),
            settings_loaded: false,
            status: None,
            busy: None,
            job_tx,
            job_rx,
            thumbs: HashMap::new(),
            gif_preview: None,
            gif_loading_for: None,
            url_dialog_open: false,
            url_dialog_focus_pending: false,
            url_text: String::new(),
            new_playlist_name: String::new(),
            rename_playlist: None,
            confirm_delete_playlist: None,
            confirm_remove_wallpaper: None,
            displays: None,
            selected_display_id: None,
            renderer_check: None,
            renderer_check_running: false,
            verify_report: None,
            verify_running: false,
            #[cfg(target_os = "linux")]
            last_daemon_poll: None,
            playback_label: "Playback: stopped".to_string(),
            playback_paused: false,
            library_dir_text: default_library_dir_text(),
            applying: false,
        };
        if let Some(err) = app.core.open_error().map(str::to_owned) {
            app.set_status(true, format!("Could not open the vault: {err}"));
        }
        app.refresh();
        app
    }

    pub(crate) fn set_status(&mut self, is_error: bool, message: String) {
        self.status = Some(Status {
            is_error,
            message,
            shown_at: Instant::now(),
        });
    }

    /// Reload wallpapers/playlists/settings from the vault. Errors are
    /// reported in the status toast; stale data is dropped rather than
    /// presented as current.
    pub(crate) fn refresh(&mut self) {
        match self.core.wallpapers(&self.search) {
            Ok(list) => {
                if let Some(id) = self.selected_id {
                    if !list.iter().any(|w| w.id == id) {
                        self.selected_id = None;
                    }
                }
                // Drop thumbnail state for wallpapers that no longer exist.
                let live: std::collections::HashSet<i64> = list.iter().map(|w| w.id).collect();
                if self.search.trim().is_empty() {
                    self.thumbs.retain(|id, _| live.contains(id));
                }
                self.wallpapers = list;
            }
            Err(e) => {
                self.wallpapers.clear();
                self.set_status(true, e.to_string());
            }
        }
        match self.core.playlists() {
            Ok(playlists) => {
                if let Some(id) = self.selected_playlist_id {
                    if !playlists.iter().any(|p| p.id == id) {
                        self.selected_playlist_id = None;
                    }
                }
                if self.selected_playlist_id.is_none() {
                    self.selected_playlist_id = self
                        .settings
                        .active_playlist_id
                        .filter(|id| playlists.iter().any(|p| p.id == *id))
                        .or_else(|| playlists.first().map(|p| p.id));
                }
                self.playlists = playlists;
            }
            Err(_) => self.playlists.clear(),
        }
        self.refresh_playlist_items();
        if !self.settings_loaded {
            match self.core.load_settings() {
                Ok(settings) => {
                    self.settings = settings;
                    self.settings_loaded = true;
                    // Re-pick the selected playlist now settings are known.
                    if let Some(active) = self.settings.active_playlist_id {
                        if self.playlists.iter().any(|p| p.id == active) {
                            self.selected_playlist_id = Some(active);
                            self.refresh_playlist_items();
                        }
                    }
                }
                Err(e) => {
                    if self.core.is_open() {
                        self.set_status(true, format!("Could not load settings: {e}"));
                    }
                }
            }
        }
    }

    pub(crate) fn refresh_playlist_items(&mut self) {
        self.playlist_items = match self.selected_playlist_id {
            Some(id) => self.core.playlist_items(id).unwrap_or_default(),
            None => Vec::new(),
        };
    }

    pub(crate) fn selected(&self) -> Option<&Wallpaper> {
        let id = self.selected_id?;
        self.wallpapers
            .iter()
            .find(|w| w.id == id)
            .or_else(|| self.playlist_items.iter().find(|w| w.id == id))
    }

    /// Persist settings immediately (M2 pages save on change, no
    /// separate Save button to forget). Errors surface as toasts.
    pub(crate) fn save_settings(&mut self) {
        if let Err(e) = self.core.save_settings(&self.settings) {
            self.set_status(true, format!("Could not save settings: {e}"));
            return;
        }
        // Push to the running daemon so pause-policy toggles apply
        // to the current wallpaper immediately (Linux; no daemon =
        // nothing playing, the saved settings apply next time).
        #[cfg(target_os = "linux")]
        {
            if hk_host_linux::daemon::socket_path().exists() {
                let settings = self.settings.clone();
                std::thread::spawn(move || {
                    let _ = hk_host_linux::daemon::request(serde_json::json!({
                        "cmd": "update_settings",
                        "settings": settings,
                    }));
                });
            }
        }
    }

    /// Persist the shared library folder choice (Linux config.json).
    pub(crate) fn save_library_dir(&mut self) {
        #[cfg(target_os = "linux")]
        {
            let dir = self.library_dir_text.trim().to_string();
            let result = hk_host_linux::library::load_config().and_then(|mut config| {
                config.library_dir = if dir.is_empty() {
                    None
                } else {
                    Some(std::path::PathBuf::from(&dir))
                };
                hk_host_linux::library::save_config(&config)
            });
            match result {
                Ok(()) => self.set_status(
                    false,
                    if dir.is_empty() {
                        "Shared library folder reset to ~/HKMedia/LiveWallpaper".to_string()
                    } else {
                        format!("Shared library folder saved: {dir}")
                    },
                ),
                Err(e) => self.set_status(true, format!("Could not save library folder: {e}")),
            }
        }
        #[cfg(not(target_os = "linux"))]
        self.set_status(
            true,
            "Shared library folder config is Linux-only".to_string(),
        );
    }

    pub(crate) fn toggle_favorite(&mut self, wallpaper: &Wallpaper) {
        match self.core.set_favorite(wallpaper.id, !wallpaper.favorite) {
            Ok(()) => self.refresh(),
            Err(e) => self.set_status(true, e.to_string()),
        }
    }

    /// Resolve (display, monitor_index) for apply: selected display
    /// if known, else primary/first from the host. Never invented.
    pub(crate) fn apply_display(&mut self) -> Result<(DisplayInfo, i32), String> {
        if self.displays.is_none() {
            self.refresh_displays();
        }
        let displays = match &self.displays {
            Some(Ok(displays)) if !displays.is_empty() => displays.clone(),
            Some(Ok(_)) => return Err("host reported no connected displays".to_string()),
            Some(Err(e)) => return Err(format!("display enumeration failed: {e}")),
            None => return Err("displays not loaded yet".to_string()),
        };
        let index = self
            .selected_display_id
            .as_ref()
            .and_then(|id| displays.iter().position(|d| &d.id == id))
            .or_else(|| displays.iter().position(|d| d.primary))
            .unwrap_or(0);
        Ok((displays[index].clone(), index as i32))
    }

    /// Apply the selected wallpaper for real (Linux M3/M4 path).
    /// Runs on a background thread; result arrives as ApplyDone.
    pub(crate) fn apply_selected(&mut self) {
        let Some(wallpaper) = self.selected().cloned() else {
            self.set_status(true, "Select a wallpaper first".to_string());
            return;
        };
        let path = self.core.stored_path(&wallpaper);
        let (display, monitor_index) = match self.apply_display() {
            Ok(pair) => pair,
            Err(e) => {
                self.set_status(true, format!("Apply '{}': {e}", wallpaper.original_name));
                return;
            }
        };
        #[cfg(target_os = "linux")]
        {
            let tx = self.job_tx.clone();
            let settings = self.settings.clone();
            let name = wallpaper.original_name.clone();
            self.applying = true;
            self.busy = Some(format!("Applying '{name}'…"));
            std::thread::spawn(move || {
                let result = hk_host_linux::daemon::ensure_daemon()
                    .and_then(|()| {
                        hk_host_linux::daemon::request(serde_json::json!({
                            "cmd": "apply_single",
                            "media": path,
                            "display": display,
                            "monitor_index": monitor_index,
                            "settings": settings,
                        }))
                    })
                    .and_then(|reply| {
                        if reply.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
                            Ok(())
                        } else {
                            Err(hk_core::Error::Unsupported(
                                reply
                                    .get("error")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("daemon apply failed")
                                    .to_string(),
                            ))
                        }
                    });
                let _ = tx.send(JobMsg::ApplyDone {
                    is_error: result.is_err(),
                    message: match result {
                        Ok(()) => format!(
                            "Applied '{name}' — daemon owns playback now; \
                             closing this window keeps the wallpaper running"
                        ),
                        Err(e) => format!("Apply '{name}' failed: {e}"),
                    },
                });
            });
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (path, display, monitor_index);
            self.set_status(
                true,
                format!(
                    "Apply '{}': desktop attach is implemented for Linux/GNOME                      (M4); Windows WorkerW lands in M5. Your desktop was not changed.",
                    wallpaper.original_name
                ),
            );
        }
    }

    /// Apply the selected playlist with rotation (Linux).
    pub(crate) fn apply_playlist(&mut self) {
        if self.playlist_items.is_empty() {
            self.set_status(true, "Playlist is empty; add wallpapers first".to_string());
            return;
        }
        let items: Vec<std::path::PathBuf> = self
            .playlist_items
            .iter()
            .map(|w| self.core.stored_path(w))
            .collect();
        let (display, monitor_index) = match self.apply_display() {
            Ok(pair) => pair,
            Err(e) => {
                self.set_status(true, format!("Apply playlist: {e}"));
                return;
            }
        };
        #[cfg(target_os = "linux")]
        {
            let tx = self.job_tx.clone();
            let settings = self.settings.clone();
            let count = items.len();
            self.applying = true;
            self.busy = Some("Applying playlist…".to_string());
            std::thread::spawn(move || {
                let result = hk_host_linux::daemon::ensure_daemon()
                    .and_then(|()| {
                        hk_host_linux::daemon::request(serde_json::json!({
                            "cmd": "apply_playlist",
                            "items": items,
                            "display": display,
                            "monitor_index": monitor_index,
                            "settings": settings,
                        }))
                    })
                    .and_then(|reply| {
                        if reply.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
                            Ok(())
                        } else {
                            Err(hk_core::Error::Unsupported(
                                reply
                                    .get("error")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("daemon playlist apply failed")
                                    .to_string(),
                            ))
                        }
                    });
                let _ = tx.send(JobMsg::ApplyDone {
                    is_error: result.is_err(),
                    message: match result {
                        Ok(()) => format!(
                            "Playlist applied ({count} wallpaper(s), daemon \
                             rotation engine running)"
                        ),
                        Err(e) => format!("Apply playlist failed: {e}"),
                    },
                });
            });
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (items, display, monitor_index);
            self.set_status(
                true,
                "Apply playlist: desktop attach is implemented for Linux/GNOME                  (M4); Windows WorkerW lands in M5."
                    .to_string(),
            );
        }
    }

    pub(crate) fn stop(&mut self) {
        #[cfg(target_os = "linux")]
        {
            let tx = self.job_tx.clone();
            self.applying = true;
            self.busy = Some("Stopping…".to_string());
            std::thread::spawn(move || {
                // Stop stops the daemon too (it exits after
                // revealing the static wallpaper).
                let result = if hk_host_linux::daemon::socket_path().exists() {
                    hk_host_linux::daemon::request(serde_json::json!({"cmd": "stop"})).and_then(
                        |reply| {
                            if reply.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
                                Ok(())
                            } else {
                                Err(hk_core::Error::Unsupported(
                                    reply
                                        .get("error")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("daemon stop failed")
                                        .to_string(),
                                ))
                            }
                        },
                    )
                } else {
                    Ok(())
                };
                let _ = tx.send(JobMsg::ApplyDone {
                    is_error: result.is_err(),
                    message: match result {
                        Ok(()) => "Stopped — static wallpaper restored".to_string(),
                        Err(e) => format!("Stop failed: {e}"),
                    },
                });
            });
        }
        #[cfg(not(target_os = "linux"))]
        {
            self.set_status(
                true,
                "Stop: no renderer is attached on this platform yet (M5).".to_string(),
            );
        }
    }

    /// Next wallpaper in the applied playlist / library folder.
    pub(crate) fn next_wallpaper(&mut self) {
        #[cfg(target_os = "linux")]
        {
            let tx = self.job_tx.clone();
            self.applying = true;
            self.busy = Some("Next wallpaper…".to_string());
            std::thread::spawn(move || {
                let result = daemon_request_ok(
                    serde_json::json!({"cmd": "next"}),
                    "daemon next failed (is a playlist or library folder playing?)",
                );
                let _ = tx.send(JobMsg::ApplyDone {
                    is_error: result.is_err(),
                    message: match result {
                        Ok(label) => label,
                        Err(e) => format!("Next failed: {e}"),
                    },
                });
            });
        }
        #[cfg(not(target_os = "linux"))]
        self.set_status(
            true,
            "Next: desktop attach is implemented for Linux/GNOME; Windows is in progress."
                .to_string(),
        );
    }

    /// Manual pause/resume toggle (wins over fullscreen/battery).
    pub(crate) fn toggle_pause(&mut self) {
        #[cfg(target_os = "linux")]
        {
            let tx = self.job_tx.clone();
            let paused = !self.playback_paused;
            self.applying = true;
            self.busy = Some(if paused { "Pausing…" } else { "Resuming…" }.to_string());
            std::thread::spawn(move || {
                let result = daemon_request_ok(
                    serde_json::json!({"cmd": "pause", "paused": paused}),
                    "daemon pause failed (is a wallpaper playing?)",
                );
                let _ = tx.send(JobMsg::ApplyDone {
                    is_error: result.is_err(),
                    message: match result {
                        Ok(label) => label,
                        Err(e) => format!("Pause/resume failed: {e}"),
                    },
                });
            });
        }
        #[cfg(not(target_os = "linux"))]
        self.set_status(
            true,
            "Pause: desktop attach is implemented for Linux/GNOME; Windows is in progress."
                .to_string(),
        );
    }

    /// Play the shared library folder in place (no vault import):
    /// scan, then apply as a playlist so Next/rotation work.
    /// Rotation interval/shuffle come from the saved settings.
    pub(crate) fn apply_library_folder(&mut self) {
        #[cfg(target_os = "linux")]
        {
            let root = std::path::PathBuf::from(self.library_dir_text.trim());
            if root.as_os_str().is_empty() {
                self.set_status(true, "Set the shared library folder first".to_string());
                return;
            }
            let (display, monitor_index) = match self.apply_display() {
                Ok(pair) => pair,
                Err(e) => {
                    self.set_status(true, format!("Play library folder: {e}"));
                    return;
                }
            };
            let tx = self.job_tx.clone();
            let settings = self.settings.clone();
            self.applying = true;
            self.busy = Some("Scanning shared library folder…".to_string());
            std::thread::spawn(move || {
                let result = hk_host_linux::library::scan_library(&root).and_then(|scan| {
                    if scan.items.is_empty() {
                        return Err(hk_core::Error::InvalidInput(format!(
                            "{} — nothing to play",
                            scan.summary()
                        )));
                    }
                    let summary = scan.summary();
                    let items = scan.paths();
                    hk_host_linux::daemon::ensure_daemon()?;
                    let reply = hk_host_linux::daemon::request(serde_json::json!({
                        "cmd": "apply_playlist",
                        "items": items,
                        "display": display,
                        "monitor_index": monitor_index,
                        "settings": settings,
                    }))?;
                    if reply.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
                        Ok(format!(
                            "Playing shared library folder ({summary}); \
                             Next advances, Stop restores the static wallpaper"
                        ))
                    } else {
                        Err(hk_core::Error::Unsupported(
                            reply
                                .get("error")
                                .and_then(|v| v.as_str())
                                .unwrap_or("daemon library apply failed")
                                .to_string(),
                        ))
                    }
                });
                let _ = tx.send(JobMsg::ApplyDone {
                    is_error: result.is_err(),
                    message: match result {
                        Ok(message) => message,
                        Err(e) => format!("Play library folder failed: {e}"),
                    },
                });
            });
        }
        #[cfg(not(target_os = "linux"))]
        self.set_status(
            true,
            "Shared library folder play is Linux/GNOME for now; Windows uses its own folder scan."
                .to_string(),
        );
    }

    /// Poll the daemon for true playback state + queued events
    /// (rotation, pause, renderer death/breaker). Throttled; a
    /// missing daemon means stopped. Reopening the GUI therefore
    /// shows the real state of a wallpaper applied earlier.
    fn poll_host_events(&mut self) {
        #[cfg(target_os = "linux")]
        {
            if let Some(last) = self.last_daemon_poll {
                if last.elapsed() < Duration::from_millis(500) {
                    return;
                }
            }
            self.last_daemon_poll = Some(Instant::now());
            if !hk_host_linux::daemon::socket_path().exists() {
                return;
            }
            let Ok(reply) = hk_host_linux::daemon::request(serde_json::json!({"cmd": "status"}))
            else {
                return;
            };
            if let Some(label) = reply.get("label").and_then(|v| v.as_str()) {
                self.playback_label = label.to_string();
            }
            if let Some(paused) = reply.get("paused").and_then(|v| v.as_bool()) {
                self.playback_paused = paused;
            }
            if let Some(events) = reply.get("events").and_then(|v| v.as_array()) {
                for event in events {
                    if let Some(label) = event.get("label").and_then(|v| v.as_str()) {
                        self.playback_label = label.to_string();
                    }
                    if let Some(toast) = event.get("toast").and_then(|v| v.as_str()) {
                        let is_error = event
                            .get("is_error")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                        self.set_status(is_error, toast.to_string());
                    }
                }
            }
        }
    }

    /// Queue thumbnail generation for a wallpaper if not already known.
    pub(crate) fn request_thumbnail(&mut self, wallpaper: &Wallpaper) {
        if self.thumbs.contains_key(&wallpaper.id) {
            return;
        }
        self.thumbs.insert(wallpaper.id, ThumbState::Loading);
        jobs::spawn_thumbnail(
            self.job_tx.clone(),
            self.core.vault_dir().clone(),
            wallpaper.clone(),
        );
    }

    /// Start animated GIF preview decoding when the selection is a GIF
    /// we have not decoded yet.
    pub(crate) fn maybe_load_gif_preview(&mut self) {
        let Some(wallpaper) = self.selected().cloned() else {
            return;
        };
        if wallpaper.kind != hk_core::MediaKind::Gif {
            return;
        }
        if self
            .gif_preview
            .as_ref()
            .is_some_and(|p| p.wallpaper_id == wallpaper.id)
            || self.gif_loading_for == Some(wallpaper.id)
        {
            return;
        }
        self.gif_loading_for = Some(wallpaper.id);
        jobs::spawn_gif_preview(
            self.job_tx.clone(),
            self.core.stored_path(&wallpaper),
            wallpaper.id,
        );
    }

    /// Drain background-job messages. Called every frame.
    pub(crate) fn poll_jobs(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.job_rx.try_recv() {
            match msg {
                JobMsg::ImportProgress {
                    done,
                    total,
                    current,
                } => {
                    self.busy = Some(format!("Importing {}/{total}: {current}", done + 1));
                }
                JobMsg::ImportDone {
                    is_error,
                    message,
                    refresh,
                } => {
                    self.busy = None;
                    self.set_status(is_error, message);
                    if refresh {
                        self.refresh();
                    }
                }
                JobMsg::DownloadProgress { bytes } => {
                    self.busy = Some(format!(
                        "Downloading… {}",
                        crate::widgets::human_size(bytes)
                    ));
                }
                JobMsg::ThumbReady {
                    wallpaper_id,
                    result,
                } => match result {
                    Ok((path, meta)) => match load_texture(ctx, &path, wallpaper_id) {
                        Ok(texture) => {
                            self.thumbs
                                .insert(wallpaper_id, ThumbState::Ready(texture, meta));
                        }
                        Err(e) => {
                            self.thumbs.insert(wallpaper_id, ThumbState::Failed(e));
                        }
                    },
                    Err(e) => {
                        self.thumbs.insert(wallpaper_id, ThumbState::Failed(e));
                    }
                },
                JobMsg::GifPreviewReady {
                    wallpaper_id,
                    result,
                } => {
                    if self.gif_loading_for == Some(wallpaper_id) {
                        self.gif_loading_for = None;
                    }
                    match result {
                        Ok(frames) => {
                            let textures = frames
                                .into_iter()
                                .enumerate()
                                .map(|(index, frame)| {
                                    let image = egui::ColorImage::from_rgba_unmultiplied(
                                        [frame.width as usize, frame.height as usize],
                                        &frame.rgba,
                                    );
                                    (
                                        ctx.load_texture(
                                            format!("gif-{wallpaper_id}-{index}"),
                                            image,
                                            egui::TextureOptions::LINEAR,
                                        ),
                                        frame.delay_ms,
                                    )
                                })
                                .collect();
                            self.gif_preview = Some(GifPreview {
                                wallpaper_id,
                                frames: textures,
                                started: Instant::now(),
                            });
                        }
                        Err(e) => {
                            self.set_status(true, format!("Animated GIF preview unavailable: {e}"));
                        }
                    }
                }
                JobMsg::BackupDone { is_error, message } => {
                    self.busy = None;
                    self.set_status(is_error, message);
                }
                JobMsg::RestoreDone {
                    is_error,
                    message,
                    refresh,
                } => {
                    self.busy = None;
                    self.set_status(is_error, message);
                    if refresh {
                        self.settings_loaded = false;
                        self.thumbs.clear();
                        self.gif_preview = None;
                        self.refresh();
                    }
                }
                JobMsg::VerifyDone { result } => {
                    self.verify_running = false;
                    self.verify_report = Some(result);
                }
                JobMsg::RendererCheckDone { message } => {
                    self.renderer_check_running = false;
                    self.renderer_check = Some(message);
                }
                JobMsg::FilesPicked { expected, paths } => {
                    if paths.is_empty() {
                        self.busy = None;
                    } else {
                        self.busy = Some(format!("Importing {} file(s)…", paths.len()));
                        jobs::spawn_import(
                            self.job_tx.clone(),
                            self.core.vault_dir().clone(),
                            paths,
                            expected,
                        );
                    }
                }
                JobMsg::BackupPathPicked { path } => match path {
                    Some(dest) => {
                        self.busy = Some("Writing backup…".to_string());
                        jobs::spawn_backup(
                            self.job_tx.clone(),
                            self.core.vault_dir().clone(),
                            dest,
                        );
                    }
                    None => self.busy = None,
                },
                JobMsg::ApplyDone { is_error, message } => {
                    self.applying = false;
                    self.busy = None;
                    if !is_error && message.starts_with("Stopped") {
                        self.playback_label = "Playback: stopped".to_string();
                        self.playback_paused = false;
                    }
                    self.set_status(is_error, message);
                }
                JobMsg::LibraryFolderPicked { path } => {
                    self.busy = None;
                    if let Some(path) = path {
                        self.library_dir_text = path.display().to_string();
                        self.save_library_dir();
                    }
                }
                JobMsg::RestorePathPicked { path } => match path {
                    Some(src) => {
                        self.busy = Some("Restoring backup…".to_string());
                        jobs::spawn_restore(
                            self.job_tx.clone(),
                            self.core.vault_dir().clone(),
                            src,
                        );
                    }
                    None => self.busy = None,
                },
            }
        }
        self.poll_host_events();
        if self.busy.is_some() || self.applying {
            ctx.request_repaint_after(Duration::from_millis(120));
        } else {
            // Keep supervisor events (rotation/pause/death) flowing.
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        ui.add_space(14.0);
        ui.label(
            RichText::new("HK Live Wallpaper")
                .size(19.0)
                .strong()
                .color(theme::TEXT),
        );
        ui.label(
            RichText::new("by HotShells WSP")
                .size(12.0)
                .color(theme::MUTED),
        );
        ui.add_space(18.0);
        for page in Page::ALL {
            let selected = self.page == page;
            let text = RichText::new(page.label()).size(14.0).color(if selected {
                theme::ACCENT
            } else {
                theme::TEXT
            });
            let button = egui::Button::new(text)
                .fill(if selected {
                    theme::CARD
                } else {
                    Color32::TRANSPARENT
                })
                .stroke(if selected {
                    Stroke::new(1.0, theme::ACCENT)
                } else {
                    Stroke::NONE
                })
                .corner_radius(8)
                .min_size(egui::vec2(ui.available_width(), 32.0));
            if ui.add(button).clicked() {
                self.page = page;
                if page == Page::Displays && self.displays.is_none() {
                    self.refresh_displays();
                }
            }
            ui.add_space(2.0);
        }
        ui.add_space(18.0);
        ui.separator();
        ui.add_space(8.0);
        ui.label(
            RichText::new(format!(
                "{} wallpaper(s) · {} playlist(s)",
                self.wallpapers.len(),
                self.playlists.len()
            ))
            .size(11.0)
            .color(theme::MUTED),
        );
        ui.label(
            RichText::new(format!("Vault: {}", self.core.vault_dir().display()))
                .size(11.0)
                .color(theme::MUTED),
        );
        if let Some(err) = self.core.open_error() {
            ui.label(
                RichText::new(format!("Vault unavailable: {err}"))
                    .size(11.0)
                    .color(theme::WARN),
            );
        }
    }

    pub(crate) fn refresh_displays(&mut self) {
        let result = self.core.displays().map_err(|e| e.to_string());
        if let Ok(displays) = &result {
            if self.selected_display_id.is_none() {
                self.selected_display_id = displays
                    .iter()
                    .find(|d| d.primary)
                    .or_else(|| displays.first())
                    .map(|d| d.id.clone());
            }
        }
        self.displays = Some(result);
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        // Add URL dialog.
        if self.url_dialog_open {
            let mut open = true;
            let mut submit = false;
            egui::Window::new("Add URL")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.set_min_width(420.0);
                    ui.label(
                        RichText::new(
                            "Paste a direct link to an image, GIF or video file. \
                             It is downloaded into the vault (deduplicated by \
                             hash, like a local file). Webpage links are refused.",
                        )
                        .color(theme::MUTED),
                    );
                    ui.add_space(8.0);
                    // Stable id + focus-once: without them the field
                    // showed a cursor but accepted no typing live
                    // (2026-12-20). Enter submits, Esc cancels.
                    let edit = ui.add(
                        egui::TextEdit::singleline(&mut self.url_text)
                            .id(egui::Id::unique("hk_url_input"))
                            .hint_text("https://example.com/wallpaper.mp4")
                            .desired_width(f32::INFINITY),
                    );
                    if self.url_dialog_focus_pending {
                        edit.request_focus();
                        self.url_dialog_focus_pending = false;
                    }
                    if edit.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        submit = true;
                    }
                    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        self.url_dialog_open = false;
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button("Download into vault").clicked() {
                            submit = true;
                        }
                        if ui.button("Cancel").clicked() {
                            self.url_dialog_open = false;
                        }
                    });
                });
            if !open {
                self.url_dialog_open = false;
            }
            if submit {
                let url = self.url_text.trim().to_string();
                match crate::url_import::validate_url(&url) {
                    Ok(url) => {
                        self.url_dialog_open = false;
                        self.url_text.clear();
                        self.busy = Some("Downloading…".to_string());
                        jobs::spawn_url_import(
                            self.job_tx.clone(),
                            self.core.vault_dir().clone(),
                            url,
                        );
                    }
                    Err(e) => self.set_status(true, e.to_string()),
                }
            }
        }

        // Confirm remove wallpaper.
        if let Some(wallpaper) = self.confirm_remove_wallpaper.clone() {
            let mut decided: Option<bool> = None;
            egui::Window::new("Remove wallpaper?")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.set_min_width(360.0);
                    ui.label(format!(
                        "Remove '{}' from the vault? The stored copy is deleted; \
                         your original file (wherever it came from) is untouched.",
                        wallpaper.original_name
                    ));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button("Remove").clicked() {
                            decided = Some(true);
                        }
                        if ui.button("Cancel").clicked() {
                            decided = Some(false);
                        }
                    });
                });
            match decided {
                Some(true) => {
                    self.confirm_remove_wallpaper = None;
                    match self.core.remove(wallpaper.id) {
                        Ok(()) => {
                            self.thumbs.remove(&wallpaper.id);
                            if self.selected_id == Some(wallpaper.id) {
                                self.selected_id = None;
                            }
                            self.set_status(
                                false,
                                format!("Removed '{}' from the vault", wallpaper.original_name),
                            );
                            self.refresh();
                        }
                        Err(e) => self.set_status(true, e.to_string()),
                    }
                }
                Some(false) => self.confirm_remove_wallpaper = None,
                None => {}
            }
        }

        // Confirm delete playlist.
        if let Some(playlist) = self.confirm_delete_playlist.clone() {
            let mut decided: Option<bool> = None;
            egui::Window::new("Delete playlist?")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.set_min_width(360.0);
                    ui.label(format!(
                        "Delete playlist '{}'? The wallpapers themselves stay in the vault.",
                        playlist.name
                    ));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button("Delete playlist").clicked() {
                            decided = Some(true);
                        }
                        if ui.button("Cancel").clicked() {
                            decided = Some(false);
                        }
                    });
                });
            match decided {
                Some(true) => {
                    self.confirm_delete_playlist = None;
                    match self.core.delete_playlist(playlist.id) {
                        Ok(()) => {
                            if self.settings.active_playlist_id == Some(playlist.id) {
                                self.settings.active_playlist_id = None;
                                self.save_settings();
                            }
                            if self.selected_playlist_id == Some(playlist.id) {
                                self.selected_playlist_id = None;
                            }
                            self.set_status(false, format!("Deleted playlist '{}'", playlist.name));
                            self.refresh();
                        }
                        Err(e) => self.set_status(true, e.to_string()),
                    }
                }
                Some(false) => self.confirm_delete_playlist = None,
                None => {}
            }
        }
    }
}

fn load_texture(
    ctx: &egui::Context,
    path: &std::path::Path,
    wallpaper_id: i64,
) -> Result<egui::TextureHandle, String> {
    let image = image::open(path).map_err(|e| format!("cannot load thumbnail: {e}"))?;
    let rgba = image.to_rgba8();
    let color_image = egui::ColorImage::from_rgba_unmultiplied(
        [rgba.width() as usize, rgba.height() as usize],
        &rgba,
    );
    Ok(ctx.load_texture(
        format!("thumb-{wallpaper_id}"),
        color_image,
        egui::TextureOptions::LINEAR,
    ))
}

impl eframe::App for HkApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_jobs(&ctx);
        self.maybe_load_gif_preview();

        // Toast expiry.
        if let Some(status) = &self.status {
            if status.shown_at.elapsed() > Duration::from_secs(9) {
                self.status = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(500));
            }
        }

        // Keyboard: Delete removes the selected wallpaper (with confirm).
        if self.page == Page::Gallery
            && !self.url_dialog_open
            && ctx.input(|i| i.key_pressed(egui::Key::Delete))
            && !ctx.memory(|m| m.focused().is_some())
        {
            if let Some(wallpaper) = self.selected().cloned() {
                self.confirm_remove_wallpaper = Some(wallpaper);
            }
        }

        egui::Panel::left("hk_sidebar")
            .exact_size(200.0)
            .resizable(false)
            .frame(Frame::new().fill(theme::SURFACE).inner_margin(16))
            .show(ui, |ui| self.sidebar(ui));

        egui::Panel::right("hk_preview")
            .exact_size(320.0)
            .resizable(false)
            .frame(Frame::new().fill(theme::SURFACE).inner_margin(16))
            .show(ui, |ui| self.preview_panel(ui));

        egui::Panel::bottom("hk_footer")
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(theme::BG)
                    .inner_margin(egui::Margin::symmetric(16, 8)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Made with love by HotShells WSP · hotshells.net")
                            .size(12.0)
                            .color(theme::MUTED),
                    );
                    if let Some(busy) = &self.busy {
                        ui.separator();
                        ui.spinner();
                        ui.label(RichText::new(busy).size(12.0).color(theme::ACCENT));
                    } else if let Some(status) = &self.status {
                        ui.separator();
                        ui.label(RichText::new(&status.message).size(12.0).color(
                            if status.is_error {
                                theme::WARN
                            } else {
                                theme::MUTED
                            },
                        ));
                    }
                });
            });

        egui::CentralPanel::default()
            .frame(Frame::new().fill(theme::BG).inner_margin(20))
            .show(ui, |ui| match self.page {
                Page::Gallery => self.gallery(ui),
                Page::Playlist => {
                    egui::ScrollArea::vertical().show(ui, |ui| self.playlist_page(ui));
                }
                Page::Displays => self.displays_page(ui),
                Page::Performance => {
                    egui::ScrollArea::vertical().show(ui, |ui| self.performance_page(ui));
                }
                Page::Settings => self.settings_page(ui),
            });

        self.dialogs(&ctx);
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        let c = theme::BG;
        [
            c.r() as f32 / 255.0,
            c.g() as f32 / 255.0,
            c.b() as f32 / 255.0,
            1.0,
        ]
    }
}

/// Send one daemon command and return its status label on success.
#[cfg(target_os = "linux")]
fn daemon_request_ok(payload: serde_json::Value, fallback: &str) -> Result<String, String> {
    if !hk_host_linux::daemon::socket_path().exists() {
        return Err("HK daemon is not running; apply a wallpaper first".to_string());
    }
    let reply = hk_host_linux::daemon::request(payload).map_err(|e| e.to_string())?;
    if reply.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
        Ok(reply
            .get("label")
            .and_then(|v| v.as_str())
            .unwrap_or("Playback updated")
            .to_string())
    } else {
        Err(reply
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or(fallback)
            .to_string())
    }
}
