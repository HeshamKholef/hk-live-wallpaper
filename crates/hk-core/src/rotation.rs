//! Pure rotation timing logic. The caller supplies "now" (unix seconds);
//! this type never reads the clock itself, so it is fully testable.

use serde::{Deserialize, Serialize};

/// Decides when the wallpaper should rotate to the next item.
/// `interval_secs == 0` disables rotation entirely.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RotationTimer {
    pub interval_secs: u64,
    pub last_switch_unix: i64,
}

impl RotationTimer {
    pub fn new(interval_secs: u64, last_switch_unix: i64) -> Self {
        RotationTimer {
            interval_secs,
            last_switch_unix,
        }
    }

    /// A timer that starts counting from `now`.
    pub fn starting_now(interval_secs: u64, now_unix: i64) -> Self {
        Self::new(interval_secs, now_unix)
    }

    pub fn is_enabled(&self) -> bool {
        self.interval_secs > 0
    }

    /// True when rotation is enabled and at least `interval_secs` have
    /// elapsed since the last switch. A clock that moved backwards
    /// (`now < last_switch_unix`) is never "due".
    pub fn due(&self, now_unix: i64) -> bool {
        if !self.is_enabled() {
            return false;
        }
        let elapsed = now_unix.saturating_sub(self.last_switch_unix);
        elapsed >= 0 && (elapsed as u64) >= self.interval_secs
    }

    /// Record that a switch just happened; the next interval counts
    /// from `now_unix`.
    pub fn mark_switched(&mut self, now_unix: i64) {
        self.last_switch_unix = now_unix;
    }

    /// Seconds until the next switch is due: `None` when disabled,
    /// `Some(0)` when already due.
    pub fn remaining_secs(&self, now_unix: i64) -> Option<u64> {
        if !self.is_enabled() {
            return None;
        }
        if self.due(now_unix) {
            return Some(0);
        }
        let elapsed = now_unix.saturating_sub(self.last_switch_unix).max(0) as u64;
        Some(self.interval_secs.saturating_sub(elapsed))
    }
}

impl Default for RotationTimer {
    fn default() -> Self {
        RotationTimer::new(0, 0)
    }
}
