//! Windows video wallpaper: Media Foundation decode into a D3D11
//! DXGI swapchain on the desktop surface.
//!
//! Adapted from M7Wall `crates/daemon/src/video.rs` (MIT,
//! © 2026 Minato Dev7 — see THIRD-PARTY-NOTICES.md), simplified for
//! HK: muted, looping, cover-fit (Fill) only — HK's cover rule.
//!
//! Why not GDI: live tests v1–v3 proved a GDI-painted Progman child
//! stays invisible on Win11 26300 Raised layout even when visible
//! and correctly z-ordered between DefView and WorkerW. M7 renders
//! via a `WS_EX_NOREDIRECTIONBITMAP` surface + DXGI swapchain;
//! DWM composites that above the WorkerW wallpaper layer.

use std::{
    os::windows::ffi::OsStrExt,
    path::Path,
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use hk_core::{Error, Result};
use windows::{
    core::{implement, Interface, BSTR, PCWSTR, PWSTR},
    Win32::{
        Foundation::{E_POINTER, HMODULE, HWND, RECT, RPC_E_CHANGED_MODE, S_FALSE, S_OK},
        Graphics::{
            Direct3D::{D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP},
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
        Media::MediaFoundation::*,
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_MULTITHREADED,
        },
        UI::Shell::UrlCreateFromPathW,
    },
};

fn unsupported(msg: impl Into<String>) -> Error {
    Error::Unsupported(msg.into())
}
fn map_err<E: std::fmt::Display>(e: E) -> Error {
    unsupported(e.to_string())
}

// ---------------------------------------------------------------------------
// Screenshot-overlay resilience (Win+Shift+S, lock screen, UAC secure
// desktop, display mode change).
//
// While the Snipping overlay is up the desktop surface is occluded and
// DWM may report still-drawing / mode-changing / no-desktop-access, MF
// may fail a transfer, and in the worst case the D3D device is reset.
// None of that may kill playback: the old code mapped every non-occluded
// HRESULT to a fatal error, so one screenshot stopped the wallpaper.
//
// Rules implemented below:
// * Occluded / still-drawing / mode-changing: skip the frame, keep the
//   last presented frame, retry next tick. Never escalates, however
//   long the overlay stays up (the user may take their time selecting).
// * Transient transfer/tick/present errors: skip + retry for
//   [`TRANSIENT_GRACE`]; only a streak longer than that is reported.
// * Device removed/reset/hung: typed [`VideoFault::DeviceLost`],
//   recoverable by dropping this `DesktopVideo` and creating a new one
//   on the same surface (parent owns that retry/backoff).
// * Everything else: typed fatal fault (same file would fail again).
// ---------------------------------------------------------------------------

/// How long consecutive transient errors are absorbed before
/// [`DesktopVideo::draw_status`] reports them. Long on purpose: a
/// Snipping-overlay selection can legitimately last tens of seconds,
/// and recreating the engine mid-overlay only adds churn. A genuinely
/// wedged device that never reports device-lost still recovers after
/// this, via the parent's recreate path.
pub const TRANSIENT_GRACE: Duration = Duration::from_secs(30);

/// Classification of an HRESULT from Present / TransferVideoFrame /
/// OnVideoStreamTick / GetBuffer. Pure (plain `u32` in, enum out) so
/// it is unit-testable without a GPU or a desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HresultClass {
    /// S_OK / S_FALSE.
    Success,
    /// Surface not visible right now (occluded, clipped, no desktop
    /// access, no redirection): skip frame, retry next tick, forever.
    Occluded,
    /// GPU still drawing the previous frame (DO_NOT_WAIT present).
    StillDrawing,
    /// Display mode is changing: skip frame, retry next tick.
    ModeChanging,
    /// D3D device removed/reset/hung or session lost: the only cure
    /// is a new device/engine/swapchain, i.e. a new `DesktopVideo`.
    DeviceLost,
    /// Possibly momentary (invalid-call race during occlusion,
    /// device locked, E_FAIL from MF during a mode switch, OOM):
    /// absorb for [`TRANSIENT_GRACE`], then report as recoverable.
    Transient,
    /// Anything else: recreating with the same file is not expected
    /// to help (codec/container/engine errors).
    Fatal,
}

