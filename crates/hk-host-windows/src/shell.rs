//! Windows desktop slot discovery + surface attach (remake M5).
//!
//! Architecture adopted from M7Wall `crates/daemon/src/shell.rs`
//! (MIT, © 2026 Minato Dev7 — see THIRD-PARTY-NOTICES.md), adapted
//! to HK types/names. The key lesson from the audit: classic
//! top-level `WorkerW` parenting (what HK v1.0 discovery did) is
//! only one of three Explorer layouts:
//!
//! 1. **Raised** (Win11 24H2+, incl. Insider 26300): `WorkerW` is a
//!    child of `Progman` behind `SHELLDLL_DefView`; the surface must
//!    be a direct `Progman` child slotted *below* the icon layer —
//!    nesting inside the child WorkerW lets Explorer paint over it.
//! 2. **WorkerW** (Win10 / Win11 22H2–23H2): classic top-level
//!    WorkerW sibling behind the DefView host.
//! 3. **Raised fallback** (modified Windows, e.g. tiny/debloated
//!    builds where `0x052C` spawns nothing): attach under Progman
//!    below DefView anyway — directly relevant to Win11HKTiny.
//!
//! `0x052C` is tried with `(0xD,1)`, `(0xD,0)`, `(0,0)` and needs
//! client-area animation temporarily enabled or Explorer ignores it
//! on some builds; the user's setting is restored immediately.
//!
//! Nothing here is verified on a live desktop yet. First live test
//! is gated on Hesham's go + instant-restore proof (see
//! docs/REMAKE-PLAN.md). The surface is click-transparent
//! (`HTTRANSPARENT`), never activates, and is destroyed on detach —
//! no foreground fallback, ever.

use std::{
    ptr::null_mut,
    sync::atomic::{AtomicU32, Ordering},
    thread,
    time::Duration,
};

