//! Wallpaper supervisor (v9 mechanism change): the daemon/GUI
//! owns vault, playlists, settings and the assignment; the GNOME
//! extension owns the renderer process. `show()` hands the
//! assignment to the extension over D-Bus (`ApplyVideo`); the
//! extension launches hk-renderer via Meta.WaylandClient, adopts
//! its window as a DESKTOP toplevel, and runs the crash breaker
//! (respawn max 3 in 60 s, then the still frame stays).
//!
//! Why: daemon-spawned renderer + reparent into _backgroundGroup
//! froze presentation on window open/switch three times (v6
//! clone tearing, v7 offload stall, v8 BGRA freeze, watched
//! tests 2026-12-20). The DESKTOP-window mechanism is how
//! Mabel/Hanabi do it. GUI close (X) touches neither extension
//! nor renderer. No foreground fallback, ever: if the extension
//! does not confirm rendering, the assignment is cleared and a
//! typed error returned.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use hk_core::{DisplayInfo, Error, MediaKind, Result, RotationTimer, Settings, ShuffleBag};

use crate::extension_client::{spawn_fullscreen_listener, ExtensionClient};
use crate::pause::{on_battery, PausePolicy, PauseReason};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SupervisorEvent {
    Playing {
        media: PathBuf,
        decode_path: String,
    },
    Paused {
        reason: String,
    },
    Resumed,
    Rotated {
        media: PathBuf,
    },
    /// Renderer died; extension breaker scheduled a respawn.
    RendererDied {
        reason: String,
        restart_in_secs: u64,
    },
    /// Extension breaker tripped: still frame remains, no more
    /// respawns until the user applies again manually.
    BreakerTripped {
        reason: String,
    },
    Error(String),
}

pub struct Supervisor {
    settings: Settings,
    display: Option<DisplayInfo>,
    monitor_index: i32,
    client: Option<ExtensionClient>,
    active: bool,
    current_media: Option<PathBuf>,
    playlist: Vec<PathBuf>,
    playlist_index: usize,
    shuffle_bag: Option<ShuffleBag>,
    rotation: RotationTimer,
    fullscreen: bool,
    fullscreen_rx: Option<Receiver<bool>>,
    on_battery: bool,
    last_battery_check: Instant,
    paused_reason: Option<PauseReason>,
    manual_pause: bool,
    announced_decode: String,
    last_renderer_state: String,
    last_status_check: Instant,
    events: Vec<SupervisorEvent>,
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Renderer binary discovery: `$HK_RENDERER_BIN`, then a sibling of
/// the current executable (packaged layout), then PATH. The path
/// is handed to the extension, which launches it.
pub fn renderer_bin() -> PathBuf {
    if let Ok(path) = std::env::var("HK_RENDERER_BIN") {
        if !path.trim().is_empty() {
            return PathBuf::from(path);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join("hk-renderer");
            if sibling.is_file() {
                return sibling;
            }
        }
    }
    PathBuf::from("hk-renderer")
}

impl Supervisor {
    pub fn new(settings: Settings) -> Self {
        Supervisor {
            settings,
            display: None,
            monitor_index: -1,
            client: None,
            active: false,
            current_media: None,
            playlist: Vec::new(),
            playlist_index: 0,
            shuffle_bag: None,
            rotation: RotationTimer::default(),
            fullscreen: false,
            fullscreen_rx: None,
            on_battery: false,
            last_battery_check: Instant::now() - Duration::from_secs(60),
            paused_reason: None,
            manual_pause: false,
            announced_decode: String::new(),
            last_renderer_state: String::new(),
            last_status_check: Instant::now(),
            events: Vec::new(),
        }
    }