/// Classify a raw HRESULT. Values are the documented DXGI/MF codes;
/// kept as literals so this stays free of Win32 types.
pub fn classify_hresult(code: u32) -> HresultClass {
    use HresultClass::*;
    match code {
        0x0000_0000 | 0x0000_0001 => Success, // S_OK, S_FALSE
        // DXGI_STATUS_OCCLUDED / _CLIPPED / _NO_REDIRECTION /
        // _NO_DESKTOP_ACCESS / _UNOCCLUDED / _PRESENT_REQUIRED
        0x087A_0001 | 0x087A_0002 | 0x087A_0004 | 0x087A_0005 | 0x087A_0009 | 0x087A_002F => {
            Occluded
        }
        // DXGI_ERROR_WAS_STILL_DRAWING, DXGI_STATUS_DDA_WAS_STILL_DRAWING
        0x887A_000A | 0x087A_000A => StillDrawing,
        // DXGI_STATUS_MODE_CHANGED / _MODE_CHANGE_IN_PROGRESS,
        // DXGI_ERROR_FRAME_STATISTICS_DISJOINT (stats discontinuity
        // after a mode switch; next present normally succeeds)
        0x087A_0007 | 0x087A_0008 | 0x887A_000B => ModeChanging,
        // DXGI_ERROR_DEVICE_REMOVED / _DEVICE_HUNG / _DEVICE_RESET /
        // _DRIVER_INTERNAL_ERROR / _ACCESS_LOST /
        // _SESSION_DISCONNECTED, MF_E_DXGI_NEW_VIDEO_DEVICE,
        // MF_E_DXGI_DEVICE_NOT_INITIALIZED
        0x887A_0005 | 0x887A_0006 | 0x887A_0007 | 0x887A_0020 | 0x887A_0026 | 0x887A_0028
        | 0x8004_1001 | 0x8004_1000 => DeviceLost,
        // DXGI_ERROR_INVALID_CALL (occlusion/resize race),
        // DXGI_ERROR_NOT_CURRENTLY_AVAILABLE,
        // MF_E_DXGI_VIDEO_DEVICE_LOCKED, MF_E_VIDEO_DEVICE_LOCKED,
        // E_FAIL, E_ABORT, E_OUTOFMEMORY, DXGI_ERROR_REMOTE_OUTOFMEMORY
        0x887A_0001 | 0x887A_0022 | 0x8004_1002 | 0xC00D_4E24 | 0x8000_4005 | 0x8000_4004
        | 0x8007_000E | 0x887A_0024 => Transient,
        _ => Fatal,
    }
}

/// Which step of a frame failed, for logging.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Tick,
    GetBuffer,
    Transfer,
    Present,
    TestPresent,
    Engine,
}

impl std::fmt::Display for Stage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Stage::Tick => "OnVideoStreamTick",
            Stage::GetBuffer => "GetBuffer",
            Stage::Transfer => "TransferVideoFrame",
            Stage::Present => "Present",
            Stage::TestPresent => "Present(TEST)",
            Stage::Engine => "media-engine event",
        })
    }
}

/// A playback failure the parent must act on. Transient/occluded
/// conditions never surface as a fault (see module rules above).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VideoFault {
    /// D3D device is gone. Drop this `DesktopVideo` and create a new
    /// one (same surface/file) after a short backoff. `reason` is
    /// `ID3D11Device::GetDeviceRemovedReason` when it reported one.
    DeviceLost {
        stage: Stage,
        code: u32,
        reason: Option<u32>,
    },
    /// Transient errors persisted past [`TRANSIENT_GRACE`]. Also
    /// recoverable by recreating, just not worth doing instantly.
    TransientExhausted {
        stage: Stage,
        code: u32,
        consecutive: u32,
        elapsed: Duration,
    },
    /// Fatal error; recreating with the same file is not expected to
    /// help. `message` carries the human-readable MF text when known.
    Fatal {
        stage: Stage,
        code: u32,
        message: String,
    },
}

