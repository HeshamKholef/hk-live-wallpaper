//! HK Live Wallpaper — Windows wallpaper host (M1 skeleton, attach is M5).
//!
//! On Windows this crate contains the real WorkerW discovery sequence
//! (Progman -> `0x052C` spawn message -> enumerate top-level windows for
//! the `WorkerW` that sits behind the `SHELLDLL_DefView` icon layer) and
//! real display enumeration via `EnumDisplayMonitors`.
//!
//! What it does **not** do yet: parent a renderer surface into that
//! WorkerW. The [`WallpaperHost::attach`] contract carries only a
//! [`DisplayInfo`], not a renderer window handle, so until M5 wires the
//! renderer process to the host, `attach` runs discovery and then returns
//! a typed [`Error::Unsupported`] saying exactly that. It never claims a
//! wallpaper was applied when none was.
//!
//! On non-Windows every operation is typed Unsupported and capabilities
//! say so plainly.

use hk_core::traits::{DisplayInfo, HostCapabilities, WallpaperHost};
use hk_core::{Error, Result};

/// Instant restore of the user's static wallpaper.
#[cfg(windows)]
pub mod restore;
/// Desktop slot discovery + surface attach (remake, M7Wall-adapted).
/// Compiled on Windows only; live-desktop verification is gated —
/// see docs/REMAKE-PLAN.md.
#[cfg(windows)]
pub mod shell;
/// MF + D3D11 swapchain video (M7Wall-adapted).
#[cfg(windows)]
pub mod video;

/// Windows host. Stateless in M1 (no surface is owned yet — see crate docs).
#[derive(Debug, Default)]
pub struct WindowsHost;

impl WindowsHost {
    pub fn new() -> Self {
        Self
    }
}

#[cfg(not(windows))]
impl WallpaperHost for WindowsHost {
    fn capabilities(&self) -> HostCapabilities {
        HostCapabilities::unverified(
            "windows (not running on Windows)",
            "This build is not running on Windows; WorkerW attach lands in M5 \
             and can only be verified on a real Windows session.",
        )
    }

    fn displays(&self) -> Result<Vec<DisplayInfo>> {
        Err(Error::Unsupported(
            "display enumeration via EnumDisplayMonitors requires Windows".to_string(),
        ))
    }

    fn attach(&mut self, _display: &DisplayInfo) -> Result<()> {
        Err(Error::Unsupported(
            "WorkerW attach requires Windows (M5)".to_string(),
        ))
    }

    fn detach(&mut self) -> Result<()> {
        Err(Error::Unsupported(
            "WorkerW detach requires Windows (M5); nothing was attached".to_string(),
        ))
    }

    fn restore_desktop(&mut self) -> Result<()> {
        Err(Error::Unsupported(
            "desktop restore requires Windows (M5); nothing was attached, \
             so the desktop is untouched"
                .to_string(),
        ))
    }
}

#[cfg(windows)]
impl WallpaperHost for WindowsHost {
    fn capabilities(&self) -> HostCapabilities {
        HostCapabilities {
            platform: "windows".to_string(),
            // Enumeration is real, but multi-monitor *attach* is not
            // verified until M5, so it is not claimed.
            multi_monitor: false,
            // WorkerW discovery is implemented; behind-icons rendering is
            // only true once a surface is actually parented (M5).
            behind_icons: false,
            hardware_decode: None,
            notes: "Remake Phase 1: 3-layout slot discovery (shell), \
                    EnumDisplayMonitors with device names + per-monitor \
                    DPI, instant-restore snapshot; daemon --check is \
                    log-only. Behind-icons attach is Phase 2, gated on \
                    a watched live test."
                .to_string(),
        }
    }

    fn displays(&self) -> Result<Vec<DisplayInfo>> {
        win::displays()
    }

    fn attach(&mut self, display: &DisplayInfo) -> Result<()> {
        // Run the real discovery so failures are reported truthfully,
        // then refuse: there is no renderer surface to parent yet.
        let workerw = win::find_workerw()?;
        Err(Error::Unsupported(format!(
            "found WorkerW (HWND {workerw:#x}) for display '{}', but \
             parenting the renderer surface into it lands in M5; \
             no wallpaper was applied",
            display.name
        )))
    }

    fn detach(&mut self) -> Result<()> {
        Err(Error::Unsupported(
            "nothing is attached by this build yet (M5); nothing to detach".to_string(),
        ))
    }