use hk_core::{Error, Result};
use windows::{
    core::{w, BOOL, PCWSTR},
    Win32::{
        Foundation::{COLORREF, ERROR_ACCESS_DENIED, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::{BeginPaint, ClientToScreen, CreateSolidBrush, DeleteObject, EndPaint, FillRect, GetDC, InvalidateRect, PAINTSTRUCT, ReleaseDC, UpdateWindow},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
};

pub const REFRESH: u32 = WM_APP + 9;
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

const EVENTS_CLASS: PCWSTR = w!("HKLiveWallpaperEvents");
const SURFACE_CLASS: PCWSTR = w!("HKLiveWallpaperFrame");

fn unsupported(msg: impl Into<String>) -> Error {
    Error::Unsupported(msg.into())
}

unsafe extern "system" fn event_wnd(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if matches!(msg, WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_DPICHANGED)
        || (msg == WM_POWERBROADCAST
            && matches!(
                wparam.0 as u32,
                PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND
            ))
        || msg == TASKBAR_CREATED.load(Ordering::Relaxed)
    {
        // SAFETY: live message window; REFRESH re-runs slot discovery
        // (Explorer restart / display change / resume from sleep).
        let _ = unsafe { PostMessageW(Some(hwnd), REFRESH, WPARAM(0), LPARAM(0)) };
    } else if msg == WM_QUERYENDSESSION {
        return LRESULT(1);
    } else if msg == WM_CLOSE || (msg == WM_ENDSESSION && wparam.0 != 0) {
        // SAFETY: clean daemon shutdown on logoff/Restart Manager.
        unsafe { PostQuitMessage(0) };
        return LRESULT(0);
    }
    // SAFETY: forwards original message data to Win32.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn surface_wnd(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_PAINT => {
            // Solid HK-orange test surface (Phase 2 live gate).
            unsafe {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                let brush = CreateSolidBrush(COLORREF(0x0022_65F2)); // RGB F26522
                let _ = FillRect(hdc, &ps.rcPaint, brush);
                let _ = DeleteObject(brush.into());
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => {
            // Paint orange on erase too: returning 1 without painting
            // left the surface transparent in live test v1.
            unsafe {
                let hdc = windows::Win32::Graphics::Gdi::HDC(wparam.0 as *mut _);
                let mut rect = RECT::default();
                let _ = GetClientRect(hwnd, &mut rect);
                let brush = CreateSolidBrush(COLORREF(0x0022_65F2));
                let _ = FillRect(hdc, &rect, brush);
                let _ = DeleteObject(brush.into());
            }
            LRESULT(1)
        }
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Owned HWND; destroyed on drop by the owning thread.
pub struct Window(pub HWND);

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: owning thread destroys its own window. This is the
        // instant-restore path: dropping the surface leaves Explorer's
        // static wallpaper exactly as it was.
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

/// Hidden message window receiving display/power/Explorer-restart
/// notifications; posts [`REFRESH`] to itself for the daemon loop.
pub struct Events {
    pub window: Window,
}

impl Events {
    pub fn new() -> Result<Self> {
        // SAFETY: registered classes/callbacks outlive these windows.
        unsafe {
            let module = GetModuleHandleW(None).map_err(|e| unsupported(e.to_string()))?;
            let classes: [(PCWSTR, WNDPROC); 2] = [
                (EVENTS_CLASS, Some(event_wnd)),
                (SURFACE_CLASS, Some(surface_wnd)),
            ];
            for (name, proc) in classes {
                // Orange class brush: erase paints even if WM_PAINT is
                // swallowed under Progman (live v1/v2 invisible bug).
                let brush = if name == SURFACE_CLASS {
                    CreateSolidBrush(COLORREF(0x0022_65F2))
                } else { Default::default() };
                if RegisterClassW(&WNDCLASSW {
                    hInstance: module.into(),
                    lpfnWndProc: proc,
                    lpszClassName: name,
                    hbrBackground: brush,
                    ..Default::default()
                }) == 0
                {
                    return Err(unsupported(format!(
                        "Register HK window class: {}",
                        windows::core::Error::from_thread()
                    )));
                }
            }
            TASKBAR_CREATED.store(
                RegisterWindowMessageW(w!("TaskbarCreated")),
                Ordering::Relaxed,
            );
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                EVENTS_CLASS,
                w!("HK Live Wallpaper events"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(module.into()),
                None,
            )
            .map_err(|e| unsupported(e.to_string()))?;
            Ok(Self {
                window: Window(hwnd),
            })
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Union of all display bounds (span mode; per-monitor layers use
/// each display's own bounds instead).
pub fn span(displays: &[Bounds]) -> Option<Bounds> {
    let x = displays.iter().map(|d| d.x).min()?;
    let y = displays.iter().map(|d| d.y).min()?;
    let right = displays
        .iter()
        .map(|d| d.x.saturating_add(d.width as i32))
        .max()?;
    let bottom = displays
        .iter()
        .map(|d| d.y.saturating_add(d.height as i32))
        .max()?;
    Some(Bounds {
        x,
        y,
        width: u32::try_from(right.checked_sub(x)?)
            .ok()
            .filter(|&w| w > 0)?,
        height: u32::try_from(bottom.checked_sub(y)?)
            .ok()
            .filter(|&h| h > 0)?,
    })
}

/// Where the wallpaper surface is parented inside the desktop.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DesktopSlot {
    /// Top-level WorkerW behind icons (Win10 / Win11 22H2–23H2).
    WorkerW(HWND),
    /// Direct Progman child below SHELLDLL_DefView (Win11 24H2+,
    /// or modified-OS fallback when `expect_worker` is false).
    Raised { hwnd: HWND, expect_worker: bool },
}

impl DesktopSlot {
    pub fn hwnd(self) -> HWND {
        match self {
            Self::WorkerW(hwnd) | Self::Raised { hwnd, .. } => hwnd,
        }
    }
    pub fn describe(self) -> &'static str {
        match self {
            Self::WorkerW(_) => "WorkerW",
            Self::Raised {
                expect_worker: true,
                ..
            } => "Raised(WorkerW)",
            Self::Raised {
                expect_worker: false,
                ..
            } => "Raised(Fallback)",
        }
    }
}

unsafe fn window_size(hwnd: HWND) -> (i32, i32) {
    let mut rect = RECT::default();
    // SAFETY: read-only rect query.
    if unsafe { GetWindowRect(hwnd, &mut rect) }.is_ok() {
        (
            (rect.right - rect.left).max(1),
            (rect.bottom - rect.top).max(1),
        )
    } else {
        (1, 1)
    }
}

unsafe fn usable_worker(hwnd: HWND, min_width: i32, min_height: i32) -> bool {
    // SAFETY: read-only window state + client rect.
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() || !IsWindowVisible(hwnd).as_bool() {
            return false;
        }
        let mut rect = RECT::default();
        GetClientRect(hwnd, &mut rect).is_ok()
            && (rect.right - rect.left) >= min_width.max(1)
            && (rect.bottom - rect.top) >= min_height.max(1)
    }
}

unsafe fn progman_worker_behind_icons(
    progman: HWND,
    min_width: i32,
    min_height: i32,
) -> Option<HWND> {
    // SAFETY: read-only child lookups inside Progman.
    unsafe {
        let icons = FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), None).ok()?;
        let mut cur = icons;
        while let Ok(worker) = FindWindowExW(Some(progman), Some(cur), w!("WorkerW"), None) {
            if usable_worker(worker, min_width, min_height) {
                return Some(worker);
            }
            if worker == cur {
                break;
            }
            cur = worker;
        }
        None
    }
}

pub fn desktop_slot() -> Result<DesktopSlot> {
    struct ScanArgs {
        worker: HWND,
        min_width: i32,
        min_height: i32,
    }
    unsafe extern "system" fn scan(window: HWND, param: LPARAM) -> BOOL {
        // SAFETY: EnumWindows calls back before args are dropped.
        unsafe {
            let args = &mut *(param.0 as *mut ScanArgs);
            if FindWindowExW(Some(window), None, w!("SHELLDLL_DefView"), None).is_ok() {
                let mut cur = window;
                while let Ok(worker) = FindWindowExW(None, Some(cur), w!("WorkerW"), None) {
                    if usable_worker(worker, args.min_width, args.min_height) {
                        args.worker = worker;
                        return BOOL(0);
                    }
                    if worker == cur {
                        break;
                    }
                    cur = worker;
                }
            }
        }
        BOOL(1)
    }
    // SAFETY: Explorer class lookups only.
    unsafe {
        let progman = FindWindowW(w!("Progman"), None)
            .map_err(|_| unsupported("Windows Explorer desktop is unavailable"))?;
        let (prog_w, prog_h) = window_size(progman);
        let min_w = (prog_w * 9 / 10).max(320);
        let min_h = (prog_h * 9 / 10).max(240);
        if IsWindowVisible(progman).as_bool()
            && progman_worker_behind_icons(progman, min_w, min_h).is_some()
        {
            return Ok(DesktopSlot::Raised {
                hwnd: progman,
                expect_worker: true,
            });
        }
        let mut args = ScanArgs {
            worker: HWND(null_mut()),
            min_width: min_w,
            min_height: min_h,
        };
        let _ = EnumWindows(Some(scan), LPARAM(&mut args as *mut ScanArgs as isize));
        if !args.worker.0.is_null() {
            return Ok(DesktopSlot::WorkerW(args.worker));
        }
        Err(unsupported("Explorer has no compatible wallpaper layer"))
    }
}

fn request_desktop_msg(wparam: usize, lparam: isize) {
    struct ClientAreaAnimationGuard(bool);
    impl Drop for ClientAreaAnimationGuard {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: restore user's client-area animation = FALSE.
                let _ = unsafe {
                    SystemParametersInfoW(
                        SPI_SETCLIENTAREAANIMATION,
                        0,
                        None,
                        SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
                    )
                };
            }
        }
    }
    // SAFETY: temporarily enable client-area animation if disabled so
    // Explorer honors 0x052C; restored immediately after the send.
    unsafe {
        if let Ok(progman) = FindWindowW(w!("Progman"), None) {
            let mut prev_anim = BOOL(1);
            let got_anim = SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                Some((&mut prev_anim as *mut BOOL).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
            .is_ok();
            let enabled_temporarily = got_anim
                && prev_anim == BOOL(0)
                && SystemParametersInfoW(
                    SPI_SETCLIENTAREAANIMATION,
                    0,
                    Some(1usize as *mut _),
                    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
                )
                .is_ok();
            let _guard = ClientAreaAnimationGuard(enabled_temporarily);
            let mut result = 0usize;
            let _ = SendMessageTimeoutW(
                progman,
                0x052C,
                WPARAM(wparam),
                LPARAM(lparam),
                SMTO_NORMAL | SMTO_ABORTIFHUNG,
                1000,
                Some(&mut result),
            );
        }
    }
}

/// Find a desktop slot, asking Explorer to split WorkerW if needed.
/// Tries 24H2+ `(0xD,1)`, classic `(0xD,0)`, legacy `(0,0)`, then
/// the modified-OS Raised fallback.
pub fn ensure_desktop_slot() -> Result<DesktopSlot> {
    if let Ok(slot) = desktop_slot() {
        return Ok(slot);
    }
    // SAFETY: read-only Progman lookup.
    if let Ok(progman) = unsafe { FindWindowW(w!("Progman"), None) } {
        for (wparam, lparam) in [(0xD, 1), (0xD, 0), (0, 0)] {
            request_desktop_msg(wparam, lparam);
            for _ in 0..8 {
                if let Ok(slot) = desktop_slot() {
                    return Ok(slot);
                }
                thread::sleep(Duration::from_millis(40));
            }
        }
        // SAFETY: read-only visibility + child lookup.
        if unsafe {
            IsWindowVisible(progman).as_bool()
                && FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), None).is_ok()
        } {
            return Ok(DesktopSlot::Raised {
                hwnd: progman,
                expect_worker: false,
            });
        }
    }
    desktop_slot()
}

