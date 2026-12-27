//! HK Live Wallpaper v8 — Windows app (egui studio GUI + tray + engine).
//!
//! v3's hand-rolled GDI owner-draw GUI broke on hk-pc (white window,
//! blank thumbnails, missing button labels). Root cause: v3 leaked a
//! GDI brush on every `FillRect` — the header gradient alone created
//! one brush per pixel column per paint (~1000/paint, never deleted),
//! exhausting the per-process GDI object quota (~10000) within a few
//! paints; after that CreateSolidBrush/font/pen creation fails and
//! Windows paints default white with no labels. Synchronous shell
//! thumbnail extraction on the UI thread starved paint further.
//!
//! v4 replaces the GUI with an egui/eframe dark gallery in the spirit
//! of the M7Wall studio (dark palette, gallery cards in a ScrollArea,
//! Segoe UI), with HK ink/orange/purple/teal branding. Studio style
//! patterns adapted from M7Wall (MIT, see THIRD-PARTY-NOTICES.md);
//! no M7 code is run or copied wholesale.
//!
//! Threading (engine behaviour preserved from v3, hardened):
//! - GUI thread: eframe/egui window only. Close hides to tray.
//! - Engine thread: own hidden tray window + 16 ms timer + message
//!   loop; owns DesktopVideo/shell attach/restore point exactly like
//!   v3's timer did, so playback ticks even while the GUI is hidden.
//! - Thumbnail worker: IShellItemImageFactory extraction off the UI
//!   thread; GUI uploads a few textures per frame, gradient+filename
//!   fallback card until/if a thumbnail arrives (never white blank).
//! - Browse: two explicit pickers (video file OR folder) on a spawned
//!   thread; a picked file also becomes the selected card.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontFamily, FontId, Layout, Mesh, Painter,
    Pos2, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, TextWrapMode, Ui, UiBuilder,
    pos2, vec2,
};
use hk_core::traits::WallpaperHost;
use hk_host_windows::video::{DesktopVideo, DrawStatus, MediaRuntime};
use hk_host_windows::{restore, shell, WindowsHost};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetMonitorInfoW, GetObjectW,
    MonitorFromWindow, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, HBITMAP,
    MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL, THREAD_PRIORITY_BELOW_NORMAL};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ,
};
use windows::Win32::UI::Shell::{
    SHCreateItemFromParsingName, Shell_NotifyIconW, ShellExecuteW, IShellItemImageFactory,
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, SIIGBF_BIGGERSIZEOK,
    SIIGBF_THUMBNAILONLY, SIIGBF_WIDETHUMBNAILS,
};
use windows::Win32::UI::WindowsAndMessaging::*;

const TRAY_MSG: u32 = WM_APP + 20;
const MENU_OPEN: usize = 201;
const MENU_PLAY: usize = 202;
const MENU_STOP: usize = 203;
const MENU_EXIT: usize = 205;
const EXTS: &[&str] = &["mp4", "mov", "mkv", "webm", "m4v", "avi", "wmv"];

// HK palette on M7-like dark (M7 studio: TEXT #f7f5fd, ACCENT #9c5aff,
// window_fill #1c192a — adapted here to HK ink + orange/purple/teal).
const INK: Color32 = Color32::from_rgb(0x0b, 0x0e, 0x14);
const WINDOW: Color32 = Color32::from_rgb(0x0b, 0x0e, 0x14);
const PANEL: Color32 = Color32::from_rgb(0x13, 0x18, 0x22);
const CARD: Color32 = Color32::from_rgb(0x17, 0x1e, 0x2a);
const TEXT: Color32 = Color32::from_rgb(0xf7, 0xf5, 0xfd);
const MUTED: Color32 = Color32::from_rgb(0xa9, 0xa9, 0xbd);
const EDGE: Color32 = Color32::from_rgb(0x26, 0x30, 0x40);
const ORANGE: Color32 = Color32::from_rgb(0xe8, 0x7a, 0x1f);
const PURPLE: Color32 = Color32::from_rgb(0x9c, 0x5a, 0xff);
const TEAL: Color32 = Color32::from_rgb(0x2e, 0xc9, 0xb8);
const DARK_ON_ACCENT: Color32 = Color32::from_rgb(0x14, 0x14, 0x14);

fn set_thread_priority(above: bool) {
    unsafe { let _ = SetThreadPriority(GetCurrentThread(), if above { THREAD_PRIORITY_ABOVE_NORMAL } else { THREAD_PRIORITY_BELOW_NORMAL }); }
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
fn app_dir() -> PathBuf {
    let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    PathBuf::from(base).join("HKLiveWallpaper")
}
pub fn log(msg: &str) {
    let dir = app_dir();
    let _ = std::fs::create_dir_all(&dir);
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("app.log"))
    {
        let _ = writeln!(f, "[{secs}] {msg}");
    }
}
fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        log(&format!("PANIC: {info}"));
        let dir = app_dir();
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("crash.log"), format!("{info}\n"));
    }));
}
pub fn alloc_console() {
    unsafe {
        let _ = windows::Win32::System::Console::AllocConsole();
    }
}

#[derive(Clone)]
struct Config {
    folder: String,
    pause_fullscreen: bool,
    last: String,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            folder: r"E:\HKMedia\LiveWallpaper".into(),
            pause_fullscreen: true,
            last: String::new(),
        }
    }
}
fn config_path() -> PathBuf {
    app_dir().join("config.txt")
}
fn load_config() -> Config {
    let mut c = Config::default();
    if let Ok(text) = std::fs::read_to_string(config_path()) {
        for line in text.lines() {
            if let Some((k, v)) = line.split_once('=') {
                match k.trim() {
                    "folder" => c.folder = v.trim().into(),
                    "pause_fullscreen" => c.pause_fullscreen = v.trim() == "1",
                    "last" => c.last = v.trim().into(),
                    _ => {}
                }
            }
        }
    }
    c
}
fn save_config(c: &Config) {
    let p = config_path();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(
        p,
        format!(
            "folder={}\npause_fullscreen={}\nlast={}\n",
            c.folder,
            if c.pause_fullscreen { 1 } else { 0 },
            c.last
        ),
    );
}

fn scan_library(folder: &str) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>, depth: u32) {
        if depth > 4 {
            return;
        }
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out, depth + 1);
                } else if p
                    .extension()
                    .and_then(|x| x.to_str())
                    .map(|x| EXTS.contains(&x.to_ascii_lowercase().as_str()))
                    .unwrap_or(false)
                {
                    out.push(p);
                }
            }
        }
    }
    let root = PathBuf::from(folder);
    let mut files = Vec::new();
    if root.is_file() {
        files.push(root);
    } else {
        walk(&root, &mut files, 0);
    }
    files.sort();
    files
}

fn autostart_enabled() -> bool {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Run"),
            Some(0),
            KEY_READ,
            &mut key,
        )
        .is_err()
        {
            return false;
        }
        let ok = RegQueryValueExW(key, w!("HKLiveWallpaper"), None, None, None, None).is_ok();
        let _ = RegCloseKey(key);
        ok
    }
}
fn set_autostart(on: bool) -> Result<(), String> {
    unsafe {
        let mut key = HKEY::default();
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Run"),
            Some(0),
            KEY_SET_VALUE,
            &mut key,
        )
        .ok()
        .map_err(|e| e.to_string())?;
        let res = if on {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let cmd = format!("\"{}\" --app --autostart-play", exe.display());
            let data: Vec<u16> = cmd.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = std::slice::from_raw_parts(data.as_ptr() as *const u8, data.len() * 2);
            RegSetValueExW(key, w!("HKLiveWallpaper"), Some(0), REG_SZ, Some(bytes))
                .ok()
                .map_err(|e| e.to_string())
        } else {
            let _ = RegDeleteValueW(key, w!("HKLiveWallpaper"));
            Ok(())
        };
        let _ = RegCloseKey(key);
        res
    }
}

