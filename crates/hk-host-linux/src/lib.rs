//! HK Live Wallpaper — Linux wallpaper host (M3 supervisor + M4
//! GNOME extension client).
//!
//! Honesty contract (from the product brief):
//! - `capabilities()` reports `behind_icons: false` until the M4
//!   extension path is visually verified on a real GNOME session;
//!   the notes say whether the extension answered Ping. Hardware
//!   decode is `None` here — the renderer reports the decoder
//!   element actually in its pipeline, the host does not speculate.
//! - `displays()` returns only displays actually read from the
//!   system (`/sys/class/drm`, falling back to `xrandr`).
//! - `attach_media` drives the real supervisor + extension path.
//!   There is deliberately **no floating-window fallback**: if the
//!   extension is absent or does not confirm rendering, the
//!   renderer is killed and a typed error is returned.

pub mod autostart;
pub mod daemon;
pub mod extension_client;
pub mod library;
pub mod pause;
pub mod supervisor;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use hk_core::traits::{DisplayInfo, HostCapabilities, WallpaperHost};
use hk_core::{Error, Result, Settings};

pub use supervisor::{Supervisor, SupervisorEvent};

/// Linux host: owns the renderer supervisor.
pub struct LinuxHost {
    supervisor: Supervisor,
}

impl Default for LinuxHost {
    fn default() -> Self {
        Self::new()
    }
}

impl LinuxHost {
    pub fn new() -> Self {
        LinuxHost {
            supervisor: Supervisor::new(Settings::default()),
        }
    }

    pub fn supervisor_mut(&mut self) -> &mut Supervisor {
        &mut self.supervisor
    }

    /// Apply a playlist with rotation (GUI playlist page).
    pub fn apply_playlist(
        &mut self,
        items: Vec<PathBuf>,
        display: DisplayInfo,
        monitor_index: i32,
        settings: Settings,
    ) -> Result<()> {
        self.supervisor.update_settings(settings);
        self.supervisor
            .apply_playlist(items, display, monitor_index)
    }

    /// Drain supervisor events (playing/paused/rotated/errors).
    pub fn poll_events(&mut self) -> Vec<SupervisorEvent> {
        self.supervisor.poll()
    }

    pub fn is_active(&self) -> bool {
        self.supervisor.is_active()
    }

    /// Advance the applied playlist/library folder (Next).
    pub fn next(&mut self) -> Result<PathBuf> {
        self.supervisor.next()
    }

    /// Manual pause/resume; wins over fullscreen/battery policy.
    pub fn set_manual_pause(&mut self, paused: bool) -> Result<()> {
        self.supervisor.set_manual_pause(paused)
    }

    pub fn is_paused(&self) -> bool {
        self.supervisor.is_paused()
    }
}

impl WallpaperHost for LinuxHost {
    fn capabilities(&self) -> HostCapabilities {
        let extension_note = match extension_client::ExtensionClient::connect()
            .and_then(|c| c.ping())
        {
            Ok((version, shell)) => format!(
                "GNOME extension reachable (extension {version}, shell {shell});                  behind-icons rendering implemented but not yet visually                  verified on this session"
            ),
            Err(e) => format!("GNOME extension not reachable: {e}"),
        };
        HostCapabilities {
            platform: "linux".to_string(),
            // Clone-per-monitor is implemented; multi-monitor claim
            // waits for on-device verification.
            multi_monitor: false,
            // Not claimed until Hesham sees it behind the icons.
            behind_icons: false,
            hardware_decode: None,
            notes: format!(
                "v9 extension-owned renderer (WaylandClient launch, DESKTOP toplevel adoption, still-frame fallback). {extension_note}. No floating-window fallback is offered."
            ),
        }
    }

    fn displays(&self) -> Result<Vec<DisplayInfo>> {
        let drm = displays_from_drm(Path::new("/sys/class/drm"));
        if let Ok(displays) = &drm {
            if !displays.is_empty() {
                return drm;
            }
        }
        match displays_from_xrandr() {
            Ok(displays) if !displays.is_empty() => Ok(displays),
            Ok(_) => Err(Error::Unsupported(
                "no connected displays found via /sys/class/drm or xrandr".to_string(),
            )),
            Err(xrandr_err) => Err(Error::Unsupported(format!(
                "could not enumerate displays: DRM sysfs gave {}, xrandr gave {xrandr_err}",
                match &drm {
                    Ok(_) => "no connected displays".to_string(),
                    Err(e) => e.to_string(),
                }
            ))),
        }
    }