/// Create the hidden surface as a child of the events host; attach
/// it to the slot before building any swapchain so DPI bounds settle.
pub fn wallpaper_window(host: HWND, bounds: Bounds) -> Result<Window> {
    if bounds.width == 0 || bounds.height == 0 {
        return Err(unsupported("Display has zero dimensions"));
    }
    // SAFETY: hidden host belongs to this daemon thread.
    unsafe {
        let module = GetModuleHandleW(None).map_err(|e| unsupported(e.to_string()))?;
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP,
            SURFACE_CLASS,
            w!("HK Live Wallpaper"),
            WS_CHILD | WS_DISABLED | WS_CLIPSIBLINGS,
            0,
            0,
            bounds.width as i32,
            bounds.height as i32,
            Some(host),
            None,
            Some(module.into()),
            None,
        )
        .map_err(|e| unsupported(e.to_string()))?;
        Ok(Window(hwnd))
    }
}

/// Solid GDI test surface: same as wallpaper_window but WITHOUT
/// WS_EX_NOREDIRECTIONBITMAP so WM_PAINT actually paints.
pub fn solid_window(host: HWND, bounds: Bounds) -> Result<Window> {
    if bounds.width == 0 || bounds.height == 0 {
        return Err(unsupported("Display has zero dimensions"));
    }
    unsafe {
        let module = GetModuleHandleW(None).map_err(|e| unsupported(e.to_string()))?;
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            SURFACE_CLASS,
            w!("HK Live Wallpaper TEST"),
            WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
            0, 0, bounds.width as i32, bounds.height as i32,
            Some(host), None, Some(module.into()), None,
        ).map_err(|e| unsupported(e.to_string()))?;
        Ok(Window(hwnd))
    }
}

