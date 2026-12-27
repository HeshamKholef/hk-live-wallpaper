//! Frame-rate governor + hold policy (pure logic, platform-free).
//!
//! Architecture adopted from the M7Wall audit (2026-12-27): a small
//! governor steps the wallpaper FPS down under sustained GPU
//! pressure and back up when idle, and a hold state pauses playback
//! for fullscreen apps / battery saver. The platform crates supply
//! the signals (Windows: foreground-window + power status; Linux:
//! existing pause detection); this module only decides, so it is
//! unit-testable offline with no desktop.
//!
//! Concept reference: M7Wall `crates/daemon/src/governor.rs`
//! (MIT, © 2026 Minato Dev7) — reimplemented for hk-core, see
//! THIRD-PARTY-NOTICES.md.

use std::time::{Duration, Instant};

/// Why playback is held (paused) right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldReason {
    Fullscreen,
    BatterySaver,
}

/// Steps FPS down under GPU pressure; tracks fullscreen/battery hold.
#[derive(Debug)]
pub struct Governor {
    /// Multiplier on the configured FPS cap (1.0 = full rate).
    scale: f32,
    stressed_streak: u32,
    last_change: Option<Instant>,
    grace_until: Option<Instant>,
    pub fullscreen: bool,
    pub battery_saver: bool,
}

/// Consecutive stressed samples before stepping down (avoid reacting
/// to a single spike, e.g. a game alt-tab).
const STRESS_STREAK_TO_STEP_DOWN: u32 = 3;
/// GPU busy % at/above which a sample counts as stressed.
const STRESS_GPU_BUSY: f32 = 85.0;
/// Minimum time between scale changes.
const MIN_CHANGE_INTERVAL: Duration = Duration::from_secs(4);
/// After a hold ends, ignore stress this long (teardown spikes).
const RESUME_GRACE: Duration = Duration::from_secs(4);
/// Lowest scale: 30 fps cap → 7.5 fps floor, still visibly alive.
const MIN_SCALE: f32 = 0.25;

impl Default for Governor {
    fn default() -> Self {
        Self::new()
    }
}

impl Governor {
    pub fn new() -> Self {
        Self {
            scale: 1.0,
            stressed_streak: 0,
            last_change: None,
            grace_until: None,
            fullscreen: false,
            battery_saver: false,
        }
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// Effective FPS for a configured cap.
    pub fn effective_fps(&self, cap: f32) -> f32 {
        (cap * self.scale).max(1.0)
    }

    /// Feed one sample. `gpu_busy` is 0..=100 when the platform can
    /// measure it, `None` when it cannot (then only frame cost talks).
    /// `frame_cost` vs `frame_period` catches CPU-bound rendering.
    pub fn sample(
        &mut self,
        now: Instant,
        gpu_busy: Option<f32>,
        frame_cost: Duration,
        frame_period: Duration,
    ) {
        if self.grace_until.is_some_and(|until| now < until) {
            self.stressed_streak = 0;
            return;
        }
        let stressed = gpu_busy.is_some_and(|g| g >= STRESS_GPU_BUSY) || frame_cost > frame_period;
        let idle = gpu_busy.is_none_or(|g| g < 25.0) && frame_cost < frame_period;
        let can_change = self
            .last_change
            .is_none_or(|t| now.duration_since(t) >= MIN_CHANGE_INTERVAL);
        if stressed {
            self.stressed_streak += 1;
            if self.stressed_streak >= STRESS_STREAK_TO_STEP_DOWN
                && can_change
                && self.scale > MIN_SCALE
            {
                self.scale = (self.scale / 2.0).max(MIN_SCALE);
                self.last_change = Some(now);
                self.stressed_streak = 0;
            }
        } else {
            self.stressed_streak = 0;
            if idle && can_change && self.scale < 1.0 {
                self.scale = (self.scale * 2.0).min(1.0);
                self.last_change = Some(now);
            }
        }
    }

    /// Update hold signals; returns the active hold, if any.
    /// Fullscreen wins over battery. Ending a hold arms the resume
    /// grace window and restores full scale.
    pub fn update_hold(
        &mut self,
        now: Instant,
        pause_on_fullscreen: bool,
        fullscreen_app: bool,
        pause_on_battery: bool,
        battery_saver: bool,
    ) -> Option<HoldReason> {
        let was_held = self.fullscreen || self.battery_saver;
        self.fullscreen = pause_on_fullscreen && fullscreen_app;
        self.battery_saver = pause_on_battery && battery_saver;
        let held = self.fullscreen || self.battery_saver;
        if was_held && !held {
            self.scale = 1.0;
            self.stressed_streak = 0;
            self.grace_until = Some(now + RESUME_GRACE);
        }
        if self.fullscreen {
            Some(HoldReason::Fullscreen)
        } else if self.battery_saver {
            Some(HoldReason::BatterySaver)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t0() -> Instant {
        Instant::now()
    }

    #[test]
    fn single_spike_does_not_throttle() {
        let mut g = Governor::new();
        let now = t0();
        g.sample(
            now,
            Some(99.0),
            Duration::from_millis(50),
            Duration::from_millis(33),
        );
        assert_eq!(g.scale(), 1.0);
    }

    #[test]
    fn sustained_stress_steps_down_to_floor() {
        let mut g = Governor::new();
        let mut now = t0();
        for _ in 0..30 {
            now += Duration::from_secs(5);
            g.sample(
                now,
                Some(95.0),
                Duration::from_millis(50),
                Duration::from_millis(33),
            );
        }
        assert_eq!(g.scale(), MIN_SCALE);
        assert_eq!(g.effective_fps(30.0), 7.5);
    }

    #[test]
    fn idle_recovers_to_full() {
        let mut g = Governor::new();
        let mut now = t0();
        for _ in 0..10 {
            now += Duration::from_secs(5);
            g.sample(
                now,
                Some(95.0),
                Duration::from_millis(50),
                Duration::from_millis(33),
            );
        }
        assert!(g.scale() < 1.0);
        for _ in 0..10 {
            now += Duration::from_secs(5);
            g.sample(
                now,
                Some(5.0),
                Duration::from_millis(5),
                Duration::from_millis(33),
            );
        }
        assert_eq!(g.scale(), 1.0);
    }

    #[test]
    fn hold_fullscreen_wins_and_resume_arms_grace() {
        let mut g = Governor::new();
        let now = t0();
        assert_eq!(
            g.update_hold(now, true, true, true, true),
            Some(HoldReason::Fullscreen)
        );
        // Settings off = never held, even if signals are true.
        assert_eq!(g.update_hold(now, false, true, false, true), None);
        // Stress inside grace window is ignored.
        g.sample(
            now + Duration::from_secs(1),
            Some(99.0),
            Duration::from_millis(99),
            Duration::from_millis(33),
        );
        g.sample(
            now + Duration::from_secs(1),
            Some(99.0),
            Duration::from_millis(99),
            Duration::from_millis(33),
        );
        g.sample(
            now + Duration::from_secs(1),
            Some(99.0),
            Duration::from_millis(99),
            Duration::from_millis(33),
        );
        assert_eq!(g.scale(), 1.0);
    }

    #[test]
    fn battery_hold_only_when_enabled() {
        let mut g = Governor::new();
        let now = t0();
        assert_eq!(
            g.update_hold(now, true, false, true, true),
            Some(HoldReason::BatterySaver)
        );
        assert_eq!(g.update_hold(now, true, false, false, true), None);
    }
}