    pub fn update_settings(&mut self, settings: Settings) {
        self.settings = settings;
        // A pause-policy toggle in the GUI takes effect on the
        // running wallpaper now, not at the next Apply.
        self.evaluate_pause();
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn current_media(&self) -> Option<&Path> {
        self.current_media.as_deref()
    }

    pub fn playlist_len(&self) -> usize {
        self.playlist.len()
    }

    /// 0-based index into the applied playlist, if one is applied.
    pub fn playlist_index(&self) -> Option<usize> {
        (!self.playlist.is_empty()).then_some(self.playlist_index)
    }

    pub fn is_paused(&self) -> bool {
        self.paused_reason.is_some()
    }

    pub fn paused_reason(&self) -> Option<PauseReason> {
        self.paused_reason
    }

    pub fn is_manual_pause(&self) -> bool {
        self.manual_pause
    }

    pub fn is_fullscreen(&self) -> bool {
        self.fullscreen
    }

    /// Advance to the next playlist item now (GUI/CLI Next).
    /// Shuffle-aware; resets the rotation timer so a timed switch
    /// does not immediately follow a manual one. A single applied
    /// wallpaper has no "next" — that is a typed error, not a
    /// silent re-apply of the same file.
    pub fn next(&mut self) -> Result<PathBuf> {
        if !self.active || self.playlist.len() <= 1 {
            return Err(Error::InvalidInput(
                "no playlist is playing; apply a playlist or the shared                  library folder first, then Next can advance it"
                    .to_string(),
            ));
        }
        self.playlist_index = self.next_playlist_index(false);
        let next = self.playlist[self.playlist_index].clone();
        self.rotation.mark_switched(unix_now());
        self.show(&next)?;
        self.events.push(SupervisorEvent::Rotated {
            media: next.clone(),
        });
        Ok(next)
    }

    /// Manual pause/resume (GUI/CLI). Manual pause wins over the
    /// fullscreen/battery policy and survives Next/rotation until
    /// resumed or stopped.
    pub fn set_manual_pause(&mut self, paused: bool) -> Result<()> {
        if !self.active {
            return Err(Error::InvalidInput(
                "nothing is playing; apply a wallpaper before pausing".to_string(),
            ));
        }
        self.manual_pause = paused;
        self.evaluate_pause();
        Ok(())
    }

    fn client(&mut self) -> Result<&ExtensionClient> {
        if self.client.is_none() {
            self.client = Some(ExtensionClient::connect()?);
        }
        Ok(self.client.as_ref().expect("just connected"))
    }

    /// Apply one wallpaper. Manual apply resets the extension
    /// breaker (ApplyVideo clears its restart history).
    pub fn apply_single(
        &mut self,
        media: &Path,
        display: DisplayInfo,
        monitor_index: i32,
    ) -> Result<()> {
        self.playlist.clear();
        self.rotation = RotationTimer::default();
        self.display = Some(display);
        self.monitor_index = monitor_index;
        self.show(media)
    }

    /// Apply a playlist with timed rotation (settings interval /
    /// shuffle). First item shows immediately.
    pub fn apply_playlist(
        &mut self,
        items: Vec<PathBuf>,
        display: DisplayInfo,
        monitor_index: i32,
    ) -> Result<()> {
        if items.is_empty() {
            return Err(Error::InvalidInput(
                "playlist is empty; nothing to apply".to_string(),
            ));
        }
        self.display = Some(display);
        self.monitor_index = monitor_index;
        self.playlist = items;
        self.shuffle_bag = if self.settings.shuffle {
            let ids: Vec<i64> = (0..self.playlist.len() as i64).collect();
            Some(ShuffleBag::new(
                ids,
                unix_now() as u64 ^ std::process::id() as u64,
            ))
        } else {
            None
        };
        self.playlist_index = self.next_playlist_index(true);
        self.rotation =
            RotationTimer::starting_now(self.settings.rotation_interval_secs, unix_now());
        let first = self.playlist[self.playlist_index].clone();
        self.show(&first)
    }

    fn next_playlist_index(&mut self, first: bool) -> usize {
        if self.playlist.len() <= 1 {
            return 0;
        }
        if let Some(bag) = &mut self.shuffle_bag {
            if let Some(id) = bag.draw() {
                return id as usize % self.playlist.len();
            }
        }
        if first {
            0
        } else {
            (self.playlist_index + 1) % self.playlist.len()
        }
    }

    /// Hand `media` to the extension. Extension is pinged first;
    /// rendering must be confirmed via GetStatus, otherwise the
    /// assignment is cleared and a typed error returned.
    fn show(&mut self, media: &Path) -> Result<()> {
        if !media.is_file() {
            return Err(Error::NotFound(format!(
                "wallpaper file not found: {}",
                media.display()
            )));
        }
        let display = self
            .display
            .clone()
            .ok_or_else(|| Error::InvalidInput("no display selected".to_string()))?;
        let kind = MediaKind::from_path(media)?;
        let monitor = self.monitor_index;

        let _ = self.client()?.ping()?;
        self.ensure_fullscreen_listener();
        self.current_media = Some(media.to_path_buf());
        self.announced_decode = String::new();

        if kind == MediaKind::Image {
            // Photo: GNOME wallpaper cover-fit (zoom) via the
            // extension's still-frame path; renderer stopped.
            self.client()?
                .set_wallpaper(&media.to_string_lossy(), monitor)?;
            self.active = true;
            self.last_renderer_state = "still".to_string();
            self.events.push(SupervisorEvent::Playing {
                media: media.to_path_buf(),
                decode_path: "still".to_string(),
            });
            return Ok(());
        }

        // Still-frame fallback: middle frame becomes the GNOME
        // wallpaper under the live DESKTOP window. Best-effort.
        let still = match still_frame_for(media, &display) {
            Ok(frame) => frame.to_string_lossy().into_owned(),
            Err(e) => {
                eprintln!("hk-supervisor: still frame skipped: {e}");
                String::new()
            }
        };
        let bin = renderer_bin();
        let fps_cap = self.settings.fps_cap as i32;
        self.client()?.apply_video(
            &media.to_string_lossy(),
            &bin.to_string_lossy(),
            fps_cap,
            monitor,
            &still,
        )?;
        if let Err(e) = self.wait_rendering(Duration::from_secs(10)) {
            let _ = self.client().and_then(|c| c.clear_wallpaper(monitor));
            self.active = false;
            return Err(e);
        }
        self.active = true;
        self.last_renderer_state = "playing".to_string();
        let decode_path = self
            .client()
            .and_then(|c| c.status())
            .ok()
            .and_then(|s| {
                s.get("decodePath")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
            })
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| "unknown".to_string());
        self.announced_decode = decode_path.clone();
        self.events.push(SupervisorEvent::Playing {
            media: media.to_path_buf(),
            decode_path,
        });
        self.paused_reason = None;
        // Fresh inputs, not stale defaults: applying while a
        // fullscreen app is already in front (or already on
        // battery) must pause immediately, not at the next signal.
        self.on_battery = on_battery();
        if let Ok(status) = self.client().and_then(|c| c.status()) {
            if let Some(fullscreen) = status.get("fullscreen").and_then(|v| v.as_bool()) {
                self.fullscreen = fullscreen;
            }
        }
        self.evaluate_pause();
        Ok(())
    }

