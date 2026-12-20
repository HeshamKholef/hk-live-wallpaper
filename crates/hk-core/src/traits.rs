//! Platform contracts implemented by the host/renderer crates
//! (hk-host-linux, hk-host-windows, hk-renderer). hk-core defines the
//! shapes only; it contains no platform code and fakes no capability.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::settings::Settings;

/// One physical/logical display as reported by a [`WallpaperHost`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DisplayInfo {
    pub id: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    pub x: i32,
    pub y: i32,
    pub primary: bool,
}

/// What a host can actually do on this platform. `hardware_decode` must
/// stay `None` unless the host has verified a hardware decode path —
/// never advertise it speculatively.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostCapabilities {
    pub platform: String,
    pub multi_monitor: bool,
    /// True only if the wallpaper surface really renders behind the
    /// desktop icons on this platform/session.
    pub behind_icons: bool,
    pub hardware_decode: Option<String>,
    pub notes: String,
}

impl HostCapabilities {
    /// Honest "nothing verified yet" capabilities for a platform.
    pub fn unverified(platform: impl Into<String>, notes: impl Into<String>) -> Self {
        HostCapabilities {
            platform: platform.into(),
            multi_monitor: false,
            behind_icons: false,
            hardware_decode: None,
            notes: notes.into(),
        }
    }
}

/// Attaches a wallpaper surface to the desktop of one display.
pub trait WallpaperHost {
    fn capabilities(&self) -> HostCapabilities;
    fn displays(&self) -> Result<Vec<DisplayInfo>>;
    fn attach(&mut self, display: &DisplayInfo) -> Result<()>;
    /// Attach real media to a display (M3/M4 Linux, M5 Windows).
    /// Default is honestly Unsupported; hosts override when their
    /// surface actually exists. `monitor_index` is the host's
    /// monitor numbering (-1 = all monitors).
    fn attach_media(
        &mut self,
        _display: &DisplayInfo,
        _media_path: &Path,
        _monitor_index: i32,
        _settings: &Settings,
    ) -> Result<()> {
        Err(Error::Unsupported(
            "attach_media is not implemented for this host yet".to_string(),
        ))
    }
    fn detach(&mut self) -> Result<()>;
    /// Remove our surface and give the user their original desktop back.
    fn restore_desktop(&mut self) -> Result<()>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RendererState {
    Idle,
    Loading,
    Playing,
    Paused,
    Stopped,
    Error,
}

/// Point-in-time renderer status for UI/health display.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RendererHealth {
    pub state: RendererState,
    pub detail: String,
}

impl RendererHealth {
    pub fn new(state: RendererState, detail: impl Into<String>) -> Self {
        RendererHealth {
            state,
            detail: detail.into(),
        }
    }
}

/// Decodes and presents one media file (image, GIF or video).
pub trait MediaRenderer {
    fn load(&mut self, path: &Path) -> Result<()>;
    fn play(&mut self) -> Result<()>;
    fn pause(&mut self) -> Result<()>;
    fn stop(&mut self) -> Result<()>;
    fn health(&self) -> RendererHealth;
}
