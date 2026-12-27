//! HK Live Wallpaper — desktop GUI entry point.
//!
//! M2 library management + M3/M4 Linux desktop apply. Since the
//! 2026-12-20 watched test, playback is owned by a detached
//! daemon (`hk-gui --daemon`, see hk-host-linux::daemon) so
//! closing this window never kills the wallpaper; the GUI is a
//! client. `--daemon --restore` is the login autostart entry.
//! Playback CLI (Linux, for desktop actions / keybindings):
//! `--next`, `--pause`, `--resume`, `--stop`, `--status`,
//! `--scan-library [folder]`, `--play-library [folder]`
//! (docs/LINUX-PARITY.md).

mod app;
mod core_adapter;
mod gallery;
mod jobs;
mod pages;
mod playlist_page;
mod preview;
mod theme;
mod thumbs;
mod url_import;
mod widgets;

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--daemon") {
        #[cfg(target_os = "linux")]
        {
            let restore = args.iter().any(|a| a == "--restore");
            std::process::exit(hk_host_linux::daemon::run_daemon(restore));
        }
        #[cfg(not(target_os = "linux"))]
        {
            eprintln!("hk-gui --daemon is Linux-only (Windows host is M5)");
            std::process::exit(2);
        }
    }
    if let Some(code) = cli_command(&args) {
        std::process::exit(code);
    }
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("HK Live Wallpaper")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([960.0, 600.0]),
        ..Default::default()
    };
    eframe::run_native(
        "HK Live Wallpaper",
        options,
        Box::new(|cc| Ok(Box::new(app::HkApp::new(cc)))),
    )
}

const CLI_HELP: &str = "\
HK Live Wallpaper
Usage: hk-gui [--daemon [--restore]]            open the GUI / run daemon
       hk-gui --next | --pause | --resume      control playing wallpaper
       hk-gui --stop                           stop + restore static wallpaper
       hk-gui --status                         print playback status
       hk-gui --scan-library [folder]          list shared-library media
       hk-gui --play-library [folder]          play shared library folder
Shared library folder: $HK_LIVE_WALLPAPER_LIBRARY_DIR, else config.json
library_dir, else ~/HKMedia/LiveWallpaper (docs/LINUX-PARITY.md).";

/// Returns Some(exit code) when `args` is a CLI command, None to
/// open the GUI. Unknown `--flags` are an error, never a GUI launch
/// the user did not ask for.
fn cli_command(args: &[String]) -> Option<i32> {
    let first = args.first()?.as_str();
    match first {
        "--help" | "-h" => {
            println!("{CLI_HELP}");
            Some(0)
        }
        "--next" | "--pause" | "--resume" | "--stop" | "--status" | "--scan-library"
        | "--play-library" => Some(run_cli(first, &args[1..])),
        flag if flag.starts_with("--") => {
            eprintln!("unknown option {flag}\n\n{CLI_HELP}");
            Some(2)
        }
        _ => None,
    }
}

#[cfg(target_os = "linux")]
fn run_cli(command: &str, rest: &[String]) -> i32 {
    use hk_host_linux::{daemon, library};

    fn daemon_call(payload: serde_json::Value) -> Result<serde_json::Value, String> {
        if !daemon::socket_path().exists() {
            return Err(
                "HK daemon is not running; apply a wallpaper or --play-library first".to_string(),
            );
        }
        let reply = daemon::request(payload).map_err(|e| e.to_string())?;
        if reply.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
            Ok(reply)
        } else {
            Err(reply
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("daemon command failed")
                .to_string())
        }
    }

    let result: Result<String, String> = (|| {
        match command {
            "--status" => {
                if !daemon::socket_path().exists() {
                    return Ok("Playback: stopped (daemon not running)".to_string());
                }
                let reply = daemon_call(serde_json::json!({"cmd": "status"}))?;
                Ok(reply
                    .get("label")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Playback: unknown")
                    .to_string())
            }
            "--stop" => {
                if !daemon::socket_path().exists() {
                    return Ok("Playback: already stopped".to_string());
                }
                daemon_call(serde_json::json!({"cmd": "stop"}))?;
                Ok("Stopped — static wallpaper restored, autostart removed".to_string())
            }
            "--next" => {
                let reply = daemon_call(serde_json::json!({"cmd": "next"}))?;
                Ok(reply
                    .get("label")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Next wallpaper")
                    .to_string())
            }
            "--pause" | "--resume" => {
                let reply = daemon_call(
                    serde_json::json!({"cmd": "pause", "paused": command == "--pause"}),
                )?;
                Ok(reply
                    .get("label")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Playback updated")
                    .to_string())
            }
            "--scan-library" | "--play-library" => {
                let root = match rest.first() {
                    Some(dir) => std::path::PathBuf::from(dir),
                    None => library::resolve_library_dir().map_err(|e| e.to_string())?,
                };
                let scan = library::scan_library(&root).map_err(|e| e.to_string())?;
                if command == "--scan-library" {
                    let mut out = scan.summary();
                    for item in &scan.items {
                        out.push_str(&format!(
                            "\n{} ({})",
                            item.path.display(),
                            item.kind.as_str()
                        ));
                    }
                    return Ok(out);
                }
                if scan.items.is_empty() {
                    return Err(format!("{} — nothing to play", scan.summary()));
                }
                let summary = scan.summary();
                let host = hk_host_linux::LinuxHost::new();
                let displays = {
                    use hk_core::WallpaperHost;
                    host.displays().map_err(|e| e.to_string())?
                };
                let index = displays.iter().position(|d| d.primary).unwrap_or(0);
                let display = displays
                    .get(index)
                    .cloned()
                    .ok_or("no connected displays reported")?;
                // Saved GUI settings (rotation/shuffle/pause policy)
                // when the vault opens; defaults otherwise.
                let settings = hk_core::Vault::open(&core_adapter::default_vault_dir())
                    .and_then(|vault| vault.load_settings())
                    .unwrap_or_default();
                daemon::ensure_daemon().map_err(|e| e.to_string())?;
                daemon_call(serde_json::json!({
                    "cmd": "apply_playlist",
                    "items": scan.paths(),
                    "display": display,
                    "monitor_index": index as i32,
                    "settings": settings,
                }))?;
                Ok(format!("Playing shared library folder ({summary})"))
            }
            _ => unreachable!(),
        }
    })();
    match result {
        Ok(message) => {
            println!("{message}");
            0
        }
        Err(e) => {
            eprintln!("hk-gui {command}: {e}");
            1
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn run_cli(command: &str, _rest: &[String]) -> i32 {
    eprintln!("hk-gui {command}: playback CLI is Linux/GNOME for now");
    2
}