impl VideoFault {
    /// True when dropping + recreating `DesktopVideo` may fix it.
    pub fn is_recoverable(&self) -> bool {
        matches!(
            self,
            VideoFault::DeviceLost { .. } | VideoFault::TransientExhausted { .. }
        )
    }
    pub fn code(&self) -> u32 {
        match self {
            VideoFault::DeviceLost { code, .. }
            | VideoFault::TransientExhausted { code, .. }
            | VideoFault::Fatal { code, .. } => *code,
        }
    }
    pub fn stage(&self) -> Stage {
        match self {
            VideoFault::DeviceLost { stage, .. }
            | VideoFault::TransientExhausted { stage, .. }
            | VideoFault::Fatal { stage, .. } => *stage,
        }
    }
}

impl std::fmt::Display for VideoFault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VideoFault::DeviceLost {
                stage,
                code,
                reason,
            } => {
                write!(f, "D3D device lost at {stage} (0x{code:08X}")?;
                if let Some(reason) = reason {
                    write!(f, ", removed-reason 0x{reason:08X}")?;
                }
                write!(f, ") — recreate DesktopVideo")
            }
            VideoFault::TransientExhausted {
                stage,
                code,
                consecutive,
                elapsed,
            } => write!(
                f,
                "transient {stage} error 0x{code:08X} persisted {consecutive} ticks / {:.1}s — recreate DesktopVideo",
                elapsed.as_secs_f32()
            ),
            VideoFault::Fatal {
                stage,
                code,
                message,
            } => write!(f, "fatal {stage} error 0x{code:08X}: {message}"),
        }
    }
}

impl std::error::Error for VideoFault {}

/// Outcome of one [`DesktopVideo::draw_status`] tick that did not
/// fault. Log transitions only — `Occluded` repeats every tick for
/// as long as an overlay/fullscreen app covers the desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawStatus {
    Presented,
    NoNewFrame,
    Occluded,
    StillDrawing,
    ModeChanging,
    /// A transient error was absorbed; still within grace.
    TransientSkipped {
        stage: Stage,
        code: u32,
        consecutive: u32,
    },
}

/// Consecutive-transient-error streak with injected clock (testable).
#[derive(Default)]
struct TransientStreak {
    since: Option<Instant>,
    count: u32,
}

impl TransientStreak {
    /// Record one transient error at `now`; returns
    /// (consecutive count, streak duration so far).
    fn record(&mut self, now: Instant) -> (u32, Duration) {
        let since = *self.since.get_or_insert(now);
        self.count = self.count.saturating_add(1);
        (self.count, now.saturating_duration_since(since))
    }
    fn clear(&mut self) {
        self.since = None;
        self.count = 0;
    }
    fn count(&self) -> u32 {
        self.count
    }
}

/// COM + Media Foundation lifetime guard. Drop after engines.
pub struct MediaRuntime {
    com_initialized: bool,
}

impl MediaRuntime {
    pub fn start() -> Result<Self> {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            let com_initialized = if hr == S_OK || hr == S_FALSE {
                true
            } else if hr == RPC_E_CHANGED_MODE {
                false
            } else {
                hr.ok().map_err(map_err)?;
                true
            };
            if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_FULL) {
                if com_initialized {
                    CoUninitialize();
                }
                return Err(map_err(e));
            }
            Ok(Self { com_initialized })
        }
    }
}

impl Drop for MediaRuntime {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            if self.com_initialized {
                CoUninitialize();
            }
        }
    }
}

#[derive(Default)]
struct EngineState {
    error: AtomicU32,
    error_kind: AtomicU32,
}

#[implement(IMFMediaEngineNotify)]
struct Notify(Arc<EngineState>);

impl IMFMediaEngineNotify_Impl for Notify_Impl {
    fn EventNotify(&self, event: u32, param1: usize, error: u32) -> windows::core::Result<()> {
        if event == MF_MEDIA_ENGINE_EVENT_ERROR.0 as u32 {
            self.0.error_kind.store(param1 as u32, Ordering::Release);
            self.0.error.store(error.max(1), Ordering::Release);
        }
        Ok(())
    }
}

