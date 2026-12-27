//! Background daemon ownership (watched-test defect 2, 2026-12-20).
//!
//! The supervisor used to live inside the GUI process, so closing
//! the GUI window (X) killed the wallpaper. Now `hk-gui --daemon`
//! is a detached process that owns the [`Supervisor`] (breaker +
//! pause + rotation included); the GUI is only a client speaking
//! newline-JSON over a Unix socket in `$XDG_RUNTIME_DIR`.
//!
//! - Apply spawns the daemon if needed (single-instance: the socket
//!   bind is the lock; a second daemon exits quietly).
//! - Closing the GUI changes nothing; reopening reconnects and
//!   shows the daemon's true playback state + queued events.
//! - Stop stops the wallpaper, removes the persisted assignment
//!   and autostart entry, and the daemon exits.
//! - On Apply the assignment is persisted and an XDG autostart
//!   entry (`hk-gui --daemon --restore`) is written, so login /
//!   reboot restores the wallpaper (with retries while the shell
//!   extension comes up).

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use hk_core::{DisplayInfo, Error, Result, Settings};
use serde::{Deserialize, Serialize};

use crate::autostart;
use crate::extension_client::ExtensionClient;
use crate::library;
use crate::supervisor::{Supervisor, SupervisorEvent};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
enum Request {
    ApplySingle {
        media: PathBuf,
        display: DisplayInfo,
        monitor_index: i32,
        settings: Settings,
    },
    ApplyPlaylist {
        items: Vec<PathBuf>,
        display: DisplayInfo,
        monitor_index: i32,
        settings: Settings,
    },
    Stop,
    Status,
    /// Advance the applied playlist / shared-library folder.
    Next,
    /// Manual pause/resume (wins over fullscreen/battery policy).
    Pause {
        paused: bool,
    },
    /// Push new settings to the running supervisor (pause policy
    /// toggles take effect without re-applying).
    UpdateSettings {
        settings: Settings,
    },
}

/// Persisted assignment for login restore.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Assignment {
    items: Vec<PathBuf>,
    display: DisplayInfo,
    monitor_index: i32,
    settings: Settings,
}

pub fn runtime_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("XDG_RUNTIME_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir).join("hk-live-wallpaper");
        }
    }
    PathBuf::from(format!("/tmp/hk-live-wallpaper-{}", uid()))
}

fn uid() -> u32 {
    // Avoid a libc dependency for one number: /proc/self is owned
    // by our uid.
    use std::os::unix::fs::MetadataExt;
    fs::metadata("/proc/self").map(|m| m.uid()).unwrap_or(0)
}

pub fn socket_path() -> PathBuf {
    runtime_dir().join("daemon.sock")
}

fn data_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("XDG_DATA_HOME") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir).join("hk-live-wallpaper");
        }
    }
    home_dir().join(".local/share/hk-live-wallpaper")
}

fn home_dir() -> PathBuf {
    std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/tmp"))
}

fn assignment_path() -> PathBuf {
    data_dir().join("assignment.json")
}

fn persist_assignment(assignment: &Assignment) {
    let path = assignment_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    match serde_json::to_string_pretty(assignment) {
        Ok(json) => {
            if let Err(e) = fs::write(&path, json) {
                eprintln!("hk-daemon: could not persist assignment: {e}");
            }
        }
        Err(e) => eprintln!("hk-daemon: assignment serialize failed: {e}"),
    }
    write_autostart();
}