    fn restore_desktop(&mut self) -> Result<()> {
        Err(Error::Unsupported(
            "nothing was attached by this build yet (M5), so the desktop \
             is untouched; nothing to restore"
                .to_string(),
        ))
    }
}

/// Real Win32 implementation. Compiled only on Windows.
#[cfg(windows)]
mod win {
    use std::ffi::c_void;

    use windows::core::{BOOL, PCWSTR};
    use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
    };
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, FindWindowExW, FindWindowW, GetClassNameW, SendMessageTimeoutW, SMTO_NORMAL,
    };

    use hk_core::traits::DisplayInfo;
    use hk_core::{Error, Result};

    /// Undocumented Progman message that makes Explorer spawn the WorkerW
    /// window behind the desktop icons. This is the long-standing
    /// technique used by live-wallpaper tools; there is no supported API.
    const WM_SPAWN_WORKERW: u32 = 0x052C;

    /// `MONITORINFOF_PRIMARY` (winuser.h). The windows crate does not
    /// surface this constant under the enabled features, so it is named
    /// here with its documented value.
    const MONITORINFOF_PRIMARY: u32 = 0x0000_0001;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn class_name(hwnd: HWND) -> String {
        let mut buffer = [0u16; 256];
        let len = unsafe { GetClassNameW(hwnd, &mut buffer) };
        if len <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buffer[..len as usize])
    }

    struct WorkerwSearch {
        found: Option<HWND>,
    }

    /// EnumWindows callback: a top-level window that contains a
    /// `SHELLDLL_DefView` child is the icon layer's parent; the WorkerW
    /// we want is the *next* top-level `WorkerW` sibling after it. The
    /// enumeration order gives us that directly: when we see a window
    /// with a DefView child, look for the following WorkerW.
    ///
    /// In practice Explorer creates exactly one such WorkerW; we record
    /// the first `WorkerW` that appears after the DefView host.
    unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let search = unsafe { &mut *(lparam.0 as *mut WorkerwSearch) };
        // Does this window host the desktop icon layer?
        let def_view_class = wide("SHELLDLL_DefView");
        let has_def_view = unsafe {
            FindWindowExW(
                Some(hwnd),
                None,
                PCWSTR(def_view_class.as_ptr()),
                PCWSTR::null(),
            )
        }
        .is_ok();
        if has_def_view {
            // The wallpaper WorkerW is the next sibling WorkerW window.
            let workerw_class = wide("WorkerW");
            if let Ok(workerw) = unsafe {
                FindWindowExW(
                    None,
                    Some(hwnd),
                    PCWSTR(workerw_class.as_ptr()),
                    PCWSTR::null(),
                )
            } {
                if !workerw.is_invalid() {
                    search.found = Some(workerw);
                    return BOOL(0); // stop enumerating
                }
            }
        }
        BOOL(1) // keep enumerating
    }

    /// Discover the WorkerW window behind the desktop icons.
    ///
    /// Sequence: find `Progman`, send it `0x052C` (with a timeout so a
    /// hung Explorer cannot hang us), then enumerate top-level windows
    /// for the `WorkerW` sibling of the `SHELLDLL_DefView` host.
    /// Returns the HWND as an integer for reporting/M5 wiring.
    pub fn find_workerw() -> Result<isize> {
        let progman_class = wide("Progman");
        let progman = unsafe { FindWindowW(PCWSTR(progman_class.as_ptr()), PCWSTR::null()) }
            .map_err(|e| Error::Unsupported(format!("Progman window not found: {e}")))?;
        if progman.is_invalid() {
            return Err(Error::Unsupported(
                "Progman window not found; is Explorer running?".to_string(),
            ));
        }

        // Ask Explorer to spawn the WorkerW. Result is intentionally not
        // trusted: discovery below verifies what actually exists.
        let mut result: usize = 0;
        unsafe {
            SendMessageTimeoutW(
                progman,
                WM_SPAWN_WORKERW,
                WPARAM(0),
                LPARAM(0),
                SMTO_NORMAL,
                1000,
                Some(&mut result),
            );
        }

        let mut search = WorkerwSearch { found: None };
        unsafe {
            EnumWindows(
                Some(enum_windows_proc),
                LPARAM(&mut search as *mut WorkerwSearch as isize),
            )
        }
        .map_err(|e| Error::Unsupported(format!("EnumWindows failed: {e}")))?;

        match search.found {
            Some(hwnd) if class_name(hwnd) == "WorkerW" => Ok(hwnd.0 as isize),
            Some(hwnd) => Err(Error::Unsupported(format!(
                "discovered window is class '{}', not WorkerW; refusing to use it",
                class_name(hwnd)
            ))),
            None => Err(Error::Unsupported(
                "no WorkerW window found behind SHELLDLL_DefView after the \
                 0x052C spawn message; Explorer layout may differ on this \
                 Windows build"
                    .to_string(),
            )),
        }
    }

    struct MonitorSearch {
        displays: Vec<DisplayInfo>,
    }

    unsafe extern "system" fn enum_monitors_proc(
        monitor: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        lparam: LPARAM,
    ) -> BOOL {
        let search = unsafe { &mut *(lparam.0 as *mut MonitorSearch) };
        let mut info = MONITORINFOEXW {
            monitorInfo: windows::Win32::Graphics::Gdi::MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFOEXW>() as u32,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: info is sized via cbSize; GetMonitorInfoW fills it.
        if unsafe { GetMonitorInfoW(monitor, &mut info.monitorInfo) }.as_bool() {
            let rect = info.monitorInfo.rcMonitor;
            let index = search.displays.len() + 1;
            // Real device name, e.g. \\.\DISPLAY1 (remake Phase 1).
            let device_len = info
                .szDevice
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(info.szDevice.len());
            let device = String::from_utf16_lossy(&info.szDevice[..device_len]);
            let (id, name) = if device.is_empty() {
                (format!("monitor-{index}"), format!("Monitor {index}"))
            } else {
                (device.clone(), device)
            };
            // Per-monitor effective DPI; 96 = 100%. Fallback 1.0 is
            // labelled by the value itself, never invented geometry.
            let (mut dpi_x, mut dpi_y) = (96u32, 96u32);
            let scale =
                if unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) }
                    .is_ok()
                    && dpi_x > 0
                {
                    f64::from(dpi_x) / 96.0
                } else {
                    1.0
                };
            search.displays.push(DisplayInfo {
                id,
                name,
                width: (rect.right - rect.left).max(0) as u32,
                height: (rect.bottom - rect.top).max(0) as u32,
                scale,
                x: rect.left,
                y: rect.top,
                primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
            });
        }
        BOOL(1) // keep enumerating
    }

    /// Enumerate real monitors via `EnumDisplayMonitors`.
    pub fn displays() -> Result<Vec<DisplayInfo>> {
        let mut search = MonitorSearch {
            displays: Vec::new(),
        };
        let ok = unsafe {
            EnumDisplayMonitors(
                None,
                None,
                Some(enum_monitors_proc),
                LPARAM(&mut search as *mut MonitorSearch as isize),
            )
        };
        if !ok.as_bool() {
            return Err(Error::Unsupported("EnumDisplayMonitors failed".to_string()));
        }
        if search.displays.is_empty() {
            return Err(Error::Unsupported(
                "EnumDisplayMonitors reported no monitors".to_string(),
            ));
        }
        Ok(search.displays)
    }

    // Keep the c_void import anchored for HWND pointer casts above.
    #[allow(dead_code)]
    fn _assert_hwnd_is_pointer(hwnd: HWND) -> *mut c_void {
        hwnd.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_are_honest() {
        let host = WindowsHost::new();
        let caps = host.capabilities();
        assert!(!caps.behind_icons);
        assert!(!caps.multi_monitor);
        assert_eq!(caps.hardware_decode, None);
        #[cfg(not(windows))]
        assert_eq!(caps.platform, "windows (not running on Windows)");
        #[cfg(windows)]
        assert_eq!(caps.platform, "windows");
    }

    #[cfg(not(windows))]
    #[test]
    fn everything_is_unsupported_off_windows() {
        let mut host = WindowsHost::new();
        let display = DisplayInfo {
            id: "monitor-1".into(),
            name: "Monitor 1".into(),
            width: 1920,
            height: 1080,
            scale: 1.0,
            x: 0,
            y: 0,
            primary: true,
        };
        assert!(matches!(host.displays(), Err(Error::Unsupported(_))));
        assert!(matches!(host.attach(&display), Err(Error::Unsupported(_))));
        assert!(matches!(host.detach(), Err(Error::Unsupported(_))));
        assert!(matches!(host.restore_desktop(), Err(Error::Unsupported(_))));
    }
}