fn foreground_is_fullscreen() -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_invalid() {
            return false;
        }
        // Our own GUI/tray/surface windows never count.
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        if pid == std::process::id() {
            return false;
        }
        let mut buf = [0u16; 64];
        let len = GetClassNameW(fg, &mut buf).max(0) as usize;
        let class = String::from_utf16_lossy(&buf[..len]);
        // Screenshot overlays (Win+Shift+S / Snipping Tool) cover the
        // whole screen but must NEVER pause/crash the wallpaper.
        let lower = class.to_ascii_lowercase();
        if matches!(
            class.as_str(),
            "Progman"
                | "WorkerW"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "HKLiveWallpaperFrame"
                | "ScreenClippingHost"
                | "SnippingTool"
                | "SnipperToolbar"
                | "Microsoft-Windows-SnipperToolbar"
        ) || lower.contains("snip")
            || lower.contains("screenclipping")
        {
            return false;
        }
        let mut tbuf = [0u16; 128];
        let tlen = GetWindowTextW(fg, &mut tbuf).max(0) as usize;
        let title = String::from_utf16_lossy(&tbuf[..tlen]).to_ascii_lowercase();
        if title.contains("snipping") || title.contains("screen clipping") {
            return false;
        }
        let mut r = RECT::default();
        if GetWindowRect(fg, &mut r).is_err() {
            return false;
        }
        let mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(mon, &mut info).as_bool() {
            return false;
        }
        let m = info.rcMonitor;
        r.left <= m.left + 2 && r.top <= m.top + 2 && r.right >= m.right - 2 && r.bottom >= m.bottom - 2
    }
}

/// State shared between GUI thread, engine thread and tray.
struct Shared {
    config: Mutex<Config>,
    status: Mutex<String>,
    playing: AtomicBool,
    paused_fs: AtomicBool,
    current_path: Mutex<Option<String>>,
    allow_close: AtomicBool,
    ctx: Mutex<Option<egui::Context>>,
}
impl Shared {
    fn set_status(&self, text: impl Into<String>) {
        *self.status.lock().unwrap() = text.into();
    }
    fn status(&self) -> String {
        self.status.lock().unwrap().clone()
    }
    fn save_config(&self) {
        save_config(&self.config.lock().unwrap());
    }
    fn show_gui(&self) {
        if let Some(ctx) = self.ctx.lock().unwrap().as_ref() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            ctx.request_repaint();
        }
    }
    fn close_gui(&self) {
        self.allow_close.store(true, Ordering::SeqCst);
        if let Some(ctx) = self.ctx.lock().unwrap().as_ref() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            ctx.request_repaint();
        }
    }
}

enum Cmd {
    SetLibrary(Vec<PathBuf>),
    Play(usize),
    PlayCurrent,
    Next,
    Stop,
    Exit,
}

// ---------------------------------------------------------------- engine
/// Playback engine on its own thread (v3 timer logic, unchanged
/// behaviour): play_index auto-skips failed files, fullscreen pause
/// debounced with snipping exclusion, draw faults absorbed/recreated,
/// instant restore on Stop/Exit.
struct Engine {
    shared: Arc<Shared>,
    files: Vec<PathBuf>,
    current: Option<usize>,
    events: Option<shell::Events>,
    surface: Option<shell::Window>,
    video: Option<DesktopVideo>,
    slot: Option<shell::DesktopSlot>,
    bounds: Option<shell::Bounds>,
    restore_point: Option<restore::RestorePoint>,
    runtime: Option<MediaRuntime>,
    tick: u64,
    paused_fs: bool,
    draw_errors: u32,
    recoveries: u32,
    fs_streak: u32,
    resume_streak: u32,
}
impl Engine {
    fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            files: Vec::new(),
            current: None,
            events: None,
            surface: None,
            video: None,
            slot: None,
            bounds: None,
            restore_point: None,
            runtime: None,
            tick: 0,
            paused_fs: false,
            draw_errors: 0,
            recoveries: 0,
            fs_streak: 0,
            resume_streak: 0,
        }
    }
    fn stop(&mut self, restore_static: bool) {
        self.video = None;
        self.surface = None;
        self.slot = None;
        self.paused_fs = false;
        self.shared.playing.store(false, Ordering::SeqCst);
        self.shared.paused_fs.store(false, Ordering::SeqCst);
        if restore_static {
            if let Some(mut point) = self.restore_point.take() {
                let _ = point.restore();
            }
        }
    }
    fn play_index(&mut self, start: usize) {
        if self.files.is_empty() {
            self.shared
                .set_status("Library is empty — Browse and pick a video.");
            return;
        }
        self.video = None;
        self.surface = None;
        if self.restore_point.is_none() {
            self.restore_point = Some(restore::RestorePoint::capture());
        }
        if self.runtime.is_none() {
            match MediaRuntime::start() {
                Ok(r) => self.runtime = Some(r),
                Err(e) => {
                    self.shared.set_status(format!("Media Foundation failed: {e}"));
                    return;
                }
            }
        }
        if self.events.is_none() {
            match shell::Events::new() {
                Ok(e) => self.events = Some(e),
                Err(e) => {
                    self.shared.set_status(format!("Events window failed: {e}"));
                    return;
                }
            }
        }
        let slot = match shell::ensure_desktop_slot() {
            Ok(s) => s,
            Err(e) => {
                self.shared.set_status(format!("Desktop slot failed: {e}"));
                return;
            }
        };
        let displays = match WindowsHost::new().displays() {
            Ok(d) if !d.is_empty() => d,
            _ => {
                self.shared.set_status("No displays reported by Windows.");
                return;
            }
        };
        let d = displays.iter().find(|d| d.primary).unwrap_or(&displays[0]);
        let bounds = shell::Bounds {
            x: d.x,
            y: d.y,
            width: d.width,
            height: d.height,
        };
        let events_hwnd = self.events.as_ref().unwrap().window.0;
        let mut last_err = String::new();
        for attempt in 0..self.files.len().min(8) {
            let idx = (start + attempt) % self.files.len();
            let file = self.files[idx].clone();
            let surface = match shell::wallpaper_window(events_hwnd, bounds) {
                Ok(s) => s,
                Err(e) => {
                    last_err = e.to_string();
                    break;
                }
            };
            if let Err(e) = shell::attach(&surface, slot, bounds) {
                last_err = e.to_string();
                break;
            }
            shell::show_surface(&surface);
            shell::ensure_zorder(&surface, slot, bounds);
            shell::pump();
            match DesktopVideo::new(surface.0, bounds.width, bounds.height, &file) {
                Ok(video) => {
                    self.surface = Some(surface);
                    self.video = Some(video);
                    self.slot = Some(slot);
                    self.bounds = Some(bounds);
                    self.current = Some(idx);
                    self.paused_fs = false;
                    self.draw_errors = 0;
                    {
                        let mut cfg = self.shared.config.lock().unwrap();
                        cfg.last = file.display().to_string();
                        save_config(&cfg);
                    }
                    *self.shared.current_path.lock().unwrap() =
                        Some(file.display().to_string());
                    self.shared.playing.store(true, Ordering::SeqCst);
                    self.shared.paused_fs.store(false, Ordering::SeqCst);
                    log(&format!("playing {}", file.display()));
                    self.shared.set_status(format!(
                        "▶ Playing {} behind icons (cover-fit, muted). Close hides to tray.",
                        file.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    ));
                    return;
                }
                Err(e) => {
                    last_err = format!("{}: {e}", file.display());
                    drop(surface);
                }
            }
        }
        self.stop(true);
        self.shared.set_status(format!("Could not play: {last_err}"));
    }
    fn play_current(&mut self) {
        if self.files.is_empty() {
            self.shared.set_status("Library is empty — open the app and pick a folder.");
            return;
        }
        let idx = self.current.unwrap_or_else(|| {
            let last = self.shared.config.lock().unwrap().last.clone();
            self.files
                .iter()
                .position(|f| f.display().to_string() == last)
                .unwrap_or(0)
        });
        self.play_index(idx);
    }
    fn next(&mut self) {
        if self.files.is_empty() {
            return;
        }
        let idx = self
            .current
            .map(|c| (c + 1) % self.files.len())
            .unwrap_or(0);
        self.play_index(idx);
    }
    fn on_tick(&mut self) {
        self.tick += 1;
        if self.video.is_none() {
            return;
        }
        // Fullscreen pause, debounced ~1s each way; screenshot
        // overlays excluded in foreground_is_fullscreen.
        let pause_fs = self.shared.config.lock().unwrap().pause_fullscreen;
        if pause_fs && self.tick % 20 == 0 {
            let fs = foreground_is_fullscreen();
            if fs && !self.paused_fs {
                self.fs_streak += 1;
                self.resume_streak = 0;
                if self.fs_streak >= 3 {
                    self.paused_fs = true;
                    self.shared.paused_fs.store(true, Ordering::SeqCst);
                    log("paused: fullscreen app");
                    self.shared
                        .set_status("⏸ Paused — fullscreen app in front. Resumes after.");
                }
            } else if !fs && self.paused_fs {
                self.resume_streak += 1;
                self.fs_streak = 0;
                if self.resume_streak >= 2 {
                    self.paused_fs = false;
                    self.shared.paused_fs.store(false, Ordering::SeqCst);
                    log("resumed after fullscreen");
                    if let Some(idx) = self.current {
                        let name = self.files[idx]
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        self.shared
                            .set_status(format!("▶ Playing {name} behind icons."));
                    }
                }
            } else {
                self.fs_streak = 0;
                self.resume_streak = 0;
            }
        }
        if !pause_fs && self.paused_fs {
            self.paused_fs = false;
            self.shared.paused_fs.store(false, Ordering::SeqCst);
        }
        if self.paused_fs {
            return;
        }
        if self.tick % 300 == 0 {
            if let (Some(surface), Some(slot), Some(bounds)) =
                (&self.surface, self.slot, self.bounds)
            {
                if shell::ensure_zorder(surface, slot, bounds) {
                    log("z-order corrected");
                }
            }
        }
        // Screenshot-crash fault tolerance: occluded/still-drawing/
        // mode-change statuses are absorbed, recoverable faults
        // recreate playback (max 5), fatal faults stop + restore.
        let mut recreate: Option<usize> = None;
        let mut fatal: Option<String> = None;
        if let Some(video) = &mut self.video {
            match video.draw_status() {
                Ok(DrawStatus::Presented | DrawStatus::NoNewFrame) => {
                    self.draw_errors = 0;
                    self.recoveries = 0;
                }
                Ok(status) => {
                    self.draw_errors += 1;
                    if self.draw_errors == 1 {
                        log(&format!("draw status {status:?} (absorbed, wallpaper stays)"));
                    }
                }
                Err(fault) if fault.is_recoverable() && self.recoveries < 5 => {
                    log(&format!("recoverable video fault: {fault}"));
                    self.recoveries += 1;
                    self.draw_errors = 0;
                    log(&format!("recreating playback (try {})", self.recoveries));
                    recreate = self.current;
                }
                Err(fault) => {
                    fatal = Some(format!(
                        "Playback fault: {fault} — stopped, desktop restored. "
                    ));
                }
            }
        }
        if let Some(idx) = recreate {
            self.play_index(idx);
        } else if let Some(msg) = fatal {
            log(&msg);
            self.stop(true);
            self.shared.set_status(msg);
        }
    }
    fn handle(&mut self, cmd: Cmd) -> bool {
        // Returns false when the engine loop should exit.
        match cmd {
            Cmd::SetLibrary(files) => {
                // Keep current pointing at the same file if it survives.
                let cur_path = self
                    .current
                    .and_then(|i| self.files.get(i))
                    .map(|p| p.display().to_string());
                self.files = files;
                self.current = cur_path.and_then(|p| {
                    self.files.iter().position(|f| f.display().to_string() == p)
                });
                true
            }
            Cmd::Play(idx) => {
                self.play_index(idx);
                true
            }
            Cmd::PlayCurrent => {
                self.play_current();
                true
            }
            Cmd::Next => {
                self.next();
                true
            }
            Cmd::Stop => {
                self.stop(true);
                self.shared.set_status("Stopped — static wallpaper restored.");
                true
            }
            Cmd::Exit => {
                self.stop(true);
                log("exit: desktop restored");
                false
            }
        }
    }
}

