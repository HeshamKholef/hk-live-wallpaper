//! Offline playlist rotation smoke: apply 2 items, 4 s rotation,
//! poll 13 s, stop. For headless gnome-shell testing.
use std::path::PathBuf;
use std::time::{Duration, Instant};

use hk_core::{DisplayInfo, Settings, WallpaperHost};
use hk_host_linux::LinuxHost;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let items: Vec<PathBuf> = args[1..].iter().map(PathBuf::from).collect();
    assert!(items.len() >= 2, "need at least 2 media paths");
    let display = DisplayInfo {
        id: "virtual-0".to_string(),
        name: "Virtual".to_string(),
        width: 1920,
        height: 1080,
        scale: 1.0,
        x: 0,
        y: 0,
        primary: true,
    };
    let settings = Settings {
        rotation_interval_secs: 4,
        shuffle: false,
        ..Settings::default()
    };
    let mut host = LinuxHost::new();
    match host.apply_playlist(items, display, 0, settings) {
        Ok(()) => println!("PLAYLIST APPLY OK"),
        Err(e) => {
            println!("PLAYLIST APPLY FAILED: {e}");
            std::process::exit(1);
        }
    }
    let deadline = Instant::now() + Duration::from_secs(13);
    while Instant::now() < deadline {
        for event in host.poll_events() {
            println!("event: {event:?}");
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    match host.detach() {
        Ok(()) => println!("STOP OK"),
        Err(e) => println!("STOP FAILED: {e}"),
    }
}