fn mf_error(code: u32) -> String {
    match code {
        0xC00D_5212 => "MF missing decoder for this video (0xC00D5212) — HEVC/VP9/AV1 codec extension may be needed".into(),
        0xC00D_36C4 => "MF unsupported container or damaged file (0xC00D36C4)".into(),
        0xC00D_36B4 => "MF invalid/unsupported video stream (0xC00D36B4)".into(),
        _ => format!("MF could not play this file (0x{code:08X})"),
    }
}

unsafe fn try_device(
    driver: D3D_DRIVER_TYPE,
    flags: D3D11_CREATE_DEVICE_FLAG,
) -> Option<(ID3D11Device, ID3D11DeviceContext)> {
    let (mut device, mut context) = (None, None);
    unsafe {
        D3D11CreateDevice(
            None,
            driver,
            HMODULE::default(),
            flags,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
        .ok()?;
    }
    Some((device?, context?))
}

fn create_device() -> Result<(ID3D11Device, ID3D11DeviceContext, bool)> {
    let bgra_video = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
    let bgra = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
    for (driver, flags, warp) in [
        (D3D_DRIVER_TYPE_HARDWARE, bgra_video, false),
        (D3D_DRIVER_TYPE_HARDWARE, bgra, false),
        (D3D_DRIVER_TYPE_WARP, bgra_video, true),
        (D3D_DRIVER_TYPE_WARP, bgra, true),
    ] {
        if let Some((d, c)) = unsafe { try_device(driver, flags) } {
            return Ok((d, c, warp));
        }
    }
    Err(unsupported("no compatible D3D11 hardware or WARP device"))
}

fn file_url(path: &Path) -> Result<BSTR> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if wide.len() >= 259 {
        return Err(unsupported(format!(
            "video path too long for MF ({} chars)",
            wide.len()
        )));
    }
    let mut terminated = wide;
    terminated.push(0);
    let mut url = vec![0u16; terminated.len() * 9 + 64];
    let mut len = url.len() as u32;
    let first = unsafe {
        UrlCreateFromPathW(
            PCWSTR(terminated.as_ptr()),
            PWSTR(url.as_mut_ptr()),
            &mut len,
            0,
        )
    };
    if let Err(e) = first {
        if e.code() == E_POINTER {
            url.resize((len as usize).max(url.len() * 2) + 64, 0);
            len = url.len() as u32;
            unsafe {
                UrlCreateFromPathW(
                    PCWSTR(terminated.as_ptr()),
                    PWSTR(url.as_mut_ptr()),
                    &mut len,
                    0,
                )
                .map_err(map_err)?;
            }
        } else {
            return Err(map_err(e));
        }
    }
    let end = url.iter().position(|&c| c == 0).unwrap_or(url.len());
    Ok(BSTR::from_wide(&url[..end]))
}

struct Source {
    engine: IMFMediaEngine,
    device: ID3D11Device,
    #[allow(dead_code)]
    context: ID3D11DeviceContext,
    state: Arc<EngineState>,
    is_warp: bool,
}