// ------------------------------------------------------------------- tray
thread_local! {
    static TRAY_TX: std::cell::RefCell<Option<mpsc::Sender<Cmd>>> =
        const { std::cell::RefCell::new(None) };
    static TRAY_SHARED: std::cell::RefCell<Option<Arc<Shared>>> =
        const { std::cell::RefCell::new(None) };
}
fn tray_send(cmd: Cmd) {
    TRAY_TX.with(|t| {
        if let Some(tx) = t.borrow().as_ref() {
            let _ = tx.send(cmd);
        }
    });
}
fn tray_menu(hwnd: HWND) {
    unsafe {
        let menu = CreatePopupMenu().unwrap_or_default();
        let _ = AppendMenuW(menu, MF_STRING, MENU_OPEN, w!("Open HK Live Wallpaper"));
        let _ = AppendMenuW(menu, MF_STRING, MENU_PLAY, w!("Set wallpaper"));
        let _ = AppendMenuW(menu, MF_STRING, MENU_STOP, w!("Remove wallpaper"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, MENU_EXIT, w!("Exit"));
        let mut pt = windows::Win32::Foundation::POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            Some(0),
            hwnd,
            None,
        );
        let _ = DestroyMenu(menu);
        // Standard tray-menu dismissal fix.
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        match cmd.0 as usize {
            MENU_OPEN => TRAY_SHARED.with(|s| {
                if let Some(shared) = s.borrow().as_ref() {
                    shared.show_gui();
                }
            }),
            MENU_PLAY => tray_send(Cmd::PlayCurrent),
            MENU_STOP => tray_send(Cmd::Stop),
            MENU_EXIT => tray_send(Cmd::Exit),
            _ => {}
        }
    }
}
unsafe extern "system" fn tray_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let run = || -> LRESULT {
        match msg {
            TRAY_MSG => {
                let event = (lparam.0 & 0xffff) as u32;
                if event == WM_RBUTTONUP {
                    tray_menu(hwnd);
                } else if event == WM_LBUTTONDBLCLK {
                    TRAY_SHARED.with(|s| {
                        if let Some(shared) = s.borrow().as_ref() {
                            shared.show_gui();
                        }
                    });
                }
                LRESULT(0)
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    };
    match std::panic::catch_unwind(run) {
        Ok(r) => r,
        Err(_) => {
            log("recovered from panic in tray_proc");
            LRESULT(0)
        }
    }
}
fn add_tray(hwnd: HWND) -> bool {
    unsafe {
        // H logo icon shipped beside the exe; fallback to stock.
        let ico = std::env::current_exe().ok()
            .and_then(|e| e.parent().map(|d| d.join("HKLiveWallpaper.ico")))
            .filter(|f| f.exists());
        let icon = match ico {
            Some(f) => {
                let path = wide(&f.display().to_string());
                LoadImageW(None, PCWSTR(path.as_ptr()), IMAGE_ICON, 32, 32, LR_LOADFROMFILE)
                    .map(|h| HICON(h.0)).unwrap_or_else(|_| LoadIconW(None, IDI_APPLICATION).unwrap_or_default())
            }
            None => LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
        };
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: TRAY_MSG,
            hIcon: icon,
            ..Default::default()
        };
        let tip = wide("HK Live Wallpaper");
        let n = tip.len().min(127);
        nid.szTip[..n].copy_from_slice(&tip[..n]);
        Shell_NotifyIconW(NIM_ADD, &nid).as_bool()
    }
}
fn remove_tray(hwnd: HWND) {
    unsafe {
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            ..Default::default()
        };
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

/// Tray thread ONLY: modal TrackPopupMenu lives here, never on the
/// playback thread (v4 lag: opening tray froze background video).
fn tray_thread(shared: Arc<Shared>, tx: mpsc::Sender<Cmd>) {
    set_thread_priority(false);
    TRAY_TX.with(|t| *t.borrow_mut() = Some(tx));
    TRAY_SHARED.with(|s| *s.borrow_mut() = Some(shared.clone()));
    let hwnd = unsafe {
        let module = GetModuleHandleW(None).unwrap_or_default();
        RegisterClassW(&WNDCLASSW { hInstance: module.into(), lpfnWndProc: Some(tray_proc), lpszClassName: w!("HKLiveWallpaperTrayV6"), ..Default::default() });
        CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("HKLiveWallpaperTrayV6"), w!("HK Live Wallpaper"), WS_POPUP, 0, 0, 0, 0, None, None, Some(module.into()), None).unwrap_or_default()
    };
    let tray_added = !hwnd.is_invalid() && add_tray(hwnd);
    log(&format!("tray thread up, tray_added={tray_added}"));
    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    if tray_added { remove_tray(hwnd); }
    unsafe { let _ = DestroyWindow(hwnd); }
    log("tray thread down");
}