fn write_autostart() {
    // Respect an explicit opt-out (Settings -> autostart off):
    // Apply must not silently recreate an entry the user removed.
    match library::load_config() {
        Ok(config) if config.autostart == Some(false) => return,
        Ok(_) => {}
        Err(e) => eprintln!("hk-daemon: config unreadable, autostart left as-is: {e}"),
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    if let Err(e) = autostart::enable(&exe) {
        eprintln!("hk-daemon: could not write autostart entry: {e}");
    }
}

fn clear_persisted() {
    let _ = fs::remove_file(assignment_path());
    let _ = autostart::disable();
}

fn load_assignment() -> Option<Assignment> {
    let text = fs::read_to_string(assignment_path()).ok()?;
    serde_json::from_str(&text).ok()
}

/// One request/response round-trip to a running daemon.
pub fn request(payload: serde_json::Value) -> Result<serde_json::Value> {
    let path = socket_path();
    let mut stream = UnixStream::connect(&path).map_err(|e| {
        Error::Unsupported(format!(
            "HK daemon not reachable at {}: {e}",
            path.display()
        ))
    })?;
    stream.set_read_timeout(Some(Duration::from_secs(30))).ok();
    writeln!(stream, "{payload}")
        .map_err(|e| Error::Unsupported(format!("daemon write failed: {e}")))?;
    let mut line = String::new();
    BufReader::new(&stream)
        .read_line(&mut line)
        .map_err(|e| Error::Unsupported(format!("daemon read failed: {e}")))?;
    if line.trim().is_empty() {
        return Err(Error::Unsupported(
            "daemon closed the connection without replying".to_string(),
        ));
    }
    serde_json::from_str(&line)
        .map_err(|e| Error::Unsupported(format!("daemon reply was not JSON: {e}")))
}

pub fn daemon_running() -> bool {
    socket_path().exists()
        && request(serde_json::json!({"cmd": "status"}))
            .map(|r| r.get("ok").and_then(|v| v.as_bool()).unwrap_or(false))
            .unwrap_or(false)
}

/// Spawn `hk-gui --daemon` detached if no daemon answers.
/// Single-instance is enforced daemon-side by the socket bind, so
/// racing spawns are harmless (the loser exits).
pub fn ensure_daemon() -> Result<()> {
    if daemon_running() {
        return Ok(());
    }
    let exe = std::env::current_exe()
        .map_err(|e| Error::Unsupported(format!("cannot find own executable: {e}")))?;
    let dir = runtime_dir();
    let _ = fs::create_dir_all(&dir);
    let log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("daemon.log"))
        .ok();
    let (out, err) = match log {
        Some(file) => match file.try_clone() {
            Ok(clone) => (Stdio::from(file), Stdio::from(clone)),
            Err(_) => (Stdio::null(), Stdio::null()),
        },
        None => (Stdio::null(), Stdio::null()),
    };
    // setsid detaches from the GUI's session so closing the GUI
    // (or its terminal) can never SIGHUP the wallpaper.
    let spawned = Command::new("setsid")
        .arg(&exe)
        .arg("--daemon")
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err)
        .spawn()
        .or_else(|_| {
            Command::new(&exe)
                .arg("--daemon")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
        });
    spawned.map_err(|e| Error::Unsupported(format!("could not spawn HK daemon: {e}")))?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if daemon_running() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(Error::Unsupported(
        "HK daemon did not come up within 5s (see daemon.log in the runtime dir)".to_string(),
    ))
}

fn event_json(event: &SupervisorEvent) -> serde_json::Value {
    match event {
        SupervisorEvent::Playing { media, decode_path } => serde_json::json!({
            "label": format!("Playback: playing {} (decode: {decode_path})",
                media.file_name().unwrap_or_default().to_string_lossy()),
            "toast": null, "is_error": false,
        }),
        SupervisorEvent::Paused { reason } => serde_json::json!({
            "label": format!("Playback: paused ({reason})"),
            "toast": format!("Wallpaper paused: {reason}"), "is_error": false,
        }),
        SupervisorEvent::Resumed => serde_json::json!({
            "label": "Playback: playing", "toast": null, "is_error": false,
        }),
        SupervisorEvent::Rotated { media } => serde_json::json!({
            "label": format!("Playback: rotated to {}",
                media.file_name().unwrap_or_default().to_string_lossy()),
            "toast": null, "is_error": false,
        }),
        SupervisorEvent::RendererDied {
            reason,
            restart_in_secs,
        } => serde_json::json!({
            "label": "Playback: renderer died, restarting…",
            "toast": format!("Renderer died ({reason}); restarting in \
                {restart_in_secs}s (crash-loop breaker armed)"),
            "is_error": true,
        }),
        SupervisorEvent::BreakerTripped { reason } => serde_json::json!({
            "label": "Playback: stopped (crash-loop breaker)",
            "toast": format!("Renderer kept crashing; breaker tripped and \
                static wallpaper restored. {reason}"),
            "is_error": true,
        }),
        SupervisorEvent::Error(message) => serde_json::json!({
            "label": null, "toast": message, "is_error": true,
        }),
    }
}