impl Source {
    fn new(path: &Path) -> Result<Self> {
        unsafe {
            let (device, context, is_warp) = create_device()?;
            if let Ok(dxgi1) = device.cast::<IDXGIDevice1>() {
                let _ = dxgi1.SetMaximumFrameLatency(2);
            }
            if let Ok(lock) = device.cast::<ID3D11Multithread>() {
                let _ = lock.SetMultithreadProtected(true);
            }
            let (mut token, mut manager) = (0, None);
            MFCreateDXGIDeviceManager(&mut token, &mut manager).map_err(map_err)?;
            let manager = manager.ok_or_else(|| unsupported("missing DXGI device manager"))?;
            manager.ResetDevice(&device, token).map_err(map_err)?;
            let mut attributes = None;
            MFCreateAttributes(&mut attributes, 4).map_err(map_err)?;
            let attributes = attributes.ok_or_else(|| unsupported("missing MF attributes"))?;
            let state = Arc::new(EngineState::default());
            let notify: IMFMediaEngineNotify = Notify(state.clone()).into();
            attributes
                .SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)
                .map_err(map_err)?;
            attributes
                .SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &manager)
                .map_err(map_err)?;
            attributes
                .SetUINT32(
                    &MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT,
                    DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32,
                )
                .map_err(map_err)?;
            let factory: IMFMediaEngineClassFactory =
                CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)
                    .map_err(map_err)?;
            let engine = factory.CreateInstance(0, &attributes).map_err(map_err)?;
            let source = Self {
                engine,
                device,
                context,
                state,
                is_warp,
            };
            source.engine.SetMuted(true).map_err(map_err)?;
            source.engine.SetLoop(true).map_err(map_err)?;
            source.engine.SetSource(&file_url(path)?).map_err(map_err)?;
            source.engine.Play().map_err(map_err)?;
            Ok(source)
        }
    }

    fn error_code(&self) -> Option<u32> {
        let code = self.state.error.load(Ordering::Acquire);
        (code != 0).then_some(code)
    }

    /// One engine tick. Errors are returned raw as
    /// `(stage, hresult, message)` for the caller to classify —
    /// a tick error during a screenshot overlay is not automatically
    /// fatal (see [`classify_hresult`]).
    fn tick_raw(&self) -> std::result::Result<Option<i64>, (Stage, u32, String)> {
        if let Some(code) = self.error_code() {
            return Err((Stage::Engine, code, mf_error(code)));
        }
        let mut ts = 0i64;
        let status = unsafe {
            (Interface::vtable(&self.engine).OnVideoStreamTick)(
                Interface::as_raw(&self.engine),
                &mut ts,
            )
        };
        if status.0 < 0 {
            return Err((Stage::Tick, status.0 as u32, String::new()));
        }
        // S_OK = new frame ready, S_FALSE (or any other success
        // status) = no new frame yet.
        Ok((status.0 == 0).then_some(ts))
    }

    fn wait_first_frame(&self, timeout: Duration) -> Result<i64> {
        let deadline = Instant::now() + timeout;
        loop {
            match self.tick_raw() {
                Ok(Some(ts)) => return Ok(ts),
                Ok(None) => {}
                Err((stage, code, message)) => match classify_hresult(code) {
                    // Overlay/mode-switch noise while starting up:
                    // keep waiting until the deadline.
                    HresultClass::Occluded
                    | HresultClass::StillDrawing
                    | HresultClass::ModeChanging
                    | HresultClass::Transient => {}
                    HresultClass::Success | HresultClass::DeviceLost | HresultClass::Fatal => {
                        return Err(unsupported(format!(
                            "{stage} failed waiting first frame (0x{code:08X}) {message}"
                        )));
                    }
                },
            }
            if Instant::now() >= deadline {
                return Err(unsupported(format!(
                    "timed out waiting first video frame ({}s)",
                    timeout.as_secs()
                )));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn dimensions(&self) -> Result<(u32, u32)> {
        let (mut w, mut h) = (0u32, 0u32);
        unsafe {
            self.engine
                .GetNativeVideoSize(Some(&mut w), Some(&mut h))
                .map_err(map_err)?;
        }
        if w == 0 || h == 0 {
            return Err(unsupported("file has no usable video"));
        }
        Ok((w, h))
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        let _ = unsafe { self.engine.Shutdown() };
    }
}

/// Cover-fit source rect (HK rule: cover always, crop overflow).
fn cover_src(vid_w: u32, vid_h: u32, target_w: u32, target_h: u32) -> MFVideoNormalizedRect {
    let original = vid_w as f32 / vid_h as f32;
    let ratio = target_w as f32 / target_h as f32 / original;
    let mut src = MFVideoNormalizedRect {
        left: 0.0,
        top: 0.0,
        right: 1.0,
        bottom: 1.0,
    };
    src.left = (1.0 - ratio.min(1.0)) * 0.5;
    src.right = 1.0 - src.left;
    src.top = (1.0 - ratio.recip().min(1.0)) * 0.5;
    src.bottom = 1.0 - src.top;
    src
}

pub struct DesktopVideo {
    source: Source,
    swapchain: IDXGISwapChain1,
    target: (u32, u32),
    video_size: (u32, u32),
    last_ts: Option<i64>,
    pub frames_presented: u64,
    /// Ticks skipped because the surface was occluded / still
    /// drawing / mode-changing / transiently failing. A jump here
    /// during Win+Shift+S is expected, not an error.
    pub frames_skipped: u64,
    /// Swapchain reported occlusion; draw ticks test-present only
    /// (no decode transfer churn) until DWM says visible again.
    occluded: bool,
    streak: TransientStreak,
}

impl DesktopVideo {
    /// Open `path`, create swapchain on `hwnd` (already attached +
    /// shown), present first frame before returning.
    pub fn new(hwnd: HWND, width: u32, height: u32, path: &Path) -> Result<Self> {
        let source = Source::new(path)?;
        let first_ts = source.wait_first_frame(Duration::from_secs(15))?;
        let video_size = source.dimensions()?;
        let swapchain = unsafe {
            let dxgi: IDXGIDevice = source.device.cast().map_err(map_err)?;
            let factory: IDXGIFactory2 = dxgi
                .GetAdapter()
                .map_err(map_err)?
                .GetParent()
                .map_err(map_err)?;
            factory
                .CreateSwapChainForHwnd(
                    &source.device,
                    hwnd,
                    &DXGI_SWAP_CHAIN_DESC1 {
                        Width: width,
                        Height: height,
                        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        SampleDesc: DXGI_SAMPLE_DESC {
                            Count: 1,
                            Quality: 0,
                        },
                        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                        BufferCount: 3,
                        Scaling: DXGI_SCALING_STRETCH,
                        SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                        AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                        ..Default::default()
                    },
                    None,
                    None,
                )
                .map_err(map_err)?
        };
        let mut video = Self {
            source,
            swapchain,
            target: (width, height),
            video_size,
            last_ts: None,
            frames_presented: 0,
            frames_skipped: 0,
            occluded: false,
            streak: TransientStreak::default(),
        };
        // An occluded/still-drawing first frame is fine (started
        // while an overlay/fullscreen app covers the desktop): the
        // draw loop presents as soon as the surface is visible.
        // Only a real fault fails construction.
        video
            .present(first_ts, true)
            .map_err(|fault| unsupported(fault.to_string()))?;
        Ok(video)
    }

    pub fn video_size(&self) -> (u32, u32) {
        self.video_size
    }
    pub fn is_warp(&self) -> bool {
        self.source.is_warp
    }
    /// True while DWM reports the surface occluded (screenshot
    /// overlay, lock screen, fullscreen cover). Draw ticks are
    /// cheap test-presents in this state.
    pub fn is_occluded(&self) -> bool {
        self.occluded
    }
    /// Consecutive absorbed transient errors (0 when healthy).
    pub fn transient_streak(&self) -> u32 {
        self.streak.count()
    }

    /// Central error policy: classify `code` from `stage` and either
    /// absorb it as a skipped frame or surface a typed fault.
    fn absorb(
        &mut self,
        stage: Stage,
        code: u32,
        message: String,
    ) -> std::result::Result<DrawStatus, VideoFault> {
        match classify_hresult(code) {
            // Benign DWM states prove the swapchain is alive, so
            // they also reset any transient streak: time spent under
            // a screenshot overlay must not count toward exhaustion.
            HresultClass::Occluded if stage != Stage::Engine => {
                self.occluded = true;
                self.streak.clear();
                self.frames_skipped += 1;
                Ok(DrawStatus::Occluded)
            }
            HresultClass::StillDrawing if stage != Stage::Engine => {
                self.streak.clear();
                self.frames_skipped += 1;
                Ok(DrawStatus::StillDrawing)
            }
            HresultClass::ModeChanging if stage != Stage::Engine => {
                self.occluded = true;
                self.streak.clear();
                self.frames_skipped += 1;
                Ok(DrawStatus::ModeChanging)
            }
            HresultClass::DeviceLost => {
                // Confirm with the device itself. Present can report
                // device-removed during a mode switch while the
                // device is actually fine (removed-reason S_OK);
                // that is transient noise, not a lost device.
                match unsafe { self.source.device.GetDeviceRemovedReason() } {
                    Ok(()) => self.absorb_transient(stage, code),
                    Err(reason) => Err(VideoFault::DeviceLost {
                        stage,
                        code,
                        reason: Some(reason.code().0 as u32),
                    }),
                }
            }
            HresultClass::Transient => self.absorb_transient(stage, code),
            // Success-as-error, an engine-event error with a benign
            // code (the engine has still stopped), or a genuinely
            // fatal code.
            HresultClass::Success
            | HresultClass::Occluded
            | HresultClass::StillDrawing
            | HresultClass::ModeChanging
            | HresultClass::Fatal => Err(VideoFault::Fatal {
                stage,
                code,
                message: if message.is_empty() {
                    mf_error(code)
                } else {
                    message
                },
            }),
        }
    }

    fn absorb_transient(
        &mut self,
        stage: Stage,
        code: u32,
    ) -> std::result::Result<DrawStatus, VideoFault> {
        let (consecutive, elapsed) = self.streak.record(Instant::now());
        // Both conditions: a lone blip right after a long overlay
        // (old streak timestamp, tiny count) must not recreate.
        if elapsed >= TRANSIENT_GRACE && consecutive >= 3 {
            return Err(VideoFault::TransientExhausted {
                stage,
                code,
                consecutive,
                elapsed,
            });
        }
        self.frames_skipped += 1;
        Ok(DrawStatus::TransientSkipped {
            stage,
            code,
            consecutive,
        })
    }

    fn present(&mut self, ts: i64, blocking: bool) -> std::result::Result<DrawStatus, VideoFault> {
        let (vw, vh) = self.video_size;
        let (tw, th) = self.target;
        let src = cover_src(vw, vh, tw, th);
        let dst = RECT {
            left: 0,
            top: 0,
            right: tw as i32,
            bottom: th as i32,
        };
        let texture: ID3D11Texture2D = match unsafe { self.swapchain.GetBuffer(0) } {
            Ok(texture) => texture,
            Err(e) => return self.absorb(Stage::GetBuffer, e.code().0 as u32, String::new()),
        };
        let transferred = unsafe {
            self.source.engine.TransferVideoFrame(
                &texture,
                Some(&src),
                &dst,
                Some(&MFARGB {
                    rgbAlpha: 255,
                    ..Default::default()
                }),
            )
        };
        drop(texture);
        if let Err(e) = transferred {
            // Not fatal instantly: MF transfer failures during an
            // overlay/mode switch are absorbed by `absorb` (grace
            // for transient, typed fault for device-lost/fatal).
            // last_ts stays unset, so the frame is retried.
            return self.absorb(Stage::Transfer, e.code().0 as u32, String::new());
        }
        let flags = if blocking {
            DXGI_PRESENT(0)
        } else {
            DXGI_PRESENT_DO_NOT_WAIT
        };
        let presented = unsafe { self.swapchain.Present(0, flags) };
        match classify_hresult(presented.0 as u32) {
            HresultClass::Success => {
                self.occluded = false;
                self.streak.clear();
                self.last_ts = Some(ts);
                self.frames_presented += 1;
                Ok(DrawStatus::Presented)
            }
            // Occluded / still-drawing / mode-changing and every
            // error class share the one policy in `absorb`.
            _ => self.absorb(Stage::Present, presented.0 as u32, String::new()),
        }
    }

    /// While occluded, ask DWM cheaply whether the surface is
    /// visible again instead of transferring frames into the void.
    /// Returns `None` when unoccluded (caller draws normally).
    fn test_unoccluded(&mut self) -> Option<std::result::Result<DrawStatus, VideoFault>> {
        let hr = unsafe { self.swapchain.Present(0, DXGI_PRESENT_TEST) };
        let code = hr.0 as u32;
        match classify_hresult(code) {
            HresultClass::Success => {
                self.occluded = false;
                None
            }
            // TEST unsupported on this driver/swapchain: fall back
            // to a real present, which re-reports occlusion itself.
            _ if code == 0x887A_0001 => {
                self.occluded = false;
                None
            }
            _ => Some(self.absorb(Stage::TestPresent, code, String::new())),
        }
    }

    /// Present a new frame if the engine has one. Call in the loop.
    ///
    /// Occlusion (Win+Shift+S overlay, lock screen, fullscreen
    /// cover), still-drawing and transient errors are absorbed and
    /// reported as [`DrawStatus`] skips — they never fault, however
    /// long they last within [`TRANSIENT_GRACE`]. Only device-lost,
    /// grace-exhausted transient, or fatal errors return
    /// [`VideoFault`]; see [`VideoFault::is_recoverable`] for the
    /// parent's recreate decision.
    pub fn draw_status(&mut self) -> std::result::Result<DrawStatus, VideoFault> {
        if self.occluded {
            if let Some(status) = self.test_unoccluded() {
                return status;
            }
        }
        match self.source.tick_raw() {
            Err((stage, code, message)) => self.absorb(stage, code, message),
            Ok(None) => Ok(DrawStatus::NoNewFrame),
            Ok(Some(ts)) if self.last_ts == Some(ts) => Ok(DrawStatus::NoNewFrame),
            Ok(Some(ts)) => self.present(ts, false),
        }
    }

    /// Compatibility wrapper for existing callers: absorbed
    /// occlusion/transient ticks are `Ok`, faults become
    /// `Error::Unsupported` with the typed fault in the message.
    /// New code should use [`Self::draw_status`] so recoverable
    /// faults trigger recreate instead of stop.
    pub fn draw(&mut self) -> Result<()> {
        self.draw_status()
            .map(|_| ())
            .map_err(|fault| unsupported(fault.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn occluded_and_still_drawing_are_benign() {
        // DXGI_STATUS_OCCLUDED (Snipping overlay), NO_DESKTOP_ACCESS
        // (lock/UAC), WAS_STILL_DRAWING (DO_NOT_WAIT present).
        assert_eq!(classify_hresult(0x087A_0001), HresultClass::Occluded);
        assert_eq!(classify_hresult(0x087A_0005), HresultClass::Occluded);
        assert_eq!(classify_hresult(0x887A_000A), HresultClass::StillDrawing);
        assert_eq!(classify_hresult(0x087A_0007), HresultClass::ModeChanging);
        assert_eq!(classify_hresult(0x0000_0000), HresultClass::Success);
        assert_eq!(classify_hresult(0x0000_0001), HresultClass::Success);
    }

    #[test]
    fn device_lost_codes_are_recoverable_class() {
        for code in [0x887A_0005, 0x887A_0006, 0x887A_0007, 0x887A_0026] {
            assert_eq!(
                classify_hresult(code),
                HresultClass::DeviceLost,
                "{code:#010X}"
            );
        }
        let fault = VideoFault::DeviceLost {
            stage: Stage::Present,
            code: 0x887A_0005,
            reason: Some(0x887A_0006),
        };
        assert!(fault.is_recoverable());
        assert_eq!(fault.code(), 0x887A_0005);
        assert!(fault.to_string().contains("0x887A0005"));
    }

    #[test]
    fn transient_and_fatal_are_distinct() {
        assert_eq!(classify_hresult(0x887A_0001), HresultClass::Transient);
        assert_eq!(classify_hresult(0x8000_4005), HresultClass::Transient); // E_FAIL
        assert_eq!(classify_hresult(0xC00D_5212), HresultClass::Fatal); // no decoder
        let fatal = VideoFault::Fatal {
            stage: Stage::Engine,
            code: 0xC00D_5212,
            message: mf_error(0xC00D_5212),
        };
        assert!(!fatal.is_recoverable());
    }

    #[test]
    fn transient_streak_counts_and_clears() {
        let t0 = Instant::now();
        let mut streak = TransientStreak::default();
        assert_eq!(streak.record(t0), (1, Duration::ZERO));
        let (count, elapsed) = streak.record(t0 + Duration::from_secs(31));
        assert_eq!(count, 2);
        assert!(elapsed >= TRANSIENT_GRACE);
        streak.clear();
        assert_eq!(streak.count(), 0);
        assert_eq!(streak.record(t0).0, 1);
    }
}