    fn ensure_fullscreen_listener(&mut self) {
        if self.fullscreen_rx.is_none() {
            let (tx, rx) = channel();
            spawn_fullscreen_listener(tx);
            self.fullscreen_rx = Some(rx);
        }
    }

    fn wait_rendering(&mut self, timeout: Duration) -> Result<()> {
        let deadline = Instant::now() + timeout;
        loop {
            let status = self.client()?.status()?;
            let rendering = status
                .get("rendering")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let state = status
                .get("rendererState")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if rendering && (state == "playing" || state == "paused") {
                return Ok(());
            }
            if state == "breaker" || state == "dead" {
                let last_error = status
                    .get("lastError")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                return Err(Error::Unsupported(format!(
                    "extension renderer failed ({state}): {last_error}"
                )));
            }
            if Instant::now() >= deadline {
                let last_error = status
                    .get("lastError")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                return Err(Error::Unsupported(format!(
                    "extension did not confirm rendering within {}s{}; \
                     assignment cleared, still frame left in place",
                    timeout.as_secs(),
                    if last_error.is_empty() {
                        String::new()
                    } else {
                        format!(" (extension lastError: {last_error})")
                    }
                )));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Stop everything: extension kills the renderer and restores
    /// the user's GNOME wallpaper.
    pub fn stop(&mut self) -> Result<()> {
        self.playlist.clear();
        self.rotation = RotationTimer::default();
        self.active = false;
        self.current_media = None;
        self.paused_reason = None;
        self.manual_pause = false;
        self.last_renderer_state = String::new();
        let monitor = self.monitor_index;
        if self.client.is_some() {
            self.client()?.clear_wallpaper(monitor)?;
        }
        Ok(())
    }

    fn evaluate_pause(&mut self) {
        if !self.active {
            return;
        }
        let policy = PausePolicy::from_settings(&self.settings);
        let desired = if self.manual_pause {
            Some(PauseReason::Manual)
        } else {
            policy.evaluate(self.fullscreen, self.on_battery)
        };
        if desired == self.paused_reason {
            return;
        }
        match desired {
            Some(reason) => {
                let _ = self
                    .client()
                    .and_then(|c| c.set_paused(true, reason.label()));
                self.events.push(SupervisorEvent::Paused {
                    reason: reason.label().to_string(),
                });
            }
            None => {
                let _ = self.client().and_then(|c| c.set_paused(false, ""));
                self.events.push(SupervisorEvent::Resumed);
            }
        }
        self.paused_reason = desired;
    }

    /// Observe extension renderer state transitions (death,
    /// breaker, decode announcement). Throttled to 1 s; the
    /// extension owns respawn, we only report.
    fn observe_extension(&mut self) {
        if !self.active || self.last_status_check.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.last_status_check = Instant::now();
        let Ok(status) = self.client().and_then(|c| c.status()) else {
            return;
        };
        if let Some(fullscreen) = status.get("fullscreen").and_then(|v| v.as_bool()) {
            // Status is the extension's current truth; the signal
            // is only a fast path. This covers apply-while-
            // fullscreen and a listener that died with the bus.
            self.fullscreen = fullscreen;
        }
        let state = status
            .get("rendererState")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if let Some(decode) = status.get("decodePath").and_then(|v| v.as_str()) {
            if !decode.is_empty()
                && decode != "unknown"
                && decode != self.announced_decode
                && self.current_media.is_some()
            {
                self.announced_decode = decode.to_string();
                if let Some(media) = self.current_media.clone() {
                    self.events.push(SupervisorEvent::Playing {
                        media,
                        decode_path: decode.to_string(),
                    });
                }
            }
        }
        if state != self.last_renderer_state {
            let last_error = status
                .get("lastError")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            match state.as_str() {
                "dead" => self.events.push(SupervisorEvent::RendererDied {
                    reason: if last_error.is_empty() {
                        "renderer died; extension respawning".to_string()
                    } else {
                        last_error
                    },
                    restart_in_secs: 1,
                }),
                "breaker" => self.events.push(SupervisorEvent::BreakerTripped {
                    reason: if last_error.is_empty() {
                        "renderer crash-loop breaker tripped; still frame remains".to_string()
                    } else {
                        last_error
                    },
                }),
                _ => {}
            }
            self.last_renderer_state = state;
        }
    }

    /// Non-blocking housekeeping; call every GUI frame / timer tick.
    pub fn poll(&mut self) -> Vec<SupervisorEvent> {
        if let Some(rx) = &self.fullscreen_rx {
            while let Ok(fullscreen) = rx.try_recv() {
                self.fullscreen = fullscreen;
            }
        }
        if self.last_battery_check.elapsed() >= Duration::from_secs(10) {
            self.last_battery_check = Instant::now();
            self.on_battery = on_battery();
        }
        self.observe_extension();

        if self.active && self.playlist.len() > 1 && self.rotation.due(unix_now()) {
            self.playlist_index = self.next_playlist_index(false);
            let next = self.playlist[self.playlist_index].clone();
            self.rotation.mark_switched(unix_now());
            match self.show(&next) {
                Ok(()) => self.events.push(SupervisorEvent::Rotated { media: next }),
                Err(e) => self.events.push(SupervisorEvent::Error(format!(
                    "rotation to '{}' failed: {e}",
                    next.display()
                ))),
            }
        }

        self.evaluate_pause();
        std::mem::take(&mut self.events)
    }
}

/// Middle-frame still for the GNOME wallpaper fallback (v7).
/// Cached in ~/.cache/hk-live-wallpaper/ keyed by media path +
/// mtime. Uses ffmpeg/ffprobe when present; honest Err otherwise
/// (live playback never depends on the still).
fn still_frame_for(media: &Path, display: &DisplayInfo) -> Result<PathBuf> {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let meta = std::fs::metadata(media)
        .map_err(|e| Error::Unsupported(format!("still frame metadata: {e}")))?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut hasher = DefaultHasher::new();
    media.hash(&mut hasher);
    mtime.hash(&mut hasher);
    display.width.hash(&mut hasher);
    display.height.hash(&mut hasher);
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .ok_or_else(|| Error::Unsupported("no cache dir for still frame".into()))?
        .join("hk-live-wallpaper");
    std::fs::create_dir_all(&cache)
        .map_err(|e| Error::Unsupported(format!("still frame cache dir: {e}")))?;
    let out = cache.join(format!("still-{:016x}.png", hasher.finish()));
    if out.is_file() {
        return Ok(out);
    }
    // Duration via ffprobe; middle avoids black fade-in starts.
    let probe = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "csv=p=0",
        ])
        .arg(media)
        .output()
        .map_err(|e| Error::Unsupported(format!("ffprobe unavailable: {e}")))?;
    let duration: f64 = String::from_utf8_lossy(&probe.stdout)
        .trim()
        .parse()
        .unwrap_or(0.0);
    let seek = if duration > 1.0 { duration / 2.0 } else { 0.0 };
    let (w, h) = (display.width.max(1), display.height.max(1));
    let filter = format!("scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h}");
    let tmp = out.with_extension("tmp.png");
    let status = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-ss", &format!("{seek:.3}"), "-i"])
        .arg(media)
        .args(["-frames:v", "1", "-vf", &filter])
        .arg(&tmp)
        .status()
        .map_err(|e| Error::Unsupported(format!("ffmpeg unavailable: {e}")))?;
    if !status.success() || !tmp.is_file() {
        let _ = std::fs::remove_file(&tmp);
        return Err(Error::Unsupported(format!(
            "ffmpeg still frame failed ({status})"
        )));
    }
    std::fs::rename(&tmp, &out)
        .map_err(|e| Error::Unsupported(format!("still frame rename: {e}")))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_and_pause_without_playlist_are_typed_errors() {
        let mut supervisor = Supervisor::new(Settings::default());
        match supervisor.next() {
            Err(Error::InvalidInput(msg)) => assert!(msg.contains("no playlist")),
            other => panic!("expected InvalidInput, got {other:?}"),
        }
        assert!(matches!(
            supervisor.set_manual_pause(true),
            Err(Error::InvalidInput(_))
        ));
        assert!(!supervisor.is_paused());
        assert_eq!(supervisor.playlist_len(), 0);
        assert_eq!(supervisor.playlist_index(), None);
    }

    #[test]
    fn playlist_index_wraps_in_order() {
        let mut supervisor = Supervisor::new(Settings::default());
        supervisor.playlist = vec![
            PathBuf::from("/a.mp4"),
            PathBuf::from("/b.mp4"),
            PathBuf::from("/c.mp4"),
        ];
        assert_eq!(supervisor.next_playlist_index(true), 0);
        supervisor.playlist_index = 0;
        assert_eq!(supervisor.next_playlist_index(false), 1);
        supervisor.playlist_index = 2;
        assert_eq!(supervisor.next_playlist_index(false), 0);
    }
}
