//! D-Bus client for the GNOME Shell extension
//! (`net.hotshells.HKLiveWallpaper`, see docs/GNOME-INTEGRATION.md §5).
//!
//! Every failure is a typed [`Error::Unsupported`] with the real
//! D-Bus reason — most commonly "extension not installed/enabled",
//! which must surface in the GUI instead of a fake success or a
//! floating renderer window.

use std::sync::mpsc::Sender;

use hk_core::{Error, Result};

pub const BUS_NAME: &str = "net.hotshells.HKLiveWallpaper";
pub const OBJECT_PATH: &str = "/net/hotshells/HKLiveWallpaper";
pub const INTERFACE_NAME: &str = "net.hotshells.HKLiveWallpaper";

fn dbus_err(context: &str, e: zbus::Error) -> Error {
    Error::Unsupported(format!(
        "GNOME extension D-Bus {context} failed: {e}. Is the HK Live \
         Wallpaper extension installed and enabled? (gnome-extensions \
         enable hk-live-wallpaper@hotshells.net, then log out/in on \
         Wayland if it was just installed)"
    ))
}

pub struct ExtensionClient {
    proxy: zbus::blocking::Proxy<'static>,
}

impl ExtensionClient {
    pub fn connect() -> Result<Self> {
        let conn = zbus::blocking::Connection::session()
            .map_err(|e| dbus_err("session bus connect", e))?;
        let proxy = zbus::blocking::Proxy::new(&conn, BUS_NAME, OBJECT_PATH, INTERFACE_NAME)
            .map_err(|e| dbus_err("proxy create", e))?;
        Ok(ExtensionClient { proxy })
    }

    /// (extension_version, shell_version)
    pub fn ping(&self) -> Result<(String, String)> {
        self.proxy
            .call("Ping", &())
            .map_err(|e| dbus_err("Ping", e))
    }

    pub fn set_wallpaper(&self, media_path: &str, monitor: i32) -> Result<()> {
        // One standard cover-fit (Hesham 2026-12-20). The D-Bus
        // fit_mode arg stays for compatibility with an already
        // loaded extension; the value is always "fill" and the
        // extension ignores it.
        self.proxy
            .call("SetWallpaper", &(media_path, "fill", monitor))
            .map_err(|e| dbus_err("SetWallpaper", e))
    }

    /// v9: hand the assignment to the extension, which launches
    /// hk-renderer via Meta.WaylandClient and adopts its window
    /// as a DESKTOP toplevel. The daemon never spawns the
    /// renderer itself anymore.
    pub fn apply_video(
        &self,
        media_path: &str,
        renderer_bin: &str,
        fps_cap: i32,
        monitor: i32,
        still_frame_path: &str,
    ) -> Result<()> {
        self.proxy
            .call(
                "ApplyVideo",
                &(media_path, renderer_bin, fps_cap, monitor, still_frame_path),
            )
            .map_err(|e| dbus_err("ApplyVideo", e))
    }

    /// Still-frame fallback: extension sets this frame as the
    /// GNOME wallpaper (one transaction) and restores the user's
    /// wallpaper on clear/disable.
    pub fn set_still_frame(&self, frame_path: &str) -> Result<()> {
        self.proxy
            .call("SetStillFrame", &(frame_path,))
            .map_err(|e| dbus_err("SetStillFrame", e))
    }

    pub fn clear_wallpaper(&self, monitor: i32) -> Result<()> {
        self.proxy
            .call("ClearWallpaper", &(monitor,))
            .map_err(|e| dbus_err("ClearWallpaper", e))
    }

    pub fn set_paused(&self, paused: bool, reason: &str) -> Result<()> {
        self.proxy
            .call("SetPaused", &(paused, reason))
            .map_err(|e| dbus_err("SetPaused", e))
    }

    /// Parsed GetStatus JSON. `rendering` is true only when the
    /// extension adopted the renderer DESKTOP window and the
    /// renderer reports playing/paused/starting.
    pub fn status(&self) -> Result<serde_json::Value> {
        let json: String = self
            .proxy
            .call("GetStatus", &())
            .map_err(|e| dbus_err("GetStatus", e))?;
        serde_json::from_str(&json)
            .map_err(|e| Error::Unsupported(format!("extension GetStatus bad JSON: {e}")))
    }
}

/// Background thread forwarding extension `FullscreenChanged`
/// signals into a channel. Ends silently when the extension/bus
/// goes away; the supervisor treats that as "no fullscreen info",
/// never as a reason to pause forever.
pub fn spawn_fullscreen_listener(tx: Sender<bool>) {
    std::thread::spawn(move || {
        let Ok(conn) = zbus::blocking::Connection::session() else {
            return;
        };
        let Ok(proxy) = zbus::blocking::Proxy::new(&conn, BUS_NAME, OBJECT_PATH, INTERFACE_NAME)
        else {
            return;
        };
        let Ok(signals) = proxy.receive_signal("FullscreenChanged") else {
            return;
        };
        for message in signals {
            if let Ok((fullscreen,)) = message.body().deserialize::<(bool,)>() {
                if tx.send(fullscreen).is_err() {
                    return;
                }
            }
        }
    });
}