    fn attach(&mut self, _display: &DisplayInfo) -> Result<()> {
        Err(Error::Unsupported(
            "bare attach carries no media; use attach_media (supervisor +              GNOME extension). Refusing floating-window fallback"
                .to_string(),
        ))
    }

    fn attach_media(
        &mut self,
        display: &DisplayInfo,
        media_path: &Path,
        monitor_index: i32,
        settings: &Settings,
    ) -> Result<()> {
        self.supervisor.update_settings(settings.clone());
        self.supervisor
            .apply_single(media_path, display.clone(), monitor_index)
    }

    fn detach(&mut self) -> Result<()> {
        self.supervisor.stop()
    }

    fn restore_desktop(&mut self) -> Result<()> {
        self.supervisor.stop()
    }
}

/// Read connected connectors from DRM sysfs: each `card<N>-<connector>`
/// directory with `status` == "connected" and a `modes` file whose first
/// line is the preferred mode (`1920x1080`).
///
/// Position/scale/primary are not knowable from sysfs, so they are
/// reported as 0/0, 1.0, and "first connected is primary" — callers that
/// need real geometry should prefer a compositor source (M4).
fn displays_from_drm(drm_root: &Path) -> Result<Vec<DisplayInfo>> {
    let entries = fs::read_dir(drm_root)
        .map_err(|e| Error::Unsupported(format!("cannot read {}: {e}", drm_root.display())))?;
    let mut displays = Vec::new();
    let mut names: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    names.sort();
    for path in names {
        let Some(dir_name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        // Connector dirs look like "card0-HDMI-A-1"; skip "card0", "renderD128", …
        let Some(connector) = connector_name(dir_name) else {
            continue;
        };
        let status = fs::read_to_string(path.join("status")).unwrap_or_default();
        if status.trim() != "connected" {
            continue;
        }
        let modes = fs::read_to_string(path.join("modes")).unwrap_or_default();
        let Some((width, height)) = modes.lines().next().and_then(parse_mode) else {
            continue;
        };
        displays.push(DisplayInfo {
            id: connector.clone(),
            name: connector,
            width,
            height,
            scale: 1.0,
            x: 0,
            y: 0,
            primary: displays.is_empty(),
        });
    }
    Ok(displays)
}

/// `card0-HDMI-A-1` -> `HDMI-A-1`; `card0`/`renderD128` -> `None`.
fn connector_name(dir_name: &str) -> Option<String> {
    let rest = dir_name.strip_prefix("card")?;
    let dash = rest.find('-')?;
    if !rest[..dash].chars().all(|c| c.is_ascii_digit()) || dash == 0 {
        return None;
    }
    let connector = &rest[dash + 1..];
    if connector.is_empty() {
        None
    } else {
        Some(connector.to_string())
    }
}

/// `1920x1080` (optionally suffixed, e.g. `1920x1080i`) -> `(1920, 1080)`.
fn parse_mode(mode: &str) -> Option<(u32, u32)> {
    let (w, h) = mode.trim().split_once('x')?;
    let width: u32 = w.trim().parse().ok()?;
    let height_digits: String = h.chars().take_while(|c| c.is_ascii_digit()).collect();
    let height: u32 = height_digits.parse().ok()?;
    if width == 0 || height == 0 {
        None
    } else {
        Some((width, height))
    }
}

/// Fallback: parse `xrandr --query` connected lines, e.g.
/// `HDMI-1 connected primary 1920x1080+0+0 (normal …) 527mm x 296mm`.
/// Only lines with real geometry are reported; a connected output with no
/// active mode is skipped rather than guessed.
fn displays_from_xrandr() -> Result<Vec<DisplayInfo>> {
    let output = Command::new("xrandr")
        .arg("--query")
        .output()
        .map_err(|e| Error::Unsupported(format!("cannot run xrandr: {e}")))?;
    if !output.status.success() {
        return Err(Error::Unsupported(format!(
            "xrandr exited with {}",
            output.status
        )));
    }
    Ok(parse_xrandr(&String::from_utf8_lossy(&output.stdout)))
}

fn parse_xrandr(text: &str) -> Vec<DisplayInfo> {
    let mut displays = Vec::new();
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let Some(name) = fields.next() else { continue };
        if fields.next() != Some("connected") {
            continue;
        }
        let rest: Vec<&str> = fields.collect();
        let primary = rest.contains(&"primary");
        // Geometry token looks like 1920x1080+0+0 (offsets may be negative).
        let Some(geometry) = rest.iter().find(|f| parse_geometry(f).is_some()) else {
            continue;
        };
        let (width, height, x, y) = parse_geometry(geometry).expect("checked above");
        displays.push(DisplayInfo {
            id: name.to_string(),
            name: name.to_string(),
            width,
            height,
            scale: 1.0,
            x,
            y,
            primary,
        });
    }
    displays
}

