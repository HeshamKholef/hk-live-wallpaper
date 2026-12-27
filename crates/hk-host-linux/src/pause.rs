//! Pause policy (fullscreen / battery) and battery detection (M3).
//!
//! Policy is pure logic; battery state is read from sysfs
//! (`/sys/class/power_supply/BAT*/status`) so it works without a
//! UPower dependency and is testable against a fake sysfs tree.
//! A desktop with no battery reports `false` — never a guess.

use std::fs;
use std::path::Path;

use hk_core::Settings;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseReason {
    Fullscreen,
    Battery,
    /// User pressed Pause (GUI/CLI); wins over the automatic
    /// policy until the user resumes.
    Manual,
}

impl PauseReason {
    pub fn label(self) -> &'static str {
        match self {
            PauseReason::Fullscreen => "fullscreen app in front",
            PauseReason::Battery => "on battery power",
            PauseReason::Manual => "paused by you",
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct PausePolicy {
    pub pause_on_fullscreen: bool,
    pub pause_on_battery: bool,
}

impl PausePolicy {
    pub fn from_settings(settings: &Settings) -> Self {
        PausePolicy {
            pause_on_fullscreen: settings.pause_on_fullscreen,
            pause_on_battery: settings.pause_on_battery,
        }
    }

    /// Why playback should be paused right now, if at all.
    /// Fullscreen wins over battery when both apply.
    pub fn evaluate(&self, fullscreen: bool, on_battery: bool) -> Option<PauseReason> {
        if self.pause_on_fullscreen && fullscreen {
            return Some(PauseReason::Fullscreen);
        }
        if self.pause_on_battery && on_battery {
            return Some(PauseReason::Battery);
        }
        None
    }
}

/// True when any battery under `root` reports `Discharging`.
/// Missing/unreadable sysfs (desktop, container) is `false`.
pub fn on_battery_from_sysfs(root: &Path) -> bool {
    let Ok(entries) = fs::read_dir(root) else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("BAT") {
            continue;
        }
        if let Ok(status) = fs::read_to_string(entry.path().join("status")) {
            if status.trim() == "Discharging" {
                return true;
            }
        }
    }
    false
}

pub fn on_battery() -> bool {
    on_battery_from_sysfs(Path::new("/sys/class/power_supply"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_sysfs(tag: &str, batteries: &[(&str, &str)]) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("hk-battery-test-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        for (name, status) in batteries {
            let dir = root.join(name);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("status"), status).unwrap();
        }
        root
    }

    #[test]
    fn policy_matrix() {
        let both = PausePolicy {
            pause_on_fullscreen: true,
            pause_on_battery: true,
        };
        assert_eq!(both.evaluate(false, false), None);
        assert_eq!(both.evaluate(true, false), Some(PauseReason::Fullscreen));
        assert_eq!(both.evaluate(false, true), Some(PauseReason::Battery));
        assert_eq!(both.evaluate(true, true), Some(PauseReason::Fullscreen));

        let off = PausePolicy::default();
        assert_eq!(off.evaluate(true, true), None);
    }

    #[test]
    fn battery_sysfs() {
        let root = temp_sysfs("discharging", &[("BAT0", "Discharging\n"), ("AC", "1")]);
        assert!(on_battery_from_sysfs(&root));
        let _ = fs::remove_dir_all(&root);

        let root = temp_sysfs("charging", &[("BAT0", "Charging\n")]);
        assert!(!on_battery_from_sysfs(&root));
        let _ = fs::remove_dir_all(&root);

        // Desktop: no battery entries at all.
        let root = temp_sysfs("desktop", &[("AC", "1")]);
        assert!(!on_battery_from_sysfs(&root));
        let _ = fs::remove_dir_all(&root);

        assert!(!on_battery_from_sysfs(Path::new("/nonexistent-hk-path")));
    }
}