/// Playback thread ONLY: above-normal priority, precise 8ms pacing,
/// no tray/menu/GUI work. Present is non-blocking (DO_NOT_WAIT,
/// sync interval 0) so screenshot/tray overlays cannot stall it.
fn engine_thread(shared: Arc<Shared>, rx: mpsc::Receiver<Cmd>) {
    set_thread_priority(true);
    log("engine thread up (playback only, above-normal)");
    let mut engine = Engine::new(shared.clone());
    let mut exit = false;
    while !exit {
        let frame_start = std::time::Instant::now();
        while let Ok(cmd) = rx.try_recv() {
            let is_exit = matches!(cmd, Cmd::Exit);
            let keep = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| engine.handle(cmd))).unwrap_or_else(|_| { log("recovered from panic in engine command"); !is_exit });
            if !keep { exit = true; }
        }
        if !exit {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| engine.on_tick())).map_err(|_| log("recovered from panic in engine tick"));
        }
        // Pump this thread's window messages (surface/events) without blocking.
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        let elapsed = frame_start.elapsed();
        let target = Duration::from_millis(8);
        if elapsed < target { std::thread::sleep(target - elapsed); }
    }
    engine.stop(true);
    shared.close_gui();
    log("engine thread down");
}

// ------------------------------------------------------------- thumbnails
struct ThumbReq {
    gen: u64,
    idx: usize,
    path: PathBuf,
}
struct ThumbResp {
    gen: u64,
    idx: usize,
    image: Option<(usize, usize, Vec<u8>)>, // w, h, RGBA
}

/// Shell thumbnail HBITMAP -> RGBA pixels (GetDIBits, top-down 32bpp).
fn hbitmap_to_rgba(bmp: HBITMAP) -> Option<(usize, usize, Vec<u8>)> {
    unsafe {
        let mut bm = BITMAP::default();
        if GetObjectW(
            bmp.into(),
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut bm as *mut _ as *mut _),
        ) == 0
        {
            return None;
        }
        let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
        if w <= 0 || h <= 0 || w > 1024 || h > 1024 {
            return None;
        }
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return None;
        }
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: 0, // BI_RGB
                ..Default::default()
            },
            ..Default::default()
        };
        let mut px = vec![0u8; (w * h * 4) as usize];
        let lines = GetDIBits(
            dc,
            bmp,
            0,
            h as u32,
            Some(px.as_mut_ptr() as *mut _),
            &mut info,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(dc);
        if lines == 0 {
            return None;
        }
        // BGRA -> RGBA; shell video thumbs are opaque, force alpha.
        for chunk in px.chunks_exact_mut(4) {
            chunk.swap(0, 2);
            chunk[3] = 255;
        }
        Some((w as usize, h as usize, px))
    }
}
fn thumb_cache_path(path: &Path) -> PathBuf {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut h = DefaultHasher::new();
    path.hash(&mut h);
    if let Ok(m) = std::fs::metadata(path) { m.len().hash(&mut h); if let Ok(t)=m.modified(){ t.hash(&mut h);} }
    app_dir().join("thumbs").join(format!("{:016x}.rgba", h.finish()))
}
fn extract_thumb(path: &Path) -> Option<(usize, usize, Vec<u8>)> {
    let cache = thumb_cache_path(path);
    if let Ok(raw) = std::fs::read(&cache) {
        if raw.len() > 8 {
            let w = u32::from_le_bytes(raw[0..4].try_into().unwrap()) as usize;
            let h = u32::from_le_bytes(raw[4..8].try_into().unwrap()) as usize;
            if w>0 && h>0 && raw.len() == 8 + w*h*4 { return Some((w,h,raw[8..].to_vec())); }
        }
    }
    let path_w = wide(&path.display().to_string());
    let bmp = unsafe {
        SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(PCWSTR(path_w.as_ptr()), None)
            .ok()
            .and_then(|f| {
                f.GetImage(
                    SIZE { cx: 320, cy: 180 },
                    SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK | SIIGBF_WIDETHUMBNAILS,
                )
                .ok()
            })
    }?;
    let img = hbitmap_to_rgba(bmp);
    unsafe { let _ = DeleteObject(bmp.into()); }
    if let Some((w,h,px)) = &img {
        if let Some(dir)=cache.parent(){ let _=std::fs::create_dir_all(dir); }
        let mut raw=Vec::with_capacity(8+px.len());
        raw.extend_from_slice(&(*w as u32).to_le_bytes()); raw.extend_from_slice(&(*h as u32).to_le_bytes()); raw.extend_from_slice(px);
        let _=std::fs::write(&cache, raw);
    }
    img
}
fn thumb_worker(rx: mpsc::Receiver<ThumbReq>, tx: mpsc::Sender<ThumbResp>) {
    set_thread_priority(false);
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    while let Ok(req) = rx.recv() {
        let image = std::panic::catch_unwind(|| extract_thumb(&req.path))
            .unwrap_or_else(|_| {
                log("recovered from panic in thumbnail extraction");
                None
            });
        if tx
            .send(ThumbResp {
                gen: req.gen,
                idx: req.idx,
                image,
            })
            .is_err()
        {
            break;
        }
    }
    unsafe {
        CoUninitialize();
    }
}

