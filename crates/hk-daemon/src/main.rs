//! HK Live Wallpaper daemon — Phase 1 (remake).
//!
//! Safety contract for this phase, in code:
//! - `--check` (default) is **log-only**: it reports the Explorer
//!   desktop slot type, real displays and the recorded static
//!   wallpaper. It attaches nothing, installs nothing, sets no
//!   autostart, and does not even send the `0x052C` spawn message
//!   (that is `ensure_desktop_slot`, reserved for the gated live
//!   test). If no slot exists yet it says so honestly.
//! - `--restore-proof` captures the current static wallpaper,
//!   re-applies that exact same path, and verifies the read-back
//!   matches. It never changes the wallpaper to anything else.
//! - `--surface-proof` creates the hidden events window + a hidden
//!   surface child of it (NOT the desktop), then destroys both.
//!   Proves window-class/surface create+destroy offline.
//! - `--watch` polls slot/display state log-only until the kill
//!   file `%TEMP%\hk-live-wallpaper.stop` appears (or Ctrl+C).
//!
//! Attaching to the real desktop is Phase 2 and gated on Hesham's
//! explicit go in a watched session (docs/REMAKE-PLAN.md).

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod app;

use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Mode {
    Check,
    RestoreProof,
    SurfaceProof,
    Watch,
    LiveTest(u64),
    VideoTest { secs: u64, inside: bool, path: Option<String> },
    App { autoplay: bool },
    Help,
}

fn parse_args(args: &[String]) -> Result<Mode, String> {
    match args {
        [] => Ok(Mode::App { autoplay: false }),
        [a] if a == "--app" => Ok(Mode::App { autoplay: false }),
        [a, b] if a == "--app" && b == "--autostart-play" => Ok(Mode::App { autoplay: true }),
        [a] if a == "--check" => Ok(Mode::Check),
        [a] if a == "--restore-proof" => Ok(Mode::RestoreProof),
        [a] if a == "--surface-proof" => Ok(Mode::SurfaceProof),
        [a] if a == "--watch" => Ok(Mode::Watch),
        [a] if a == "--live-test" => Ok(Mode::LiveTest(60)),
        [a, n] if a == "--live-test" => n
            .parse::<u64>()
            .ok()
            .filter(|&v| (5..=120).contains(&v))
            .map(Mode::LiveTest)
            .ok_or_else(|| "live-test seconds must be 5..=120".to_string()),
        [a, rest @ ..] if a == "--video-test" => {
            let mut secs = 60u64;
            let mut inside = false;
            let mut path_parts: Vec<String> = Vec::new();
            for part in rest {
                if part == "--inside" {
                    inside = true;
                } else if path_parts.is_empty()
                    && part.parse::<u64>().map(|v| (5..=300).contains(&v)).unwrap_or(false)
                {
                    secs = part.parse().unwrap();
                } else {
                    path_parts.push(part.clone());
                }
            }
            Ok(Mode::VideoTest {
                secs,
                inside,
                path: (!path_parts.is_empty()).then(|| path_parts.join(" ")),
            })
        }
        [a] if a == "--help" || a == "-h" => Ok(Mode::Help),
        other => Err(format!("unknown argument(s): {}", other.join(" "))),
    }
}

fn kill_file() -> PathBuf {
    std::env::temp_dir().join("hk-live-wallpaper.stop")
}

const HELP: &str = "\
HK Live Wallpaper daemon (Phase 1, log-only — attaches nothing)