/// `1920x1080+0+0` / `1920x1080-1920+0` -> `(1920, 1080, x, y)`.
fn parse_geometry(token: &str) -> Option<(u32, u32, i32, i32)> {
    let (mode, offsets) = token.split_once('+').or_else(|| {
        // Negative x offset: "1920x1080-1920+0" — split at the '-' after mode.
        let idx = token.find('-')?;
        Some((&token[..idx], &token[idx..]))
    })?;
    let (width, height) = parse_mode(mode)?;
    let offsets = if offsets.starts_with('+') || offsets.starts_with('-') {
        offsets.to_string()
    } else {
        format!("+{offsets}")
    };
    // offsets is now like "+0+0", "-1920+0", "+0-100".
    let mut parts = Vec::new();
    let mut current = String::new();
    for ch in offsets.chars() {
        if (ch == '+' || ch == '-') && !current.is_empty() {
            parts.push(current.clone());
            current.clear();
        }
        current.push(ch);
    }
    if !current.is_empty() {
        parts.push(current);
    }
    if parts.len() != 2 {
        return None;
    }
    let x: i32 = parts[0].parse().ok()?;
    let y: i32 = parts[1].parse().ok()?;
    Some((width, height, x, y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connector_names() {
        assert_eq!(
            connector_name("card0-HDMI-A-1").as_deref(),
            Some("HDMI-A-1")
        );
        assert_eq!(connector_name("card1-eDP-1").as_deref(), Some("eDP-1"));
        assert_eq!(connector_name("card0"), None);
        assert_eq!(connector_name("renderD128"), None);
        assert_eq!(connector_name("version"), None);
    }

    #[test]
    fn modes() {
        assert_eq!(parse_mode("1920x1080"), Some((1920, 1080)));
        assert_eq!(parse_mode("3840x2160i"), Some((3840, 2160)));
        assert_eq!(parse_mode("garbage"), None);
        assert_eq!(parse_mode("0x0"), None);
    }

    #[test]
    fn xrandr_parsing() {
        let text = "\
Screen 0: minimum 8 x 8, current 3840 x 1080, maximum 32767 x 32767
HDMI-1 connected primary 1920x1080+0+0 (normal left inverted right x axis y axis) 527mm x 296mm
DP-1 connected 1920x1080+1920+0 (normal left inverted right x axis y axis) 527mm x 296mm
DP-2 disconnected (normal left inverted right x axis y axis)
HDMI-2 connected (normal left inverted right x axis y axis)
";
        let displays = parse_xrandr(text);
        assert_eq!(displays.len(), 2);
        assert_eq!(displays[0].name, "HDMI-1");
        assert!(displays[0].primary);
        assert_eq!((displays[0].width, displays[0].height), (1920, 1080));
        assert_eq!(displays[1].x, 1920);
        assert!(!displays[1].primary);
    }

    #[test]
    fn capabilities_are_honest_until_verified() {
        let mut host = LinuxHost::new();
        let caps = host.capabilities();
        assert_eq!(caps.platform, "linux");
        assert!(!caps.behind_icons);
        assert!(!caps.multi_monitor);
        assert_eq!(caps.hardware_decode, None);
        let display = DisplayInfo {
            id: "HDMI-1".into(),
            name: "HDMI-1".into(),
            width: 1920,
            height: 1080,
            scale: 1.0,
            x: 0,
            y: 0,
            primary: true,
        };
        // Bare attach (no media) stays honestly Unsupported; real
        // attach goes through attach_media + the supervisor.
        match host.attach(&display) {
            Err(Error::Unsupported(msg)) => assert!(msg.contains("attach_media")),
            other => panic!("expected Unsupported, got {other:?}"),
        }
        // Detach with nothing attached is a clean no-op success:
        // the static wallpaper is already what is showing.
        assert!(host.detach().is_ok());
        assert!(host.restore_desktop().is_ok());
    }
}