// ------------------------------------------------- studio style (adapted
// from M7Wall crates/studio/src/style.rs, MIT — see notices)
fn apply_style(ctx: &egui::Context) {
    // Segoe UI from the Windows fonts folder, like M7 studio.
    if let Some(windows_dir) = std::env::var_os("WINDIR") {
        if let Ok(font) = std::fs::read(PathBuf::from(windows_dir).join("Fonts/segoeui.ttf")) {
            let mut fonts = egui::FontDefinitions::default();
            fonts.font_data.insert(
                "Segoe UI".into(),
                std::sync::Arc::new(egui::FontData::from_owned(font)),
            );
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, "Segoe UI".into());
            ctx.set_fonts(fonts);
        }
    }
    let mut style = (*ctx.global_style()).clone();
    style.visuals = egui::Visuals::dark();
    style.visuals.override_text_color = Some(TEXT);
    style.visuals.panel_fill = Color32::TRANSPARENT;
    style.visuals.window_fill = WINDOW;
    style.visuals.extreme_bg_color = PANEL;
    style.visuals.selection.bg_fill = Color32::from_rgb(0x70, 0x33, 0xc1);
    style.visuals.widgets.inactive.bg_fill = CARD;
    style.visuals.widgets.inactive.weak_bg_fill = CARD;
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, EDGE);
    style.visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(0x2c, 0x33, 0x3d);
    style.visuals.widgets.active.bg_fill = Color32::from_rgb(0x35, 0x3d, 0x49);
    // HK house rule: rectangular, curved ~12px, no pills.
    for w in [
        &mut style.visuals.widgets.noninteractive,
        &mut style.visuals.widgets.inactive,
        &mut style.visuals.widgets.hovered,
        &mut style.visuals.widgets.active,
        &mut style.visuals.widgets.open,
    ] {
        w.corner_radius = CornerRadius::same(12);
    }
    style.spacing.item_spacing = vec2(8.0, 8.0);
    style.spacing.button_padding = vec2(10.0, 6.0);
    ctx.set_global_style(style);
}
fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}
fn text(p: &Painter, at: Pos2, align: Align2, label: &str, size: f32, color: Color32) {
    p.text(at, align, label, FontId::new(size, FontFamily::Proportional), color);
}
fn clipped_text(p: &Painter, r: Rect, label: &str, size: f32, color: Color32) {
    let galley = p.layout_job(egui::text::LayoutJob {
        wrap: egui::text::TextWrapping {
            max_width: r.width(),
            max_rows: 1,
            break_anywhere: true,
            overflow_character: Some('…'),
        },
        ..egui::text::LayoutJob::simple_singleline(
            label.into(),
            FontId::proportional(size),
            color,
        )
    });
    p.galley(pos2(r.left(), r.center().y - galley.size().y * 0.5), galley, color);
}
fn panel(p: &Painter, r: Rect, radius: u8, fill: Color32) {
    p.rect(r, radius, fill, Stroke::new(1.0, EDGE), StrokeKind::Inside);
}
/// Soft dark background with purple/orange/teal glows (M7 mesh idea,
/// HK colours).
fn background(p: &Painter, r: Rect) { p.rect_filled(r, 0, INK); }
/// Horizontal orange -> purple -> teal gradient (header rule, card
/// fallback). Mesh, so no GDI-style handle leak is possible.
fn gradient_h(p: &Painter, r: Rect, radius: u8) {
    let stops = [ORANGE, PURPLE, TEAL];
    let mut mesh = Mesh::default();
    const STEPS: u32 = 24;
    for i in 0..=STEPS {
        let t = i as f32 / STEPS as f32;
        let (a, b, u) = if t < 0.5 {
            (stops[0], stops[1], t * 2.0)
        } else {
            (stops[1], stops[2], (t - 0.5) * 2.0)
        };
        let lerp = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * u) as u8;
        let c = Color32::from_rgb(lerp(a.r(), b.r()), lerp(a.g(), b.g()), lerp(a.b(), b.b()));
        // Inset top/bottom rows a touch so the mesh stays inside the
        // rounded corners of the shape drawn beneath it.
        let inset = if radius > 0 { 2.0 } else { 0.0 };
        mesh.colored_vertex(pos2(r.left() + t * r.width(), r.top() + inset), c);
        mesh.colored_vertex(pos2(r.left() + t * r.width(), r.bottom() - inset), c);
        if i < STEPS {
            let idx = i * 2;
            mesh.add_triangle(idx, idx + 1, idx + 2);
            mesh.add_triangle(idx + 1, idx + 3, idx + 2);
        }
    }
    p.add(egui::Shape::mesh(mesh));
}
#[derive(Clone, Copy, PartialEq)]
enum Icon {
    Play,
    Stop,
    Folder,
    Check,
}
/// Kubai-style drawn glyphs via egui painter shapes (no emoji, no
/// icon font dependency): soft shapes, one family.
fn draw_icon(p: &Painter, icon: Icon, c: Pos2, color: Color32) {
    let stroke = Stroke::new(2.0, color);
    match icon {
        Icon::Play => {
            p.add(egui::Shape::convex_polygon(
                vec![
                    pos2(c.x - 5.0, c.y - 8.0),
                    pos2(c.x - 5.0, c.y + 8.0),
                    pos2(c.x + 9.0, c.y),
                ],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Stop => {
            // Remove glyph: circle + X.
            p.circle_stroke(c, 9.0, stroke);
            p.line_segment([pos2(c.x-4.5,c.y-4.5),pos2(c.x+4.5,c.y+4.5)], stroke);
            p.line_segment([pos2(c.x+4.5,c.y-4.5),pos2(c.x-4.5,c.y+4.5)], stroke);
        }
        Icon::Folder => {
            // Gallery/layers glyph (Browse): back card + front card + sun.
            p.rect_stroke(rect(c.x - 11.0, c.y - 10.0, 16.0, 13.0), 3, Stroke::new(1.6, color), StrokeKind::Inside);
            p.rect(rect(c.x - 5.0, c.y - 4.0, 17.0, 14.0), 3, Color32::from_rgb(0x1d,0x25,0x33), Stroke::new(1.8, color), StrokeKind::Inside);
            p.circle_filled(pos2(c.x + 6.0, c.y), 2.2, color);
            p.add(egui::Shape::convex_polygon(vec![pos2(c.x-3.0,c.y+8.0),pos2(c.x+2.0,c.y+2.0),pos2(c.x+6.0,c.y+6.0),pos2(c.x+8.0,c.y+4.0),pos2(c.x+10.0,c.y+8.0)], color, Stroke::NONE));
        }
        Icon::Check => {
            p.add(egui::Shape::line(
                vec![
                    pos2(c.x - 6.0, c.y),
                    pos2(c.x - 2.0, c.y + 5.0),
                    pos2(c.x + 7.0, c.y - 6.0),
                ],
                Stroke::new(2.4, color),
            ));
        }
    }
}
#[derive(Clone, Copy, PartialEq)]
enum Tone {
    Primary,
    Neutral,
}
/// Rectangular curved (12px) button, icon + always-visible label.
fn button(ui: &mut Ui, r: Rect, label: &str, icon: Icon, tone: Tone) -> egui::Response {
    let resp = ui.interact(r, ui.scope_id().with(("btn", label)), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    let p = ui.painter();
    let fill = match (tone, resp.hovered(), resp.is_pointer_button_down_on()) {
        (Tone::Primary, _, true) => Color32::from_rgb(0xc9, 0x64, 0x16),
        (Tone::Primary, true, _) => Color32::from_rgb(0xf5, 0x8a, 0x2e),
        (Tone::Primary, _, _) => ORANGE,
        (Tone::Neutral, _, true) => Color32::from_rgb(0x35, 0x3d, 0x49),
        (Tone::Neutral, true, _) => Color32::from_rgb(0x2c, 0x33, 0x3d),
        (Tone::Neutral, _, _) => PANEL,
    };
    p.rect(
        r,
        12,
        fill,
        Stroke::new(1.0, if tone == Tone::Primary { ORANGE } else { EDGE }),
        StrokeKind::Inside,
    );
    let fg = if tone == Tone::Primary { DARK_ON_ACCENT } else { TEXT };
    let icon_color = if tone == Tone::Primary { DARK_ON_ACCENT } else { ORANGE };
    let label_w = p
        .layout_no_wrap(label.to_string(), FontId::proportional(14.5), fg)
        .size()
        .x;
    let total = 20.0 + 7.0 + label_w;
    let x = r.center().x - total / 2.0;
    draw_icon(p, icon, pos2(x + 10.0, r.center().y), icon_color);
    text(p, pos2(x + 27.0, r.center().y), Align2::LEFT_CENTER, label, 14.5, fg);
    resp
}
/// Checkbox-style toggle button (square box, no pill switch).
fn toggle_button(ui: &mut Ui, r: Rect, label: &str, on: bool) -> egui::Response {
    let resp = ui.interact(r, ui.scope_id().with(("tgl", label)), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, label));
    let p = ui.painter();
    p.rect(
        r,
        12,
        if resp.hovered() {
            Color32::from_rgb(0x2c, 0x33, 0x3d)
        } else {
            PANEL
        },
        Stroke::new(1.0, EDGE),
        StrokeKind::Inside,
    );
    let box_r = rect(r.left() + 12.0, r.center().y - 9.0, 18.0, 18.0);
    p.rect(
        box_r,
        5,
        if on { ORANGE } else { CARD },
        Stroke::new(1.0, if on { ORANGE } else { EDGE }),
        StrokeKind::Inside,
    );
    if on {
        draw_icon(p, Icon::Check, box_r.center(), DARK_ON_ACCENT);
    }
    text(
        p,
        pos2(r.left() + 40.0, r.center().y),
        Align2::LEFT_CENTER,
        label,
        14.0,
        TEXT,
    );
    resp
}
fn child(ui: &mut Ui, r: Rect, id: &str) -> Ui {
    let mut child = ui.new_child(
        UiBuilder::new()
            .id_salt(id)
            .max_rect(r)
            .layout(Layout::top_down(Align::Min)),
    );
    child.set_clip_rect(ui.clip_rect().intersect(r));
    child.style_mut().wrap_mode = Some(TextWrapMode::Truncate);
    child
}

// -------------------------------------------------------------------- GUI
struct Gui {
    shared: Arc<Shared>,
    tx: mpsc::Sender<Cmd>,
    files: Vec<PathBuf>,
    sizes: Vec<f64>,
    selected: usize,
    folder_edit: String,
    autostart: bool,
    thumbs: Vec<Option<egui::TextureHandle>>,
    thumb_state: Vec<u8>, // 0 = not requested, 1 = requested, 2 = done/failed
    thumb_gen: u64,
    thumb_req: mpsc::Sender<ThumbReq>,
    thumb_resp: mpsc::Receiver<ThumbResp>,
    browse_resp: mpsc::Receiver<Option<(PathBuf, Option<PathBuf>)>>,
    browse_tx: mpsc::Sender<Option<(PathBuf, Option<PathBuf>)>>,
    browsing: bool,
    logo_tex: Option<egui::TextureHandle>,
}
impl Gui {
    fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
    }
    fn refresh_library(&mut self) {
        let folder = self.shared.config.lock().unwrap().folder.clone();
        self.files = scan_library(&folder);
        self.sizes = self.files.iter().map(|f| std::fs::metadata(f).map(|m| m.len() as f64 / 1_048_576.0).unwrap_or(0.0)).collect();
        self.thumb_gen += 1;
        self.thumbs = (0..self.files.len()).map(|_| None).collect();
        self.thumb_state = vec![0; self.files.len()];
        let last = self.shared.config.lock().unwrap().last.clone();
        self.selected = self
            .files
            .iter()
            .position(|f| f.display().to_string() == last)
            .unwrap_or(0);
        log(&format!("library: {} files in {}", self.files.len(), folder));
        self.send(Cmd::SetLibrary(self.files.clone()));
        if self.files.is_empty() {
            self.shared.set_status(format!(
                "No videos in {folder} — Browse to a folder with mp4/mov/mkv/webm."
            ));
        } else if !self.shared.playing.load(Ordering::SeqCst) {
            self.shared.set_status(format!(
                "{} wallpapers ready — double-click a card or Set wallpaper.  Made with ❤️ by HotShells WSP",
                self.files.len()
            ));
        }
    }
    fn poll_thumbs(&mut self, ctx: &egui::Context) {
        // Upload a few finished thumbnails per frame; request a few
        // more. Extraction happens on the worker thread.
        let mut uploaded = 0;
        while uploaded < 2 {
            match self.thumb_resp.try_recv() {
                Ok(resp) => {
                    if resp.gen != self.thumb_gen || resp.idx >= self.files.len() {
                        continue;
                    }
                    self.thumb_state[resp.idx] = 2;
                    if let Some((w, h, px)) = resp.image {
                        let img = egui::ColorImage::from_rgba_unmultiplied([w, h], &px);
                        self.thumbs[resp.idx] = Some(ctx.load_texture(
                            format!("hk-thumb-{}-{}", resp.gen, resp.idx),
                            img,
                            egui::TextureOptions::LINEAR,
                        ));
                        uploaded += 1;
                    }
                }
                Err(_) => break,
            }
        }
        let mut requested = 0;
        for i in 0..self.files.len() {
            if requested >= 2 {
                break;
            }
            if self.thumb_state[i] == 0 {
                self.thumb_state[i] = 1;
                let _ = self.thumb_req.send(ThumbReq {
                    gen: self.thumb_gen,
                    idx: i,
                    path: self.files[i].clone(),
                });
                requested += 1;
            }
        }
    }
    fn poll_browse(&mut self) {
        if let Ok(picked) = self.browse_resp.try_recv() {
            self.browsing = false;
            match picked {
                Some((folder, file)) => {
                    let folder = folder.display().to_string();
                    log(&format!("browse: picked {folder}"));
                    self.folder_edit = folder.clone();
                    self.shared.config.lock().unwrap().folder = folder;
                    self.shared.save_config();
                    self.refresh_library();
                    if let Some(file) = file {
                        if let Some(i) = self.files.iter().position(|f| f == &file) {
                            self.selected = i;
                        }
                    }
                }
                None => log("browse: cancelled"),
            }
        }
    }
    fn start_browse(&mut self, folder_mode: bool) {
        if self.browsing {
            return;
        }
        self.browsing = true;
        log(if folder_mode { "browse: opening folder picker" } else { "browse: opening video picker" });
        let tx = self.browse_tx.clone();
        let start = self.folder_edit.clone();
        std::thread::spawn(move || {
            let picked = std::panic::catch_unwind(|| {
                let mut dialog = rfd::FileDialog::new().set_title(if folder_mode {
                    "Choose your live wallpaper folder"
                } else {
                    "Choose a live wallpaper video"
                });
                if !folder_mode {
                    dialog = dialog.add_filter("Live wallpapers", &["mp4","mov","mkv","webm","m4v","avi","wmv"]);
                }
                if Path::new(&start).is_dir() {
                    dialog = dialog.set_directory(&start);
                }
                if folder_mode {
                    dialog.pick_folder().map(|d| (d, None))
                } else {
                    dialog.pick_file().and_then(|f| { let d=f.parent()?.to_path_buf(); Some((d, Some(f))) })
                }
            })
            .unwrap_or_else(|_| {
                log("browse: picker panicked, absorbed");
                None
            });
            let _ = tx.send(picked);
        });
    }
    fn header(&mut self, ui: &mut Ui, bounds: Rect) {
        let p = ui.painter();
        let head = rect(bounds.left(), bounds.top(), bounds.width(), 62.0);
        p.rect_filled(head, 0, Color32::from_black_alpha(70));
        // Logo mark: orange rounded square + dark play triangle.
        let logo = rect(bounds.left() + 18.0, bounds.top() + 12.0, 40.0, 40.0);
        p.rect(logo, 12, ORANGE, Stroke::new(1.0, ORANGE), StrokeKind::Inside);
        draw_icon(p, Icon::Play, logo.center(), DARK_ON_ACCENT);
        text(
            p,
            pos2(bounds.left() + 72.0, bounds.top() + 24.0),
            Align2::LEFT_CENTER,
            "HK Live Wallpaper",
            24.0,
            TEXT,
        );
        text(
            p,
            pos2(bounds.left() + 72.0, bounds.top() + 48.0),
            Align2::LEFT_CENTER,
            "HotShells  ·  cover-fit, muted, behind your icons  ·  v8",
            13.0,
            MUTED,
        );
        // H logo top-right (where LIVE badge was): click -> site.
        if self.logo_tex.is_none() {
            let img = egui::ColorImage::from_rgba_unmultiplied([128,128], include_bytes!("../assets/hk-logo-128.rgba"));
            self.logo_tex = Some(ui.ctx().load_texture("hk-logo", img, egui::TextureOptions::LINEAR));
        }
        let logo_r = rect(bounds.right() - 66.0, bounds.top() + 8.0, 48.0, 48.0);
        let resp = ui.interact(logo_r, ui.scope_id().with("hk_logo_link"), Sense::click());
        if let Some(tex) = &self.logo_tex {
            egui::Image::new((tex.id(), logo_r.size())).fit_to_exact_size(logo_r.size()).paint_at(ui, logo_r);
        }
        if resp.hovered() { ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand); }
        let resp = resp.on_hover_text("heshamkholef.com");
        if resp.clicked() {
            unsafe {
                let url = wide("https://www.heshamkholef.com");
                let _ = ShellExecuteW(None, w!("open"), PCWSTR(url.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOW);
            }
        }
        gradient_h(p, rect(bounds.left(), bounds.top() + 62.0, bounds.width(), 4.0), 0);
    }
    fn gallery(&mut self, ui: &mut Ui, area: Rect) {
        if self.files.is_empty() {
            let p = ui.painter();
            panel(p, area.shrink(4.0), 12, PANEL);
            text(
                p,
                area.center() + vec2(0.0, -14.0),
                Align2::CENTER_CENTER,
                "No wallpapers here yet",
                18.0,
                TEXT,
            );
            text(
                p,
                area.center() + vec2(0.0, 14.0),
                Align2::CENTER_CENTER,
                "Browse to your live wallpaper folder (mp4 / mov / mkv / webm).",
                13.5,
                MUTED,
            );
            return;
        }
        let current_path = self.shared.current_path.lock().unwrap().clone();
        let playing = self.shared.playing.load(Ordering::SeqCst);
        let mut grid = child(ui, area, "hk_gallery");
        ScrollArea::vertical()
            .auto_shrink([false; 2])
            .max_height(area.height())
            .show(&mut grid, |ui| {
                let gap = 14.0;
                let avail = ui.available_width() - 8.0;
                let cols = (((avail + gap) / (252.0 + gap)).floor() as usize).max(1);
                let card_w = (avail - gap * (cols - 1) as f32) / cols as f32;
                let thumb_h = card_w * 0.52;
                let card_h = thumb_h + 58.0;
                let rows = self.files.len().div_ceil(cols);
                let (allocated, _) = ui.allocate_exact_size(
                    vec2(avail, rows as f32 * (card_h + gap)),
                    Sense::hover(),
                );
                let mut clicked: Option<usize> = None;
                let mut double_clicked: Option<usize> = None;
                for (i, file) in self.files.iter().enumerate() {
                    let row = (i / cols) as f32;
                    let col = (i % cols) as f32;
                    let card = Rect::from_min_size(
                        allocated.min + vec2(col * (card_w + gap), row * (card_h + gap)),
                        vec2(card_w, card_h),
                    );
                    if card.bottom() < ui.clip_rect().top() - card_h
                        || card.top() > ui.clip_rect().bottom() + card_h
                    {
                        continue; // off-screen: skip paint (scroll stays smooth)
                    }
                    let card_ui = child(ui, card, &format!("hk_card_{i}"));
                    let resp = card_ui.interact(
                        card,
                        card_ui.scope_id().with("card"),
                        Sense::click(),
                    );
                    if resp.double_clicked() {
                        double_clicked = Some(i);
                    } else if resp.clicked() {
                        clicked = Some(i);
                    }
                    let selected = i == self.selected;
                    let is_live = playing
                        && current_path.as_deref() == Some(file.display().to_string().as_str());
                    let p = card_ui.painter();
                    panel(p, card, 12, CARD);
                    if selected {
                        p.rect_stroke(card, 12, Stroke::new(2.5, ORANGE), StrokeKind::Inside);
                        p.rect_stroke(
                            card.shrink(4.0),
                            9,
                            Stroke::new(1.0, PURPLE),
                            StrokeKind::Inside,
                        );
                    } else if resp.hovered() {
                        p.rect_stroke(
                            card,
                            12,
                            Stroke::new(1.0, EDGE),
                            StrokeKind::Inside,
                        );
                    }
                    let thumb = rect(card.left() + 8.0, card.top() + 8.0, card_w - 16.0, thumb_h);
                    match self.thumbs.get(i).and_then(|t| t.as_ref()) {
                        Some(tex) => {
                            egui::Image::new((tex.id(), thumb.size()))
                                .corner_radius(CornerRadius::same(9))
                                .fit_to_exact_size(thumb.size())
                                .paint_at(&card_ui, thumb);
                        }
                        None => {
                            // Fallback: sunset gradient + play glyph +
                            // filename. Never a white blank card.
                            p.rect_filled(thumb, 9, PURPLE);
                            gradient_h(p, thumb, 9);
                            p.rect_filled(thumb, 9, Color32::from_black_alpha(90));
                            draw_icon(p, Icon::Play, thumb.center() + vec2(0.0, -12.0), TEXT);
                            let name = file
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            clipped_text(
                                p,
                                rect(thumb.left() + 10.0, thumb.bottom() - 30.0, thumb.width() - 20.0, 20.0),
                                &name,
                                12.0,
                                TEXT,
                            );
                        }
                    }
                    if is_live {
                        let badge = rect(card.left() + 14.0, card.top() + 14.0, 66.0, 24.0);
                        p.rect(badge, 8, ORANGE, Stroke::new(1.0, ORANGE), StrokeKind::Inside);
                        p.circle_filled(
                            pos2(badge.left() + 13.0, badge.center().y),
                            3.5,
                            DARK_ON_ACCENT,
                        );
                        text(
                            p,
                            pos2(badge.left() + 22.0, badge.center().y),
                            Align2::LEFT_CENTER,
                            "LIVE",
                            12.0,
                            DARK_ON_ACCENT,
                        );
                    }
                    let name = file
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    clipped_text(
                        p,
                        rect(card.left() + 12.0, thumb.bottom() + 8.0, card_w - 24.0, 20.0),
                        &name,
                        13.5,
                        if selected { TEXT } else { MUTED },
                    );
                    let ext = file
                        .extension()
                        .map(|e| e.to_string_lossy().to_uppercase())
                        .unwrap_or_default();
                    let size_mb = self.sizes.get(i).copied().unwrap_or(0.0);
                    text(
                        p,
                        pos2(card.left() + 12.0, thumb.bottom() + 40.0),
                        Align2::LEFT_CENTER,
                        &format!("{ext} · {size_mb:.1} MB"),
                        11.5,
                        MUTED,
                    );
                }
                if let Some(i) = clicked {
                    self.selected = i;
                }
                if let Some(i) = double_clicked {
                    self.selected = i;
                    self.send(Cmd::Play(i));
                }
            });
    }
}
impl eframe::App for Gui {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // Close button hides to tray; wallpaper keeps playing.
        if ctx.input(|i| i.viewport().close_requested())
            && !self.shared.allow_close.load(Ordering::SeqCst)
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            self.shared
                .set_status("Hidden to tray — right-click tray icon to Open/Remove/Exit.");
            log("gui hidden to tray");
        }
        self.poll_thumbs(&ctx);
        self.poll_browse();
        ctx.request_repaint_after(Duration::from_millis(400));

        let bounds = ui.max_rect();
        background(ui.painter(), bounds);
        self.header(ui, bounds);
        let (x, w, h) = (bounds.left(), bounds.width(), bounds.height());
        let top = bounds.top();

        // Folder bar.
        let edit_rect = rect(x + 20.0, top + 78.0, w - 478.0, 36.0);
        let mut edit_ui = child(ui, edit_rect, "hk_folder_edit");
        let edit_resp = edit_ui.add_sized(
            edit_rect.size(),
            egui::TextEdit::singleline(&mut self.folder_edit)
                .hint_text(r"E:\HKMedia\LiveWallpaper")
                .font(FontId::proportional(14.0)),
        );
        if edit_resp.lost_focus() && ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
            let folder = self.folder_edit.trim().to_string();
            if !folder.is_empty() {
                self.shared.config.lock().unwrap().folder = folder;
                self.shared.save_config();
                self.refresh_library();
            }
        }
        if button(ui, rect(x + w - 448.0, top + 78.0, 210.0, 36.0),
            if self.browsing { "…" } else { "Select a photo/video" }, Icon::Play, Tone::Neutral).clicked() {
            self.start_browse(false);
        }
        if button(ui, rect(x + w - 228.0, top + 78.0, 208.0, 36.0),
            if self.browsing { "…" } else { "Select a folder" }, Icon::Folder, Tone::Neutral).clicked() {
            self.start_browse(true);
        }
        // Gallery.
        let gallery_area = rect(x + 16.0, top + 126.0, w - 32.0, h - 126.0 - 118.0);
        self.gallery(ui, gallery_area);

        // Control row.
        let cy = top + h - 104.0;
        if button(ui, rect(x + 20.0, cy, 190.0, 42.0), "Set wallpaper", Icon::Play, Tone::Primary)
            .clicked()
            && !self.files.is_empty()
        {
            self.send(Cmd::Play(self.selected.min(self.files.len() - 1)));
        }
        if button(ui, rect(x + 222.0, cy, 210.0, 42.0), "Remove wallpaper", Icon::Stop, Tone::Neutral)
            .clicked()
        {
            self.send(Cmd::Stop);
        }
        if toggle_button(
            ui,
            rect(x + 444.0, cy, 202.0, 42.0),
            "Start with Windows",
            self.autostart,
        )
        .clicked()
        {
            let on = !autostart_enabled();
            match set_autostart(on) {
                Ok(()) => {
                    self.autostart = on;
                    self.shared.set_status(if on {
                        "Autostart ON — plays last wallpaper at sign-in."
                    } else {
                        "Autostart OFF."
                    });
                }
                Err(e) => self.shared.set_status(format!("Autostart failed: {e}")),
            }
        }
        let pause_fs = self.shared.config.lock().unwrap().pause_fullscreen;
        if toggle_button(
            ui,
            rect(x + 658.0, cy, 222.0, 42.0),
            "Pause on fullscreen",
            pause_fs,
        )
        .clicked()
        {
            let on = !pause_fs;
            self.shared.config.lock().unwrap().pause_fullscreen = on;
            self.shared.save_config();
            self.shared.set_status(if on {
                "Pause on fullscreen ON (screenshot tool never pauses)."
            } else {
                "Pause on fullscreen OFF."
            });
        }

        // Status line.
        let status = self.shared.status();
        let mut status_ui = child(
            ui,
            rect(x + 20.0, top + h - 52.0, w - 40.0, 36.0),
            "hk_status",
        );
        status_ui.label(RichText::new(status).size(13.5).color(MUTED));
    }
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [
            INK.r() as f32 / 255.0,
            INK.g() as f32 / 255.0,
            INK.b() as f32 / 255.0,
            1.0,
        ]
    }
}