fn status_json(supervisor: &Supervisor, events: &[SupervisorEvent]) -> serde_json::Value {
    let label = if supervisor.is_active() {
        let name = supervisor
            .current_media()
            .map(|media| {
                media
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            })
            .unwrap_or_default();
        match supervisor.paused_reason() {
            Some(reason) => format!("Playback: paused ({}) {name}", reason.label()),
            None if name.is_empty() => "Playback: playing".to_string(),
            None => format!("Playback: playing {name}"),
        }
    } else {
        "Playback: stopped".to_string()
    };
    serde_json::json!({
        "ok": true,
        "active": supervisor.is_active(),
        "paused": supervisor.is_paused(),
        "manual_pause": supervisor.is_manual_pause(),
        "fullscreen": supervisor.is_fullscreen(),
        "playlist_len": supervisor.playlist_len(),
        "playlist_index": supervisor.playlist_index(),
        "autostart": autostart::is_enabled(),
        "media": supervisor.current_media().map(|p| p.to_string_lossy().into_owned()),
        "label": label,
        "daemon_pid": std::process::id(),
        "events": events.iter().map(event_json).collect::<Vec<_>>(),
    })
}

/// Daemon entry point (`hk-gui --daemon [--restore]`). Blocks
/// until Stop. Returns process exit code.
pub fn run_daemon(restore: bool) -> i32 {
    let dir = runtime_dir();
    if let Err(e) = fs::create_dir_all(&dir) {
        eprintln!("hk-daemon: cannot create {}: {e}", dir.display());
        return 1;
    }
    let path = socket_path();
    let listener = match UnixListener::bind(&path) {
        Ok(listener) => listener,
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            // Single-instance guard: if a live daemon answers, we
            // are the duplicate — exit quietly. Stale socket from
            // a dead daemon gets reclaimed.
            if daemon_running() {
                eprintln!("hk-daemon: another daemon already running; exiting");
                return 0;
            }
            let _ = fs::remove_file(&path);
            match UnixListener::bind(&path) {
                Ok(listener) => listener,
                Err(e) => {
                    eprintln!("hk-daemon: cannot bind {}: {e}", path.display());
                    return 1;
                }
            }
        }
        Err(e) => {
            eprintln!("hk-daemon: cannot bind {}: {e}", path.display());
            return 1;
        }
    };
    listener.set_nonblocking(true).ok();
    let _ = fs::write(dir.join("daemon.pid"), std::process::id().to_string());
    eprintln!(
        "hk-daemon: listening on {} (pid {}, restore={restore})",
        path.display(),
        std::process::id()
    );

    if restore && load_assignment().is_none() {
        // Autostart entry exists but nothing was ever applied (or
        // Stop cleared it): there is nothing to restore, so do
        // not idle as a daemon for the whole session.
        eprintln!("hk-daemon: --restore with no saved assignment; exiting");
        let _ = fs::remove_file(&path);
        let _ = fs::remove_file(dir.join("daemon.pid"));
        return 0;
    }
    let mut supervisor = Supervisor::new(Settings::default());
    let mut pending_events: Vec<SupervisorEvent> = Vec::new();
    // Login restore: extension may take a few seconds to load, so
    // retry the apply instead of failing once and giving up.
    let mut restore_assignment = if restore { load_assignment() } else { None };
    let mut restore_attempts = 0u32;
    let mut next_restore = Instant::now();
    // Login restore must wait for the extension to answer Ping
    // before any apply/spawn: at login the daemon autostarts
    // before the shell finishes loading extensions, and the
    // first apply attempt used to fail on Ping (2026-12-20).
    // Ping-waiting does not consume apply attempts and never
    // spawns a renderer window.
    let restore_wait_start = Instant::now();
    let mut restore_wait_logged = false;

    loop {
        pending_events.extend(supervisor.poll());

        if let Some(assignment) = &restore_assignment {
            if Instant::now() >= next_restore {
                if ExtensionClient::connect().and_then(|c| c.ping()).is_err() {
                    if restore_wait_start.elapsed() >= Duration::from_secs(60) {
                        eprintln!(
                            "hk-daemon: extension did not answer Ping within 60s; \
                             giving up login restore"
                        );
                        restore_assignment = None;
                    } else {
                        if !restore_wait_logged {
                            eprintln!(
                                "hk-daemon: waiting for extension Ping before \
                                 login restore"
                            );
                            restore_wait_logged = true;
                        }
                        next_restore = Instant::now() + Duration::from_millis(500);
                    }
                    // Skip the apply below; loop will re-check.
                    // (Handled by the else-branch structure: only
                    // apply when Ping succeeded.)
                    if restore_assignment.is_some() {
                        // fall through to accept() with a short wait
                    }
                } else {
                    restore_attempts += 1;
                    supervisor.update_settings(assignment.settings.clone());
                    let result = if assignment.items.len() == 1 {
                        supervisor.apply_single(
                            &assignment.items[0],
                            assignment.display.clone(),
                            assignment.monitor_index,
                        )
                    } else {
                        supervisor.apply_playlist(
                            assignment.items.clone(),
                            assignment.display.clone(),
                            assignment.monitor_index,
                        )
                    };
                    match result {
                        Ok(()) => {
                            eprintln!("hk-daemon: login restore applied");
                            restore_assignment = None;
                        }
                        Err(e) => {
                            eprintln!("hk-daemon: restore attempt {restore_attempts} failed: {e}");
                            if restore_attempts >= 15 {
                                eprintln!("hk-daemon: giving up restore after 15 attempts");
                                restore_assignment = None;
                            } else {
                                next_restore = Instant::now() + Duration::from_secs(2);
                            }
                        }
                    }
                }
            }
        }

        match listener.accept() {
            Ok((mut stream, _)) => {
                stream.set_nonblocking(false).ok();
                stream.set_read_timeout(Some(Duration::from_secs(10))).ok();
                let mut text = String::new();
                let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
                if reader.read_line(&mut text).is_err() {
                    continue;
                }
                let request: std::result::Result<Request, _> = serde_json::from_str(text.trim());
                let (reply, shutdown) = match request {
                    Ok(Request::Status) => {
                        let events = std::mem::take(&mut pending_events);
                        (status_json(&supervisor, &events), false)
                    }
                    Ok(Request::ApplySingle {
                        media,
                        display,
                        monitor_index,
                        settings,
                    }) => {
                        supervisor.update_settings(settings.clone());
                        match supervisor.apply_single(&media, display.clone(), monitor_index) {
                            Ok(()) => {
                                persist_assignment(&Assignment {
                                    items: vec![media],
                                    display,
                                    monitor_index,
                                    settings,
                                });
                                restore_assignment = None;
                                (status_json(&supervisor, &[]), false)
                            }
                            Err(e) => (
                                serde_json::json!({"ok": false, "error": e.to_string()}),
                                false,
                            ),
                        }
                    }
                    Ok(Request::ApplyPlaylist {
                        items,
                        display,
                        monitor_index,
                        settings,
                    }) => {
                        supervisor.update_settings(settings.clone());
                        match supervisor.apply_playlist(
                            items.clone(),
                            display.clone(),
                            monitor_index,
                        ) {
                            Ok(()) => {
                                persist_assignment(&Assignment {
                                    items,
                                    display,
                                    monitor_index,
                                    settings,
                                });
                                restore_assignment = None;
                                (status_json(&supervisor, &[]), false)
                            }
                            Err(e) => (
                                serde_json::json!({"ok": false, "error": e.to_string()}),
                                false,
                            ),
                        }
                    }
                    Ok(Request::Next) => {
                        let reply = match supervisor.next() {
                            Ok(media) => {
                                // Persist the advanced item first so
                                // login restore resumes from here,
                                // keeping the full playlist order.
                                if let Some(mut assignment) = load_assignment() {
                                    if assignment.items.len() > 1 {
                                        if let Some(pos) =
                                            assignment.items.iter().position(|i| i == &media)
                                        {
                                            assignment.items.rotate_left(pos);
                                            persist_assignment(&assignment);
                                        }
                                    }
                                }
                                status_json(&supervisor, &[])
                            }
                            Err(e) => {
                                serde_json::json!({"ok": false, "error": e.to_string()})
                            }
                        };
                        (reply, false)
                    }
                    Ok(Request::Pause { paused }) => {
                        let reply = match supervisor.set_manual_pause(paused) {
                            Ok(()) => status_json(&supervisor, &[]),
                            Err(e) => {
                                serde_json::json!({"ok": false, "error": e.to_string()})
                            }
                        };
                        (reply, false)
                    }
                    Ok(Request::UpdateSettings { settings }) => {
                        supervisor.update_settings(settings.clone());
                        // Keep the saved assignment in sync so login
                        // restore uses the new pause policy too.
                        if let Some(mut assignment) = load_assignment() {
                            assignment.settings = settings;
                            persist_assignment(&assignment);
                        }
                        (status_json(&supervisor, &[]), false)
                    }
                    Ok(Request::Stop) => {
                        let result = supervisor.stop();
                        clear_persisted();
                        let reply = match result {
                            Ok(()) => status_json(&supervisor, &[]),
                            Err(e) => {
                                serde_json::json!({"ok": false, "error": e.to_string()})
                            }
                        };
                        (reply, true)
                    }
                    Err(e) => (
                        serde_json::json!({"ok": false, "error": format!("bad request: {e}")}),
                        false,
                    ),
                };
                let _ = writeln!(stream, "{reply}");
                let _ = stream.flush();
                // Drain any trailing bytes so the client sees a
                // clean close.
                let mut sink = [0u8; 64];
                let _ = stream.read(&mut sink);
                if shutdown {
                    eprintln!("hk-daemon: stop requested; exiting");
                    let _ = fs::remove_file(&path);
                    let _ = fs::remove_file(dir.join("daemon.pid"));
                    return 0;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => {
                eprintln!("hk-daemon: accept failed: {e}");
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_protocol_roundtrips() {
        let req = Request::ApplySingle {
            media: PathBuf::from("/tmp/a.mp4"),
            display: DisplayInfo {
                id: "HDMI-A-4".into(),
                name: "HDMI-A-4".into(),
                width: 2560,
                height: 1440,
                scale: 1.0,
                x: 0,
                y: 0,
                primary: true,
            },
            monitor_index: 0,
            settings: Settings::default(),
        };
        let json = serde_json::to_string(&req).unwrap();
        let back: Request = serde_json::from_str(&json).unwrap();
        assert!(matches!(back, Request::ApplySingle { .. }));
        let status: Request = serde_json::from_str(r#"{"cmd":"status"}"#).unwrap();
        assert!(matches!(status, Request::Status));
        let next: Request = serde_json::from_str(r#"{"cmd":"next"}"#).unwrap();
        assert!(matches!(next, Request::Next));
        let pause: Request = serde_json::from_str(r#"{"cmd":"pause","paused":true}"#).unwrap();
        assert!(matches!(pause, Request::Pause { paused: true }));
    }

    #[test]
    fn assignment_roundtrips() {
        let assignment = Assignment {
            items: vec![PathBuf::from("/vault/a.mp4")],
            display: DisplayInfo {
                id: "HDMI-A-4".into(),
                name: "HDMI-A-4".into(),
                width: 2560,
                height: 1440,
                scale: 1.0,
                x: 0,
                y: 0,
                primary: true,
            },
            monitor_index: 0,
            settings: Settings::default(),
        };
        let json = serde_json::to_string(&assignment).unwrap();
        let back: Assignment = serde_json::from_str(&json).unwrap();
        assert_eq!(back.items, assignment.items);
    }
}
