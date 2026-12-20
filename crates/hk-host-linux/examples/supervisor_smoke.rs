//! Offline smoke test: apply media via supervisor + extension,
//! poll events, stop. Used in a headless gnome-shell session
//! (virtual monitor, separate HOME/D-Bus) so no real desktop is
//! touched. Usage: supervisor_smoke <media> <width> <height> <secs>

use std::path::PathBuf;
use std::time::{Duration, Instant};

use hk_core::{DisplayInfo, Settings, WallpaperHost};
use hk_host_linux::LinuxHost;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let media = PathBuf::from(args.get(1).expect("media path"));
    let width: u32 = args.get(2).map(|s| s.parse().unwrap()).unwrap_or(1920);
    let height: u32 = args.get(3).map(|s| s.parse().unwrap()).unwrap_or(1080);
    let secs: u64 = args.get(4).map(|s| s.parse().unwrap()).unwrap_or(10);

    let display = DisplayInfo {
        id: "virtual-0".to_string(),
        name: "Virtual".to_string(),
        width,
        height,
        scale: 1.0,
        x: 0,
        y: 0,
        primary: true,
    };
    let mut host = LinuxHost::new();
    println!("capabilities: {:?}", host.capabilities());
    match host.attach_media(&display, &media, 0, &Settings::default()) {
        Ok(()) => println!("APPLY OK"),
        Err(e) => {
            println!("APPLY FAILED: {e}");
            std::process::exit(1);
        }
    }
    let deadline = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < deadline {
        for event in host.poll_events() {
            println!("event: {event:?}");
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    for event in host.poll_events() {
        println!("event: {event:?}");
    }
    match host.detach() {
        Ok(()) => println!("STOP OK"),
        Err(e) => println!("STOP FAILED: {e}"),
    }
}