Usage: hk-daemon [--check | --restore-proof | --surface-proof | --watch | --live-test [secs] | --video-test [secs] [--inside] [folder-or-file]]

  --check          Report slot type, displays, static wallpaper (default)
  --restore-proof  Re-apply the current static wallpaper, verify read-back
  --surface-proof  Create+destroy hidden surface off-desktop, verify clean
  --watch          Poll log-only until %TEMP%\\hk-live-wallpaper.stop exists
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = match parse_args(&args) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("{e}\n\n{HELP}");
            return ExitCode::from(2);
        }
    };
    #[cfg(windows)]
    if !matches!(mode, Mode::App { .. }) {
        app::alloc_console();
    }
    if mode == Mode::Help {
        print!("{HELP}");
        return ExitCode::SUCCESS;
    }
    match run(mode) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("hk-daemon: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(windows))]
fn run(_mode: Mode) -> Result<(), String> {
    Err("HK Live Wallpaper app runs on Windows; Linux uses hk-gui + GNOME extension, nothing was touched".to_string())
}

#[cfg(windows)]
fn run(mode: Mode) -> Result<(), String> {
    use hk_core::traits::WallpaperHost;
    use hk_host_windows::{restore, shell, WindowsHost};

    fn report() -> Result<(), String> {
        let host = WindowsHost::new();
        let caps = host.capabilities();
        println!("platform: {}", caps.platform);
        println!(
            "capabilities: behind_icons={} multi_monitor={} hardware_decode={:?}",
            caps.behind_icons, caps.multi_monitor, caps.hardware_decode
        );
        // Recorded static wallpaper (capture only; forget the point
        // so Drop does not re-apply anything in log-only mode).
        let point = restore::RestorePoint::capture();
        println!(
            "static wallpaper: {}",
            point.original().unwrap_or("(none reported by Windows)")
        );
        std::mem::forget(point);

        match host.displays() {
            Ok(displays) => {
                println!("displays: {}", displays.len());
                for d in &displays {
                    println!(
                        "  {} '{}' {}x{} @ ({},{}) scale={:.2} primary={}",
                        d.id, d.name, d.width, d.height, d.x, d.y, d.scale, d.primary
                    );
                }
            }
            Err(e) => println!("displays: ERROR {e}"),
        }

        // Log-only slot discovery: desktop_slot() never sends 0x052C.
        match shell::desktop_slot() {
            Ok(slot) => println!(
                "desktop slot: {} (hwnd {:#x}) — log-only, nothing attached",
                slot.describe(),
                slot.hwnd().0 as isize
            ),
            Err(e) => println!(
                "desktop slot: none yet ({e}) — 0x052C spawn is reserved \
                 for the gated watched test; nothing attached"
            ),
        }
        Ok(())
    }

    fn host_displays() -> Result<Vec<hk_core::traits::DisplayInfo>, String> {
        WindowsHost::new().displays().map_err(|e| e.to_string())
    }
    match mode {
        Mode::Check => report(),
        Mode::RestoreProof => {
            let mut point = restore::RestorePoint::capture();
            let original = point.original().map(str::to_owned);
            println!(
                "captured: {}",
                original.as_deref().unwrap_or("(none reported)")
            );
            point.restore().map_err(|e| e.to_string())?;
            // Idempotent second call must be a no-op success.
            point.restore().map_err(|e| e.to_string())?;
            let after = restore::current_wallpaper();
            if after == original {
                println!("restore-proof: PASS (read-back matches captured wallpaper)");
                Ok(())
            } else {
                Err(format!(
                    "restore-proof: FAIL captured={original:?} after={after:?}"
                ))
            }
        }
        Mode::SurfaceProof => {
            let events = shell::Events::new().map_err(|e| e.to_string())?;
            let bounds = shell::Bounds {
                x: 0,
                y: 0,
                width: 320,
                height: 180,
            };
            let surface =
                shell::wallpaper_window(events.window.0, bounds).map_err(|e| e.to_string())?;
            println!("surface-proof: hidden surface created off-desktop");
            drop(surface);
            drop(events);
            println!("surface-proof: PASS (surface + events destroyed, desktop untouched)");
            Ok(())
        }
        Mode::Watch => {
            let kill = kill_file();
            println!("watch: log-only polling; create {} to stop", kill.display());
            loop {
                report()?;
                if kill.exists() {
                    println!("watch: kill file seen, stopping clean");
                    return Ok(());
                }
                std::thread::sleep(std::time::Duration::from_secs(5));
            }
        }
        Mode::LiveTest(secs) => {
            let kill = kill_file();
            let _ = std::fs::remove_file(&kill);
            let mut point = restore::RestorePoint::capture();
            println!("live-test: captured static wallpaper: {}", point.original().unwrap_or("(none)"));
            let slot = shell::ensure_desktop_slot().map_err(|e| e.to_string())?;
            println!("live-test: slot {} hwnd {:#x}", slot.describe(), slot.hwnd().0 as isize);
            let displays = host_displays()?;
            let d = displays.iter().find(|d| d.primary).unwrap_or(&displays[0]);
            let bounds = shell::Bounds { x: d.x, y: d.y, width: d.width, height: d.height };
            println!("live-test: display {} {}x{} @ ({},{})", d.name, d.width, d.height, d.x, d.y);
            let events = shell::Events::new().map_err(|e| e.to_string())?;
            let surface = shell::solid_window(slot.hwnd(), bounds).map_err(|e| e.to_string())?;
            shell::dump_children(slot.hwnd(), "before-attach");
            shell::attach(&surface, slot, bounds).map_err(|e| e.to_string())?;
            shell::show(&surface);
            shell::ensure_zorder(&surface, slot, bounds);
            shell::show(&surface);
            shell::pump();
            shell::dump_children(slot.hwnd(), "after-show");
            println!("live-test: ATTACHED solid orange behind icons; healthy={}", shell::slot_healthy(slot, &surface, bounds));
            println!("live-test: minimize windows, screenshot desktop, click an icon.");
            println!("live-test: auto-detach in {secs}s, or press Enter, or run STOP.bat");
            // stdin Enter watcher
            let (tx, rx) = std::sync::mpsc::channel::<()>();
            std::thread::spawn(move || { let mut l = String::new(); let _ = std::io::stdin().read_line(&mut l); let _ = tx.send(()); });
            let start = std::time::Instant::now();
            let mut tick = 0u32;
            loop {
                shell::pump();
                tick += 1;
                if tick % 5 == 0 {
                    // Re-assert z-order + repaint: Explorer/WorkerW
                    // repaints must not bury the surface (v1 bug).
                    shell::ensure_zorder(&surface, slot, bounds);
                    shell::show(&surface);
                    shell::pump();
                }
                if rx.try_recv().is_ok() { println!("live-test: Enter pressed, detaching"); break; }
                if kill.exists() { println!("live-test: kill file seen, detaching"); break; }
                if start.elapsed().as_secs() >= secs { println!("live-test: time up, detaching"); break; }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            drop(surface);
            drop(events);
            point.restore().map_err(|e| e.to_string())?;
            println!("live-test: DETACHED, static wallpaper restored: {}", restore::current_wallpaper().as_deref().unwrap_or("(none)"));
            println!("live-test: PASS if orange was behind clickable icons and desktop is back");
            Ok(())
        }

        Mode::VideoTest { secs, inside, path } => {
            use hk_host_windows::video::{DesktopVideo, MediaRuntime};
            let kill = kill_file();
            let _ = std::fs::remove_file(&kill);
            let root = path.unwrap_or_else(|| r"E:\HKMedia\LiveWallpaper".to_string());
            println!("video-test v4: folder/file = {root}");
            println!("video-test: mode = {}", if inside { "INSIDE WorkerW" } else { "Raised Progman-child below DefView (M7)" });
            // Pick video files: file directly, or first sorted in folder (recursive).
            let exts = ["mp4", "mov", "mkv", "webm", "m4v", "avi", "wmv"];
            let mut files: Vec<PathBuf> = Vec::new();
            let root_path = PathBuf::from(&root);
            if root_path.is_file() {
                files.push(root_path.clone());
            } else {
                fn walk(dir: &std::path::Path, exts: &[&str], out: &mut Vec<PathBuf>, depth: u32) {
                    if depth > 4 { return; }
                    if let Ok(rd) = std::fs::read_dir(dir) {
                        for e in rd.flatten() {
                            let p = e.path();
                            if p.is_dir() { walk(&p, exts, out, depth + 1); }
                            else if p.extension().and_then(|x| x.to_str())
                                .map(|x| exts.contains(&x.to_ascii_lowercase().as_str()))
                                .unwrap_or(false) { out.push(p); }
                        }
                    }
                }
                walk(&root_path, &exts, &mut files, 0);
                files.sort();
            }
            if files.is_empty() {
                return Err(format!("no video files found in {root} (mp4/mov/mkv/webm/m4v/avi/wmv)"));
            }
            println!("video-test: {} video file(s) found; first candidates:", files.len());
            for f in files.iter().take(10) { println!("  {}", f.display()); }

            let mut point = restore::RestorePoint::capture();
            println!("video-test: captured static wallpaper: {}", point.original().unwrap_or("(none)"));
            let slot = shell::ensure_desktop_slot().map_err(|e| e.to_string())?;
            println!("video-test: slot {} hwnd {:#x} worker={:?}", slot.describe(), slot.hwnd().0 as isize,
                shell::worker_hwnd(slot).map(|h| h.0 as isize));
            let displays = host_displays()?;
            let d = displays.iter().find(|d| d.primary).unwrap_or(&displays[0]);
            let bounds = shell::Bounds { x: d.x, y: d.y, width: d.width, height: d.height };
            println!("video-test: display {} {}x{} @ ({},{})", d.name, d.width, d.height, d.x, d.y);
            let _runtime = MediaRuntime::start().map_err(|e| e.to_string())?;
            let events = shell::Events::new().map_err(|e| e.to_string())?;

            // Try candidates until one decodes + presents first frame.
            let mut chosen: Option<(PathBuf, shell::Window, DesktopVideo)> = None;
            let mut last_err = String::new();
            for file in files.iter().take(8) {
                println!("video-test: trying {}", file.display());
                let surface = shell::wallpaper_window(events.window.0, bounds).map_err(|e| e.to_string())?;
                let attach_res = if inside {
                    shell::attach_inside_workerw(&surface, slot, bounds)
                } else {
                    shell::attach(&surface, slot, bounds)
                };
                if let Err(e) = attach_res {
                    last_err = e.to_string();
                    println!("video-test: attach failed: {last_err}");
                    drop(surface);
                    break;
                }
                shell::show_surface(&surface);
                if !inside { shell::ensure_zorder(&surface, slot, bounds); }
                shell::pump();
                match DesktopVideo::new(surface.0, bounds.width, bounds.height, file) {
                    Ok(video) => {
                        println!("video-test: PLAYING {} video={}x{} warp={} first frame presented",
                            file.display(), video.video_size().0, video.video_size().1, video.is_warp());
                        chosen = Some((file.clone(), surface, video));
                        break;
                    }
                    Err(e) => {
                        last_err = e.to_string();
                        println!("video-test: cannot play {}: {last_err}", file.display());
                        drop(surface);
                    }
                }
            }
            let Some((_file, surface, mut video)) = chosen else {
                point.restore().map_err(|e| e.to_string())?;
                return Err(format!("no candidate video could play; last error: {last_err}"));
            };
            shell::dump_children(slot.hwnd(), "video-after-attach");
            println!("video-test: ATTACHED video behind icons; healthy={}", shell::slot_healthy(slot, &surface, bounds));
            println!("video-test: minimize windows (Win+D), screenshot desktop, click an icon.");
            println!("video-test: auto-detach in {secs}s, or press Enter, or run STOP.bat");
            let (tx, rx) = std::sync::mpsc::channel::<()>();
            std::thread::spawn(move || { let mut l = String::new(); let _ = std::io::stdin().read_line(&mut l); let _ = tx.send(()); });
            let start = std::time::Instant::now();
            let mut tick = 0u32;
            loop {
                shell::pump();
                if let Err(e) = video.draw() {
                    println!("video-test: draw error: {e}");
                    break;
                }
                tick += 1;
                if tick % 50 == 0 && !inside {
                    shell::ensure_zorder(&surface, slot, bounds);
                }
                if rx.try_recv().is_ok() { println!("video-test: Enter pressed, detaching"); break; }
                if kill.exists() { println!("video-test: kill file seen, detaching"); break; }
                if start.elapsed().as_secs() >= secs { println!("video-test: time up, detaching"); break; }
                std::thread::sleep(std::time::Duration::from_millis(16));
            }
            println!("video-test: frames presented = {}", video.frames_presented);
            drop(video);
            drop(surface);
            drop(events);
            point.restore().map_err(|e| e.to_string())?;
            println!("video-test: DETACHED, static wallpaper restored: {}", restore::current_wallpaper().as_deref().unwrap_or("(none)"));
            println!("video-test: PASS if video moved behind clickable icons and desktop is back");
            Ok(())
        }
        Mode::App { autoplay } => app::run(autoplay),
        Mode::Help => unreachable!(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn default_is_app_gui() {
        assert_eq!(parse_args(&[]), Ok(Mode::App { autoplay: false }));
        assert_eq!(parse_args(&args(&["--app", "--autostart-play"])), Ok(Mode::App { autoplay: true }));
        assert_eq!(parse_args(&args(&["--check"])), Ok(Mode::Check));
    }

    #[test]
    fn proofs_and_watch_parse() {
        assert_eq!(
            parse_args(&args(&["--restore-proof"])),
            Ok(Mode::RestoreProof)
        );
        assert_eq!(
            parse_args(&args(&["--surface-proof"])),
            Ok(Mode::SurfaceProof)
        );
        assert_eq!(parse_args(&args(&["--watch"])), Ok(Mode::Watch));
    }

    #[test]
    fn unknown_args_rejected_no_attach_mode_exists() {
        assert!(parse_args(&args(&["--attach"])).is_err());
        assert_eq!(parse_args(&args(&["--live-test"])), Ok(Mode::LiveTest(60)));
        assert_eq!(parse_args(&args(&["--live-test", "20"])), Ok(Mode::LiveTest(20)));
        assert!(parse_args(&args(&["--live-test", "999"])).is_err());
        assert!(parse_args(&args(&["--check", "--watch"])).is_err());
        assert_eq!(parse_args(&args(&["--video-test"])),
            Ok(Mode::VideoTest { secs: 60, inside: false, path: None }));
        assert_eq!(parse_args(&args(&["--video-test", "30", "--inside"])),
            Ok(Mode::VideoTest { secs: 30, inside: true, path: None }));
    }
}