pub fn run(autoplay: bool) -> Result<(), String> {
    install_panic_hook();
    log(&format!("HK Live Wallpaper v6 starting (autoplay={autoplay})"));
    let config = load_config();
    if restore::has_persisted_original() {
        // Previous run crashed mid-play: put the true original back
        // before anything else, then clear the recovery state.
        let mut point = restore::RestorePoint::capture();
        match point.restore() {
            Ok(()) => log("crash recovery: original static wallpaper restored"),
            Err(e) => log(&format!("crash recovery restore failed: {e}")),
        }
    }
    let shared = Arc::new(Shared {
        config: Mutex::new(config),
        status: Mutex::new("Starting…".into()),
        playing: AtomicBool::new(false),
        paused_fs: AtomicBool::new(false),
        current_path: Mutex::new(None),
        allow_close: AtomicBool::new(false),
        ctx: Mutex::new(None),
    });
    let (cmd_tx, cmd_rx) = mpsc::channel::<Cmd>();
    let engine = {
        let shared = shared.clone();
        std::thread::spawn(move || engine_thread(shared, cmd_rx))
    };
    {
        let shared = shared.clone();
        let tx = cmd_tx.clone();
        std::thread::spawn(move || tray_thread(shared, tx));
    }
    set_thread_priority(false); // GUI below playback
    let (thumb_req_tx, thumb_req_rx) = mpsc::channel::<ThumbReq>();
    let (thumb_resp_tx, thumb_resp_rx) = mpsc::channel::<ThumbResp>();
    std::thread::spawn(move || thumb_worker(thumb_req_rx, thumb_resp_tx));
    let (browse_tx, browse_rx) = mpsc::channel::<Option<(PathBuf, Option<PathBuf>)>>();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("HK Live Wallpaper — HotShells")
            .with_inner_size([1060.0, 740.0])
            .with_min_inner_size([1060.0, 740.0])
            .with_max_inner_size([1060.0, 740.0])
            .with_resizable(false)
            .with_maximize_button(false)
            .with_icon(egui::IconData { rgba: include_bytes!("../assets/hk-logo-128.rgba").to_vec(), width: 128, height: 128 })
            .with_visible(!autoplay),
        // Glow (OpenGL) renderer: smaller than wgpu, cross-compiles
        // cleanly with cargo-zigbuild for x86_64-pc-windows-gnu.
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    let gui_shared = shared.clone();
    let exit_tx = cmd_tx.clone();
    let result = eframe::run_native(
        "HK Live Wallpaper",
        options,
        Box::new(move |cc| {
            apply_style(&cc.egui_ctx);
            *gui_shared.ctx.lock().unwrap() = Some(cc.egui_ctx.clone());
            let folder = gui_shared.config.lock().unwrap().folder.clone();
            let mut gui = Gui {
                shared: gui_shared.clone(),
                tx: cmd_tx.clone(),
                files: Vec::new(),
                sizes: Vec::new(),
                selected: 0,
                folder_edit: folder,
                autostart: autostart_enabled(),
                thumbs: Vec::new(),
                thumb_state: Vec::new(),
                thumb_gen: 0,
                thumb_req: thumb_req_tx,
                thumb_resp: thumb_resp_rx,
                browse_resp: browse_rx,
                browse_tx,
                browsing: false,
                logo_tex: None,
            };
            gui.refresh_library();
            if autoplay && !gui.files.is_empty() {
                // Autostart: GUI starts hidden, last wallpaper plays.
                gui.send(Cmd::Play(gui.selected));
            }
            Ok(Box::new(gui))
        }),
    );
    // GUI closed for real (Exit path; plain close hides to tray and
    // never reaches here): make sure engine stops + restores, then
    // wait for it so the desktop is back before the process ends.
    let _ = exit_tx.send(Cmd::Exit);
    let _ = engine.join();
    result.map_err(|e| e.to_string())
}
