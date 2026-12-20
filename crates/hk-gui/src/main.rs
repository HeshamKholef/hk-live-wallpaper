//! HK Live Wallpaper — desktop GUI entry point.
//!
//! M2 library management + M3/M4 Linux desktop apply. Since the
//! 2026-12-20 watched test, playback is owned by a detached
//! daemon (`hk-gui --daemon`, see hk-host-linux::daemon) so
//! closing this window never kills the wallpaper; the GUI is a
//! client. `--daemon --restore` is the login autostart entry.
//! Windows WorkerW remains M5.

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