pub fn show(window: &Window) {
    unsafe {
        // Force WS_VISIBLE in style (v2 diag: style 0x4c000000, no
        // WS_VISIBLE, visible=false) then ShowWindow + direct fill.
        let style = GetWindowLongW(window.0, GWL_STYLE);
        if style & WS_VISIBLE.0 as i32 == 0 {
            SetWindowLongW(window.0, GWL_STYLE, style | WS_VISIBLE.0 as i32);
        }
        let _ = ShowWindow(window.0, SW_SHOWNOACTIVATE);
        let _ = InvalidateRect(Some(window.0), None, true);
        let _ = UpdateWindow(window.0);
        // Direct GDI fill, not relying on WM_PAINT delivery.
        let hdc = GetDC(Some(window.0));
        if !hdc.is_invalid() {
            let mut rect = RECT::default();
            let _ = GetClientRect(window.0, &mut rect);
            let brush = CreateSolidBrush(COLORREF(0x0022_65F2));
            let _ = FillRect(hdc, &rect, brush);
            let _ = DeleteObject(brush.into());
            ReleaseDC(Some(window.0), hdc);
        }
    }
}

/// Pump pending messages (paint etc.) without blocking.
pub fn pump() {
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

pub fn attach(window: &Window, slot: DesktopSlot, bounds: Bounds) -> Result<()> {
    // SAFETY: caller owns the child; it stays hidden until ready.
    unsafe {
        let parent = slot.hwnd();
        let mut origin = POINT::default();
        if !ClientToScreen(parent, &mut origin).as_bool() {
            return Err(unsupported("Explorer wallpaper layer disappeared"));
        }
        if let Err(error) = SetParent(window.0, Some(parent)) {
            if error.code() == ERROR_ACCESS_DENIED.to_hresult() {
                return Err(unsupported(
                    "Cannot attach wallpaper because Windows Explorer is running elevated",
                ));
            }
            return Err(unsupported(format!(
                "Attach wallpaper to Explorer: {error}"
            )));
        }
        let (x, y) = (bounds.x - origin.x, bounds.y - origin.y);
        let (w, h) = (bounds.width as i32, bounds.height as i32);
        match slot {
            DesktopSlot::WorkerW(_) => {
                // Physical size synchronously: per-monitor DPI during
                // SetParent must not shrink/clip the surface.
                SetWindowPos(
                    window.0,
                    Some(HWND_TOP),
                    x,
                    y,
                    w,
                    h,
                    SWP_FRAMECHANGED | SWP_NOACTIVATE,
                )
                .map_err(|e| unsupported(e.to_string()))?;
            }
            DesktopSlot::Raised { .. } => {
                // Directly below the icon layer, never covering icons.
                let icons = FindWindowExW(Some(parent), None, w!("SHELLDLL_DefView"), None)
                    .map_err(|_| unsupported("Desktop icon layer is unavailable"))?;
                SetWindowPos(
                    window.0,
                    Some(icons),
                    x,
                    y,
                    w,
                    h,
                    SWP_FRAMECHANGED | SWP_NOACTIVATE,
                )
                .map_err(|e| unsupported(e.to_string()))?;
            }
        }
        let mut actual = RECT::default();
        if GetWindowRect(window.0, &mut actual).is_ok()
            && (((actual.right - actual.left) - w).abs() > 1
                || ((actual.bottom - actual.top) - h).abs() > 1)
        {
            let _ = SetWindowPos(
                window.0,
                None,
                x,
                y,
                w,
                h,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
    Ok(())
}

/// What an [`ensure_zorder`] call actually needs to change.
/// Pure decision (no Win32 types) so it is unit-testable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ZorderPlan {
    move_resize: bool,
    reorder: bool,
    show: bool,
}

/// `None` = already exactly right: caller must not touch the window
/// at all. Re-asserting position/z-order/visibility on a timer with
/// an unconditional `SetWindowPos(SWP_SHOWWINDOW)` churns
/// WM_WINDOWPOSCHANGED/WM_SHOWWINDOW through Explorer/DWM every
/// call and fights overlays such as Win+Shift+S; a correct surface
/// needs zero mutation.
fn zorder_plan(rect_ok: bool, zorder_ok: bool, visible: bool) -> Option<ZorderPlan> {
    let plan = ZorderPlan {
        move_resize: !rect_ok,
        reorder: !zorder_ok,
        show: !visible,
    };
    (plan.move_resize || plan.reorder || plan.show).then_some(plan)
}

/// Screen rect `(left, top, right, bottom)` matches `bounds` (±1px
/// DPI rounding, same tolerance as [`slot_healthy`]).
fn rect_matches(rect: (i32, i32, i32, i32), bounds: Bounds) -> bool {
    let (left, top, right, bottom) = rect;
    (left - bounds.x).abs() <= 1
        && (top - bounds.y).abs() <= 1
        && (right - bounds.x.saturating_add(bounds.width as i32)).abs() <= 1
        && (bottom - bounds.y.saturating_add(bounds.height as i32)).abs() <= 1
}

/// Re-assert Z-order + physical bounds after ShowWindow.
///
/// No-op (returns `false`, zero window mutation — reads only) when
/// the surface is already visible, at `bounds`, and in its slot:
/// immediately below `SHELLDLL_DefView` (Raised) or topmost child
/// of WorkerW. Otherwise issues exactly one `SetWindowPos` with
/// minimal flags: `SWP_SHOWWINDOW` only when hidden, `SWP_NOMOVE|
/// SWP_NOSIZE` when bounds already match, `SWP_NOZORDER` when
/// layering already matches, always `SWP_NOACTIVATE|
/// SWP_NOSENDCHANGING` (no WM_WINDOWPOSCHANGING round-trip).
/// Returns `true` iff a `SetWindowPos` was issued, so the caller
/// can log corrections (and only corrections).
///
/// A wrong parent is *not* fixed here (that is `attach`'s job, and
/// [`slot_healthy`] reports it): returns `false` without touching
/// a window that is no longer in the desktop slot.
pub fn ensure_zorder(window: &Window, slot: DesktopSlot, bounds: Bounds) -> bool {
    // SAFETY: read-only hierarchy/rect/z-order queries, then at most
    // one SetWindowPos on our own child.
    unsafe {
        let parent = slot.hwnd();
        if !IsWindow(Some(window.0)).as_bool() || GetAncestor(window.0, GA_PARENT) != parent {
            return false;
        }
        let mut origin = POINT::default();
        if !ClientToScreen(parent, &mut origin).as_bool() {
            return false;
        }
        // Desired insert-after + whether we are already there:
        // Raised = previous sibling is the icon layer; WorkerW =
        // no previous sibling (topmost child).
        let prev = GetWindow(window.0, GW_HWNDPREV).unwrap_or(HWND(null_mut()));
        let (insert_after, zorder_ok) = match slot {
            DesktopSlot::WorkerW(_) => (HWND_TOP, prev.0.is_null()),
            DesktopSlot::Raised { .. } => {
                match FindWindowExW(Some(parent), None, w!("SHELLDLL_DefView"), None) {
                    Ok(icons) => (icons, prev == icons),
                    Err(_) => return false,
                }
            }
        };
        let mut rect = RECT::default();
        let rect_ok = GetWindowRect(window.0, &mut rect).is_ok()
            && rect_matches((rect.left, rect.top, rect.right, rect.bottom), bounds);
        let visible = IsWindowVisible(window.0).as_bool();
        let Some(plan) = zorder_plan(rect_ok, zorder_ok, visible) else {
            return false; // already correct: no churn, esp. under overlays
        };
        let mut flags = SWP_NOACTIVATE | SWP_NOSENDCHANGING;
        if !plan.move_resize {
            flags |= SWP_NOMOVE | SWP_NOSIZE;
        }
        if !plan.reorder {
            flags |= SWP_NOZORDER;
        }
        if plan.show {
            flags |= SWP_SHOWWINDOW;
        }
        SetWindowPos(
            window.0,
            Some(insert_after),
            bounds.x - origin.x,
            bounds.y - origin.y,
            bounds.width as i32,
            bounds.height as i32,
            flags,
        )
        .is_ok()
    }
}

/// Diagnostics: Progman children in z-order (top first).
pub fn dump_children(parent: HWND, label: &str) {
    unsafe {
        println!("diag[{label}] parent={:#x}", parent.0 as isize);
        let mut cur = GetWindow(parent, GW_CHILD);
        let mut i = 0;
        while let Ok(hwnd) = cur {
            let mut buf = [0u16; 64];
            let len = GetClassNameW(hwnd, &mut buf) as usize;
            let class = String::from_utf16_lossy(&buf[..len]);
            let mut r = RECT::default();
            let _ = GetWindowRect(hwnd, &mut r);
            println!("diag[{label}] #{i} {:#x} class={class} visible={} rect=({},{})-({},{}) style={:#x} exstyle={:#x}",
                hwnd.0 as isize, IsWindowVisible(hwnd).as_bool(), r.left, r.top, r.right, r.bottom,
                GetWindowLongW(hwnd, GWL_STYLE), GetWindowLongW(hwnd, GWL_EXSTYLE));
            i += 1;
            if i > 20 { break; }
            cur = GetWindow(hwnd, GW_HWNDNEXT);
        }
    }
}

/// Watchdog check: still attached, visible, exact bounds, correctly
/// layered below icons. False → daemon re-attaches or restores.
pub fn slot_healthy(slot: DesktopSlot, window: &Window, bounds: Bounds) -> bool {
    // SAFETY: read-only hierarchy/bounds/Z-order checks.
    unsafe {
        let parent = slot.hwnd();
        if !IsWindow(Some(parent)).as_bool() || !IsWindowVisible(parent).as_bool() {
            return false;
        }
        if GetAncestor(window.0, GA_PARENT) != parent || !IsWindowVisible(window.0).as_bool() {
            return false;
        }
        let mut rect = RECT::default();
        if GetWindowRect(window.0, &mut rect).is_err() {
            return false;
        }
        let expected_right = bounds.x.saturating_add(bounds.width as i32);
        let expected_bottom = bounds.y.saturating_add(bounds.height as i32);
        if (rect.left - bounds.x).abs() > 1
            || (rect.top - bounds.y).abs() > 1
            || (rect.right - expected_right).abs() > 1
            || (rect.bottom - expected_bottom).abs() > 1
        {
            return false;
        }
        if let DesktopSlot::Raised {
            hwnd: parent,
            expect_worker,
        } = slot
        {
            let (prog_w, prog_h) = window_size(parent);
            let has_worker = progman_worker_behind_icons(
                parent,
                (prog_w * 9 / 10).max(320),
                (prog_h * 9 / 10).max(240),
            )
            .is_some();
            if expect_worker != has_worker {
                return false;
            }
            let Ok(icons) = FindWindowExW(Some(parent), None, w!("SHELLDLL_DefView"), None) else {
                return false;
            };
            let mut next = GetWindow(icons, GW_HWNDNEXT);
            while let Ok(hwnd) = next {
                if hwnd == window.0 {
                    return true;
                }
                let mut class_buf = [0u16; 64];
                let len = GetClassNameW(hwnd, &mut class_buf) as usize;
                if len > 0 && String::from_utf16_lossy(&class_buf[..len]) == "WorkerW" {
                    return false;
                }
                next = GetWindow(hwnd, GW_HWNDNEXT);
            }
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn span_unions_displays_with_negative_origin() {
        let a = Bounds {
            x: -1920,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let b = Bounds {
            x: 0,
            y: -200,
            width: 2560,
            height: 1440,
        };
        assert_eq!(
            span(&[a, b]),
            Some(Bounds {
                x: -1920,
                y: -200,
                width: 4480,
                height: 1440
            })
        );
        assert_eq!(span(&[]), None);
    }

    #[test]
    fn zorder_plan_is_noop_when_already_correct() {
        // The screenshot-overlay case: correct surface, timer tick,
        // zero window mutation.
        assert_eq!(zorder_plan(true, true, true), None);
        assert_eq!(
            zorder_plan(true, true, false),
            Some(ZorderPlan {
                move_resize: false,
                reorder: false,
                show: true
            })
        );
        assert_eq!(
            zorder_plan(false, true, true),
            Some(ZorderPlan {
                move_resize: true,
                reorder: false,
                show: false
            })
        );
        assert_eq!(
            zorder_plan(true, false, true),
            Some(ZorderPlan {
                move_resize: false,
                reorder: true,
                show: false
            })
        );
    }

    #[test]
    fn rect_matches_within_one_pixel() {
        let bounds = Bounds {
            x: -1920,
            y: 0,
            width: 1920,
            height: 1080,
        };
        assert!(rect_matches((-1920, 0, 0, 1080), bounds));
        assert!(rect_matches((-1919, 1, 1, 1079), bounds));
        assert!(!rect_matches((-1900, 0, 0, 1080), bounds));
        assert!(!rect_matches((-1920, 0, 0, 900), bounds));
    }
}

/// The WorkerW child behind DefView (Raised layout), if present.
pub fn worker_hwnd(slot: DesktopSlot) -> Option<HWND> {
    match slot {
        DesktopSlot::WorkerW(hwnd) => Some(hwnd),
        DesktopSlot::Raised { hwnd: progman, .. } => unsafe {
            let (w, h) = window_size(progman);
            progman_worker_behind_icons(progman, (w * 9 / 10).max(320), (h * 9 / 10).max(240))
        },
    }
}

/// Alternative attach: parent surface INSIDE WorkerW (classic
/// technique). v4 test variant if Raised Progman-child D3D surface
/// still does not show on hk-pc.
pub fn attach_inside_workerw(window: &Window, slot: DesktopSlot, bounds: Bounds) -> Result<()> {
    let worker = worker_hwnd(slot)
        .ok_or_else(|| unsupported("no WorkerW to parent inside"))?;
    unsafe {
        let mut origin = POINT::default();
        if !ClientToScreen(worker, &mut origin).as_bool() {
            return Err(unsupported("WorkerW disappeared"));
        }
        SetParent(window.0, Some(worker))
            .map_err(|e| unsupported(format!("SetParent inside WorkerW: {e}")))?;
        SetWindowPos(
            window.0,
            Some(HWND_TOP),
            bounds.x - origin.x,
            bounds.y - origin.y,
            bounds.width as i32,
            bounds.height as i32,
            SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )
        .map_err(|e| unsupported(e.to_string()))?;
    }
    Ok(())
}

/// Show D3D surface without GDI fill (swapchain presents frames).
/// No-op (returns `false`) when already visible — no redundant
/// ShowWindow/WM_SHOWWINDOW churn under overlays.
pub fn show_surface(window: &Window) -> bool {
    unsafe {
        let style = GetWindowLongW(window.0, GWL_STYLE);
        if style & WS_VISIBLE.0 as i32 != 0 && IsWindowVisible(window.0).as_bool() {
            return false;
        }
        if style & WS_VISIBLE.0 as i32 == 0 {
            SetWindowLongW(window.0, GWL_STYLE, style | WS_VISIBLE.0 as i32);
        }
        let _ = ShowWindow(window.0, SW_SHOWNOACTIVATE);
        true
    }
}
