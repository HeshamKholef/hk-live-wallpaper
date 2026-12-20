//! Typed application settings, persisted as one JSON document in the
//! vault's `settings` table (see [`crate::Vault::load_settings`]).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// Settings-table key under which the JSON document lives.
pub const SETTINGS_KEY: &str = "app_settings";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Seconds between automatic wallpaper rotations. 0 = disabled.
    pub rotation_interval_secs: u64,
    /// Pick the next wallpaper by shuffle instead of playlist order.
    pub shuffle: bool,
    /// Renderer frame-rate cap.
    pub fps_cap: u32,
    /// Pause rendering while a fullscreen app is in front.
    /// Preference stored in M2; enforcement lands with the renderer
    /// supervisor in M3.
    pub pause_on_fullscreen: bool,
    /// Pause rendering while running on battery power.
    /// Preference stored in M2; enforcement lands in M3.
    pub pause_on_battery: bool,
    /// Playlist that rotation draws from, if one is chosen.
    pub active_playlist_id: Option<i64>,
    /// Per-display wallpaper assignment: display id (as reported by the
    /// host) -> wallpaper id. Persisted in M2; actually attaching the
    /// surface is M4 (GNOME) / M5 (Windows).
    pub display_assignments: BTreeMap<String, i64>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            rotation_interval_secs: 0,
            shuffle: false,
            fps_cap: 30,
            pause_on_fullscreen: true,
            pause_on_battery: true,
            active_playlist_id: None,
            display_assignments: BTreeMap::new(),
        }
    }
}

impl Settings {
    /// Reject values that cannot mean anything (a 0 fps cap would freeze
    /// the renderer; absurd caps are typos, not intent).
    pub fn validate(&self) -> Result<()> {
        if self.fps_cap == 0 || self.fps_cap > 1000 {
            return Err(Error::InvalidInput(format!(
                "fps_cap must be between 1 and 1000, got {}",
                self.fps_cap
            )));
        }
        Ok(())
    }
}
