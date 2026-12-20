//! HK Live Wallpaper renderer: a separate process so a decoder crash can
//! never take the GUI (or the desktop session) down with it.
//!
//! Usage:
//!   hk-renderer --check
//!   hk-renderer --media <path> [--loop] [--fps-cap 30]
//!               [--width <px> --height <px>]
//!               [--sink auto|headless|gtk4] [--title <window title>]
//!               [--monitor <index>]
//!
//! Sinks:
//! - `headless`: `fakesink`. Offline proof / CI; nothing is displayed.
//! - `gtk4`: a GTK4 window (feature `gtk4-window`) whose `GtkPicture`
//!   shows the `gtk4paintablesink` paintable. On GNOME the shell
//!   extension clones this window's actor into the background group
//!   (see docs/GNOME-INTEGRATION.md, option A). The window itself is
//!   never presented as a wallpaper: if the extension cannot attach
//!   it, the supervisor kills this process.
//! - `auto`: `autovideosink` (legacy/manual debugging only).
//!
//! Control IPC: newline-delimited JSON on stdin, e.g.
//! `{"cmd":"pause"}`, `{"cmd":"resume"}`, `{"cmd":"shutdown"}`,
//! `{"cmd":"load","path":"/abs/path.mp4"}`. EOF on stdin is also a
//! shutdown request, so the renderer never outlives its supervisor.
//! Health is one JSON object per line on stdout, including a 2 s
//! heartbeat with measured fps, frame/loop counters and the decoder
//! element actually present in the constructed pipeline.
//!
//! Honesty rules:
//! - Built without the `gstreamer` feature, `--check` reports exactly
//!   that and exits 0; attempting playback is a typed
//!   [`hk_core::Error::Unsupported`] and a non-zero exit. No fake playback.
//! - Hardware decode is reported only for a decoder element actually
//!   found inside the running pipeline — never from the registry alone.
//! - Looping is an in-pipeline segment seek on EOS/SegmentDone. The
//!   pipeline/process is never respawned to loop.

use std::path::PathBuf;
use std::process::ExitCode;

use hk_core::traits::{RendererHealth, RendererState};
#[cfg(not(feature = "gstreamer"))]
use hk_core::Error;

const USAGE: &str = "usage: hk-renderer --check | --media <path> [--loop] \
                     [--fps-cap <1-1000>] [--width <px> --height <px>] \
                     \
                     [--sink auto|headless|gtk4] [--title <title>] \
                     [--monitor <index>]";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SinkKind {
    Auto,
    Headless,
    Gtk4,
}

impl SinkKind {
    #[cfg_attr(not(feature = "gstreamer"), allow(dead_code))]
    fn label(self) -> &'static str {
        match self {
            SinkKind::Auto => "auto",
            SinkKind::Headless => "headless",
            SinkKind::Gtk4 => "gtk4",
        }
    }
}

#[derive(Debug, Clone)]
struct Args {
    check: bool,
    media: Option<PathBuf>,
    loop_playback: bool,
    fps_cap: u32,
    width: Option<u32>,
    height: Option<u32>,
    sink: SinkKind,
    /// bgra (DEFAULT since v8) = videoconvert BGRA, GSK-drawn;
    /// direct = playbin -> gtk4paintablesink DMA-BUF/offload.
    /// v7 direct+offload froze on window switch (watched
    /// 2026-12-20): offload subsurface presentation stalls when
    /// another window takes focus over the reparented actor.
    /// BGRA path was visually perfect; CPU cost ~55% vs 23%
    /// of one core (aquarium) until offload is proven here.
    pipeline_bgra: bool,
    title: String,
    monitor: i32,
}

impl Default for Args {
    fn default() -> Self {
        Args {
            check: false,
            media: None,
            loop_playback: false,
            fps_cap: 30,
            width: None,
            height: None,
            sink: SinkKind::Auto,
            pipeline_bgra: std::env::var_os("HK_LIVE_PIPELINE_BGRA").is_some(),
            title: "HK Live Wallpaper Renderer".to_string(),
            monitor: -1,
        }
    }
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args::default();
    let mut iter = std::env::args().skip(1);
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--check" => args.check = true,
            "--loop" => args.loop_playback = true,
            "--media" => {
                let value = iter.next().ok_or("--media needs a path")?;
                args.media = Some(PathBuf::from(value));
            }
            "--fps-cap" => {
                let value = iter.next().ok_or("--fps-cap needs a number")?;
                args.fps_cap = value
                    .parse::<u32>()
                    .map_err(|_| format!("--fps-cap '{value}' is not a number"))?;
                if args.fps_cap == 0 || args.fps_cap > 1000 {
                    return Err(format!(
                        "--fps-cap must be between 1 and 1000, got {}",
                        args.fps_cap
                    ));
                }
            }
            "--width" => {
                let value = iter.next().ok_or("--width needs a number")?;
                args.width = Some(
                    value
                        .parse::<u32>()
                        .map_err(|_| format!("--width '{value}' is not a number"))?,
                );
            }
            "--height" => {
                let value = iter.next().ok_or("--height needs a number")?;
                args.height = Some(
                    value
                        .parse::<u32>()
                        .map_err(|_| format!("--height '{value}' is not a number"))?,
                );
            }
            // Accepted and ignored: one standard cover-fit
            // (Hesham 2026-12-20), no resize options.
            "--fit" => {
                let _ = iter.next().ok_or("--fit needs a value")?;
            }
            "--sink" => {
                let value = iter.next().ok_or("--sink needs a value")?;
                args.sink = match value.as_str() {
                    "auto" => SinkKind::Auto,
                    "headless" => SinkKind::Headless,
                    "gtk4" => SinkKind::Gtk4,
                    other => {
                        return Err(format!("--sink '{other}' is not one of auto|headless|gtk4"))
                    }
                };
            }
            "--pipeline" => {
                let value = iter.next().ok_or("--pipeline needs direct|bgra")?;
                args.pipeline_bgra = match value.as_str() {
                    "direct" => false,
                    "bgra" => true,
                    other => return Err(format!("--pipeline '{other}' is not direct|bgra")),
                };
            }
            "--title" => {
                args.title = iter.next().ok_or("--title needs a value")?;
                if args.title.trim().is_empty() {
                    return Err("--title must not be empty".to_string());
                }
            }
            "--monitor" => {
                let value = iter.next().ok_or("--monitor needs a number")?;
                args.monitor = value
                    .parse::<i32>()
                    .map_err(|_| format!("--monitor '{value}' is not a number"))?;
            }
            "--help" | "-h" => return Err(USAGE.to_string()),
            other => return Err(format!("unknown argument '{other}'\n{USAGE}")),
        }
    }
    if args.width.is_some() != args.height.is_some() {
        return Err("--width and --height must be given together".to_string());
    }
    Ok(args)
}

/// Print one health JSON line. `hardware_decoders` lists only decoder
/// elements verified present in the registry (empty when unverified);
/// `extra` carries measured fields (fps, decoder in pipeline, …).
fn print_health(health: &RendererHealth, hardware_decoders: &[String]) {
    print_health_extra(health, hardware_decoders, serde_json::json!({}));
}

fn print_health_extra(
    health: &RendererHealth,
    hardware_decoders: &[String],
    extra: serde_json::Value,
) {
    let mut value = serde_json::json!({
        "state": health.state,
        "detail": health.detail,
        "gstreamer_compiled": cfg!(feature = "gstreamer"),
        "hardware_decoders": hardware_decoders,
    });
    if let (Some(obj), Some(extra_obj)) = (value.as_object_mut(), extra.as_object()) {
        for (k, v) in extra_obj {
            obj.insert(k.clone(), v.clone());
        }
    }
    println!("{value}");
    use std::io::Write;
    let _ = std::io::stdout().flush();
}

/// One control command from the supervisor (stdin JSON lines).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(feature = "gstreamer"), allow(dead_code))]
enum Command {
    Pause,
    Resume,
    Shutdown,
    Load(PathBuf),
}

#[cfg_attr(not(feature = "gstreamer"), allow(dead_code))]
fn parse_command(line: &str) -> Result<Command, String> {
    let value: serde_json::Value =
        serde_json::from_str(line).map_err(|e| format!("bad control JSON: {e}"))?;
    match value.get("cmd").and_then(|v| v.as_str()) {
        Some("pause") => Ok(Command::Pause),
        Some("resume") | Some("play") => Ok(Command::Resume),
        Some("shutdown") | Some("stop") => Ok(Command::Shutdown),
        Some("load") => {
            let path = value
                .get("path")
                .and_then(|v| v.as_str())
                .ok_or("load command needs a string 'path'")?;
            Ok(Command::Load(PathBuf::from(path)))
        }
        other => Err(format!("unknown control cmd {other:?}")),
    }
}

/// Spawn the stdin control reader. EOF (supervisor gone) is a shutdown
/// request: a renderer must never outlive its supervisor as an orphan
/// window on the desktop.
#[cfg(feature = "gstreamer")]
fn spawn_control_reader() -> std::sync::mpsc::Receiver<Command> {
    use std::io::BufRead;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        for line in stdin.lock().lines() {
            match line {
                Ok(line) if line.trim().is_empty() => continue,
                Ok(line) => match parse_command(&line) {
                    Ok(cmd) => {
                        let shutdown = cmd == Command::Shutdown;
                        if tx.send(cmd).is_err() || shutdown {
                            return;
                        }
                    }
                    Err(e) => eprintln!("hk-renderer: ignoring control line: {e}"),
                },
                Err(_) => break,
            }
        }
        let _ = tx.send(Command::Shutdown);
    });
    rx
}

fn main() -> ExitCode {
    // GTK4 GSK Vulkan segfaults on NVIDIA (vkAllocateMemory
    // VK_ERROR_OUT_OF_DEVICE_MEMORY, watched test 2026-12-20).
    // Default to the OpenGL renderer before any GTK init, unless
    // the user explicitly chose a renderer.
    // Mutter advertises wp_color_manager_v1 but GTK binds it only
    // with GDK_DEBUG=color-mgmt; without it GTK refuses graphics
    // offload for BT.709 NV12 textures (Mabel pitfalls, mechanism
    // adopted v7). Must be set before Gtk.init().
    {
        let cur = std::env::var("GDK_DEBUG").unwrap_or_default();
        if !cur.split(',').any(|f| f.trim() == "color-mgmt") {
            let next = if cur.is_empty() {
                "color-mgmt".to_string()
            } else {
                format!("{cur},color-mgmt")
            };
            std::env::set_var("GDK_DEBUG", next);
        }
    }
    if std::env::var_os("GSK_RENDERER").is_none() {
        std::env::set_var("GSK_RENDERER", "gl");
        eprintln!("hk-renderer: GSK_RENDERER unset; defaulting to gl");
    }
    let args = match parse_args() {
        Ok(args) => args,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };

    if args.check {
        return check();
    }

    let Some(media) = args.media.clone() else {
        eprintln!("no media given\n{USAGE}");
        return ExitCode::from(2);
    };
    if !media.is_file() {
        let health = RendererHealth::new(
            RendererState::Error,
            format!("media file not found: {}", media.display()),
        );
        print_health(&health, &[]);
        return ExitCode::FAILURE;
    }

    play(&args, &media)
}

#[cfg(not(feature = "gstreamer"))]
fn check() -> ExitCode {
    // Exact detail string is part of the M1 contract with the GUI/hosts.
    print_health(
        &RendererHealth::new(RendererState::Idle, "gstreamer feature not compiled"),
        &[],
    );
    ExitCode::SUCCESS
}

#[cfg(not(feature = "gstreamer"))]
fn play(_args: &Args, media: &std::path::Path) -> ExitCode {
    let err = Error::Unsupported(format!(
        "cannot play '{}': this hk-renderer was built without the \
         'gstreamer' feature (rebuild with --features gstreamer and the \
         system GStreamer dev libraries installed)",
        media.display()
    ));
    print_health(
        &RendererHealth::new(RendererState::Error, err.to_string()),
        &[],
    );
    eprintln!("hk-renderer: {err}");
    ExitCode::FAILURE
}

#[cfg(feature = "gstreamer")]
fn check() -> ExitCode {
    match gst_impl::probe() {
        Ok(probe) => {
            let detail = if probe.missing.is_empty() {
                format!(
                    "gstreamer {} ready ({}); hardware decoders found: {}",
                    probe.version,
                    probe.player,
                    if probe.hardware_decoders.is_empty() {
                        "none".to_string()
                    } else {
                        probe.hardware_decoders.join(", ")
                    }
                )
            } else {
                format!(
                    "gstreamer {} present but missing elements: {}",
                    probe.version,
                    probe.missing.join(", ")
                )
            };
            let state = if probe.missing.is_empty() {
                RendererState::Idle
            } else {
                RendererState::Error
            };
            print_health_extra(
                &RendererHealth::new(state, detail),
                &probe.hardware_decoders,
                serde_json::json!({
                    "gtk4_window_compiled": cfg!(feature = "gtk4-window"),
                    "gtk4paintablesink": probe.gtk4paintablesink,
                }),
            );
            if probe.missing.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(e) => {
            print_health(&RendererHealth::new(RendererState::Error, e), &[]);
            ExitCode::FAILURE
        }
    }
}

#[cfg(feature = "gstreamer")]
fn play(args: &Args, media: &std::path::Path) -> ExitCode {
    match gst_impl::play(args, media) {
        Ok(detail) => {
            print_health(&RendererHealth::new(RendererState::Stopped, detail), &[]);
            ExitCode::SUCCESS
        }
        Err(message) => {
            print_health(&RendererHealth::new(RendererState::Error, &message), &[]);
            eprintln!("hk-renderer: {message}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_commands_parse() {
        assert_eq!(parse_command(r#"{"cmd":"pause"}"#), Ok(Command::Pause));
        assert_eq!(parse_command(r#"{"cmd":"resume"}"#), Ok(Command::Resume));
        assert_eq!(
            parse_command(r#"{"cmd":"shutdown"}"#),
            Ok(Command::Shutdown)
        );
        assert_eq!(
            parse_command(r#"{"cmd":"load","path":"/tmp/a.mp4"}"#),
            Ok(Command::Load(PathBuf::from("/tmp/a.mp4")))
        );
        assert!(parse_command(r#"{"cmd":"load"}"#).is_err());
        assert!(parse_command(r#"{"cmd":"explode"}"#).is_err());
        assert!(parse_command("not json").is_err());
    }
}

/// Real GStreamer playback. Pipeline:
/// `playbin3` (fallback `playbin`) with a custom video sink bin:
/// `videoconvert -> videorate -> capsfilter(format,framerate) -> sink`
/// where sink is `fakesink` (headless), `gtk4paintablesink` (gtk4
/// window) or `autovideosink` (auto/debug). Native decoded size;
/// GtkPicture cover-fit fills the monitor-sized window. One
/// standard fit, no resize options (Hesham 2026-12-20).
#[cfg(feature = "gstreamer")]
mod gst_impl {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::mpsc::Receiver;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use gst::glib::prelude::*;
    use gst::prelude::*;
    use gstreamer as gst;
    #[cfg(feature = "gtk4-window")]
    use gtk4 as gtk;

    use super::{print_health_extra, spawn_control_reader, Args, Command, SinkKind};
    use hk_core::traits::{RendererHealth, RendererState};
    use hk_core::MediaKind;

    /// Decoder element names probed in the registry. Only names actually
    /// found are ever reported.
    const HW_DECODER_CANDIDATES: &[&str] = &[
        // NVIDIA NVDEC
        "nvh264dec",
        "nvh265dec",
        "nvav1dec",
        "nvvp9dec",
        // VA-API (legacy vaapi* and current va* plugins)
        "vaapih264dec",
        "vaapih265dec",
        "vaapidecodebin",
        "vah264dec",
        "vah265dec",
        "vaav1dec",
        // V4L2 (ARM SoCs)
        "v4l2h264dec",
        "v4l2h265dec",
        // Windows
        "d3d11h264dec",
        "d3d11h265dec",
        "mfh264dec",
        // macOS
        "vtdec",
    ];

    pub struct Probe {
        pub version: String,
        pub player: String,
        pub missing: Vec<String>,
        pub hardware_decoders: Vec<String>,
        pub gtk4paintablesink: bool,
    }

    fn element_exists(name: &str) -> bool {
        gst::ElementFactory::find(name).is_some()
    }

    pub fn probe() -> Result<Probe, String> {
        gst::init().map_err(|e| format!("gstreamer init failed: {e}"))?;
        let player = if element_exists("playbin3") {
            "playbin3"
        } else if element_exists("playbin") {
            "playbin"
        } else {
            ""
        };
        let mut missing: Vec<String> = Vec::new();
        if player.is_empty() {
            missing.push("playbin3/playbin".to_string());
        }
        for required in ["videoconvert", "videorate", "capsfilter", "fakesink"] {
            if !element_exists(required) {
                missing.push(required.to_string());
            }
        }
        let hardware_decoders = HW_DECODER_CANDIDATES
            .iter()
            .filter(|name| element_exists(name))
            .map(|name| (*name).to_string())
            .collect();
        Ok(Probe {
            version: gst::version_string().to_string(),
            player: player.to_string(),
            missing,
            hardware_decoders,
            gtk4paintablesink: element_exists("gtk4paintablesink"),
        })
    }

    fn make(name: &str) -> Result<gst::Element, String> {
        gst::ElementFactory::make(name)
            .build()
            .map_err(|e| format!("could not create element '{name}': {e}"))
    }

    /// `file://` URI with percent-encoding (the bindings expose no
    /// filename-to-uri helper in 0.25).
    fn file_uri(path: &Path) -> Result<String, String> {
        let canonical = path
            .canonicalize()
            .map_err(|e| format!("cannot resolve '{}': {e}", path.display()))?;
        let mut uri = String::from("file://");
        for byte in canonical.to_string_lossy().bytes() {
            match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                    uri.push(byte as char)
                }
                _ => uri.push_str(&format!("%{byte:02X}")),
            }
        }
        Ok(uri)
    }

    /// Classify a decoder factory name found *inside* the pipeline.
    /// Returns (decode_path, is_hardware).
    fn classify_decoder(factory: &str) -> Option<(&'static str, bool)> {
        if HW_DECODER_CANDIDATES.contains(&factory) {
            let path = if factory.starts_with("nv") {
                "nvdec"
            } else if factory.starts_with("va") {
                "vaapi"
            } else if factory.starts_with("v4l2") {
                "v4l2"
            } else if factory.starts_with("d3d11") || factory.starts_with("mf") {
                "d3d11/mediafoundation"
            } else if factory == "vtdec" {
                "videotoolbox"
            } else {
                "hardware"
            };
            return Some((path, true));
        }
        if factory.starts_with("avdec_")
            || matches!(
                factory,
                "vp9dec"
                    | "vp8dec"
                    | "av1dec"
                    | "theoradec"
                    | "jpegdec"
                    | "pngdec"
                    | "gifdec"
                    | "openjpegdec"
            )
        {
            return Some(("software", false));
        }
        None
    }

    pub struct Player {
        args: Args,
        hardware_decoders: Vec<String>,
        player_name: String,
        playbin: Option<gst::Element>,
        bus: Option<gst::Bus>,
        capsfilter: Option<gst::Element>,
        sink_element: Option<gst::Element>,
        frames: Arc<AtomicU64>,
        loops: u64,
        paused: bool,
        still: bool,
        media: PathBuf,
        fit_note: String,
        started: Instant,
        last_heartbeat: Instant,
        last_frames: u64,
        #[cfg(feature = "gtk4-window")]
        picture: Option<gtk::Picture>,
        /// Frame-hold (v7): last frame kept on screen while a
        /// switch rebuilds the pipeline (gtk4paintablesink empties
        /// its paintable on PAUSED->READY, flashing black).
        #[cfg(feature = "gtk4-window")]
        held_frame: Option<gtk::gdk::Paintable>,
        #[cfg(feature = "gtk4-window")]
        pending_paintable: Option<gtk::gdk::Paintable>,
    }

    impl Player {
        fn new(args: &Args, probe: &Probe, media: &Path) -> Self {
            Player {
                args: args.clone(),
                hardware_decoders: probe.hardware_decoders.clone(),
                player_name: probe.player.clone(),
                playbin: None,
                bus: None,
                capsfilter: None,
                sink_element: None,
                frames: Arc::new(AtomicU64::new(0)),
                loops: 0,
                paused: false,
                still: false,
                media: media.to_path_buf(),
                fit_note: String::new(),
                started: Instant::now(),
                last_heartbeat: Instant::now(),
                last_frames: 0,
                #[cfg(feature = "gtk4-window")]
                picture: None,
                #[cfg(feature = "gtk4-window")]
                held_frame: None,
                #[cfg(feature = "gtk4-window")]
                pending_paintable: None,
            }
        }

        fn is_still(path: &Path) -> bool {
            matches!(MediaKind::from_path(path), Ok(MediaKind::Image))
        }

        /// Build (or rebuild) playback for `media`. Still images do not
        /// get a pipeline: in gtk4 mode the GtkPicture shows the file,
        /// headless they are a labelled no-op state. GIF/video always
        /// go through GStreamer.
        fn load(&mut self, media: &Path) -> Result<(), String> {
            #[cfg(feature = "gtk4-window")]
            self.capture_frame_hold();
            self.teardown_pipeline();
            self.media = media.to_path_buf();
            self.loops = 0;
            self.frames.store(0, Ordering::Relaxed);
            self.last_frames = 0;
            self.started = Instant::now();
            self.last_heartbeat = Instant::now();

            if Self::is_still(media) && self.args.sink != SinkKind::Auto {
                self.still = true;
                self.fit_note = "still image (no pipeline)".to_string();
                #[cfg(feature = "gtk4-window")]
                if let Some(picture) = &self.picture {
                    picture.set_filename(Some(media));
                }
                self.print_state(RendererState::Playing, "still image loaded");
                return Ok(());
            }
            self.still = false;

            let playbin = make(&self.player_name)?;
            playbin.set_property("uri", file_uri(media)?);
            // Wallpaper is silent: never open an audio device.
            if let Ok(fakesink) = make("fakesink") {
                playbin.set_property("audio-sink", &fakesink);
            }

            // --- video sink bin -------------------------------------
            let sink_bin = gst::Bin::with_name("hk-video-sink");
            let mut chain: Vec<gst::Element> = Vec::new();
            // Simplest architecture (Hesham 2026-12-20): native
            // decoded size, GtkPicture content-fit cover fills the
            // monitor-sized window. No aspectratiocrop, no
            // videoscale, no exact-size caps, no fit options.
            self.fit_note = format!(
                "native size -> cover-fit in {}x{} window",
                self.args.width.unwrap_or(0),
                self.args.height.unwrap_or(0)
            );
            let convert = make("videoconvert")?;
            let rate = make("videorate")?;
            // Drop-only: never duplicate frames to reach the cap.
            rate.set_property("drop-only", true);
            let capsfilter = make("capsfilter")?;
            // Green/black line corruption on the real desktop
            // (watched retest 2026-12-20): NV12 frames from NVDEC
            // into gtk4paintablesink corrupt under GSK GL on
            // NVIDIA/Wayland (chroma-plane/DMA-BUF handling), while
            // the same pipeline captured via system memory is clean.
            // Force BGRA for the GTK window sink so videoconvert
            // hands the paintable a plain memory texture; NVDEC
            // decode itself is kept. Headless keeps NV12 (no
            // paintable, no conversion cost).
            // Direct gtk4 pipeline: caps carry ONLY the framerate
            // cap (no format field) so DMA-BUF/DMA_DRM negotiation
            // with gtk4paintablesink stays open. BGRA fallback and
            // headless restrict format as before.
            let direct = self.args.sink == SinkKind::Gtk4 && !self.args.pipeline_bgra;
            let caps = if direct {
                gst::Caps::builder("video/x-raw")
                    .field(
                        "framerate",
                        gst::FractionRange::new(
                            gst::Fraction::new(0, 1),
                            gst::Fraction::new(self.args.fps_cap as i32, 1),
                        ),
                    )
                    .build()
            } else {
                let formats = if self.args.sink == SinkKind::Gtk4 {
                    gst::List::new(["BGRA"])
                } else {
                    gst::List::new(["NV12", "I420", "RGBA", "BGRA"])
                };
                gst::Caps::builder("video/x-raw")
                    .field("format", formats)
                    .field(
                        "framerate",
                        gst::FractionRange::new(
                            gst::Fraction::new(0, 1),
                            gst::Fraction::new(self.args.fps_cap as i32, 1),
                        ),
                    )
                    .build()
            };
            capsfilter.set_property("caps", caps);
            let sink = match self.args.sink {
                SinkKind::Headless => make("fakesink")?,
                SinkKind::Auto => make("autovideosink")?,
                SinkKind::Gtk4 => {
                    if !element_exists("gtk4paintablesink") {
                        return Err("gtk4paintablesink not in registry (install \
                             gstreamer1.0-gtk4); refusing to fake a window"
                            .to_string());
                    }
                    make("gtk4paintablesink")?
                }
            };
            // Clock sync is the frame-rate throttle: fakesink defaults
            // sync=false (decode-as-fast-as-possible, measured 330 fps
            // on a 30 fps clip), gtk4paintablesink defaults true.
            // Set it explicitly on every sink that has the property.
            if sink.find_property("sync").is_some() {
                sink.set_property("sync", true);
            }
            if self.args.sink == SinkKind::Gtk4 && !self.args.pipeline_bgra {
                // Direct (v7, Mabel mechanism): playbin ->
                // videorate(fps cap) -> gtk4paintablesink. NVDEC
                // DMA-BUF frames reach GtkPicture/GraphicsOffload
                // without CPU conversion (measured 23% vs 55% of
                // one core, aquarium, ZueS 2026-12-20). The old
                // green-line corruption was NV12 through the GSK
                // GL texture path; offload + color-mgmt bypasses
                // that path. --pipeline bgra keeps the fallback.
                chain.extend([rate, capsfilter.clone(), sink.clone()]);
            } else {
                chain.extend([convert, rate, capsfilter.clone(), sink.clone()]);
            }

            for element in &chain {
                sink_bin
                    .add(element)
                    .map_err(|e| format!("could not add element to sink bin: {e}"))?;
            }
            gst::Element::link_many(&chain)
                .map_err(|e| format!("could not link video sink chain: {e}"))?;
            let sink_pad = chain[0]
                .static_pad("sink")
                .ok_or("first sink element has no sink pad")?;
            let ghost = gst::GhostPad::with_target(&sink_pad)
                .map_err(|e| format!("could not create ghost pad: {e}"))?;
            ghost
                .set_active(true)
                .map_err(|e| format!("could not activate ghost pad: {e}"))?;
            sink_bin
                .add_pad(&ghost)
                .map_err(|e| format!("could not add ghost pad: {e}"))?;
            playbin.set_property("video-sink", &sink_bin);

            // Count frames actually delivered to the sink.
            if let Some(pad) = capsfilter.static_pad("src") {
                let frames = Arc::clone(&self.frames);
                pad.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
                    frames.fetch_add(1, Ordering::Relaxed);
                    gst::PadProbeReturn::Ok
                });
            }

            self.bus = playbin.bus();
            self.playbin = Some(playbin.clone());
            self.capsfilter = Some(capsfilter);
            self.sink_element = Some(sink);

            #[cfg(feature = "gtk4-window")]
            if self.args.sink == SinkKind::Gtk4 {
                self.attach_paintable()?;
            }

            let state = if self.paused {
                gst::State::Paused
            } else {
                gst::State::Playing
            };
            playbin
                .set_state(state)
                .map_err(|e| format!("could not start playback: {e:?}"))?;

            self.print_state(
                if self.paused {
                    RendererState::Paused
                } else {
                    RendererState::Playing
                },
                "playback started",
            );
            Ok(())
        }

        #[cfg(feature = "gtk4-window")]
        fn attach_paintable(&mut self) -> Result<(), String> {
            use gtk::prelude::*;
            use gtk4 as gtk;
            let (Some(picture), Some(sink)) = (&self.picture, &self.sink_element) else {
                return Err("gtk4 sink/picture not ready".to_string());
            };
            let paintable = sink.property::<gtk::gdk::Paintable>("paintable");
            if self.held_frame.is_some() {
                // Keep last frame visible; tick swaps when the new
                // pipeline delivers frames.
                self.pending_paintable = Some(paintable);
            } else {
                picture.set_paintable(Some(&paintable));
            }
            Ok(())
        }

        #[cfg(feature = "gtk4-window")]
        fn capture_frame_hold(&mut self) {
            use gtk::prelude::*;
            if self.args.sink != SinkKind::Gtk4 {
                return;
            }
            if let (Some(picture), Some(sink)) = (&self.picture, &self.sink_element) {
                let paintable = sink.property::<gtk::gdk::Paintable>("paintable");
                if paintable.intrinsic_width() > 0 {
                    let image = paintable.current_image();
                    picture.set_paintable(Some(&image));
                    self.held_frame = Some(image);
                }
            }
        }

        /// Called from the GTK tick: swap held frame for the live
        /// paintable once new frames arrive (2 s safety in tick
        /// via frames counter reset at load).
        #[cfg(feature = "gtk4-window")]
        fn tick_frame_hold(&mut self) {
            if self.held_frame.is_some() && self.frames.load(Ordering::Relaxed) > 0 {
                if let (Some(picture), Some(paintable)) =
                    (&self.picture, self.pending_paintable.take())
                {
                    picture.set_paintable(Some(&paintable));
                }
                self.held_frame = None;
            }
        }

        fn teardown_pipeline(&mut self) {
            if let Some(playbin) = self.playbin.take() {
                let _ = playbin.set_state(gst::State::Null);
            }
            self.bus = None;
            self.capsfilter = None;
            self.sink_element = None;
        }

        fn pause(&mut self) {
            self.paused = true;
            if let Some(playbin) = &self.playbin {
                let _ = playbin.set_state(gst::State::Paused);
            }
            self.print_state(RendererState::Paused, "paused by supervisor");
        }

        fn resume(&mut self) {
            self.paused = false;
            if let Some(playbin) = &self.playbin {
                let _ = playbin.set_state(gst::State::Playing);
            }
            self.print_state(RendererState::Playing, "resumed by supervisor");
        }

        /// Decoder element actually inside the running pipeline.
        fn decoder_in_pipeline(&self) -> Option<(String, &'static str, bool)> {
            let playbin = self.playbin.as_ref()?;
            let bin = playbin.clone().downcast::<gst::Bin>().ok()?;
            let mut iter = bin.iterate_recurse();
            let mut software: Option<(String, &'static str, bool)> = None;
            loop {
                match iter.next() {
                    Ok(Some(element)) => {
                        if let Some(factory) = element.factory() {
                            let name = factory.name().to_string();
                            if let Some((path, hardware)) = classify_decoder(&name) {
                                if hardware {
                                    return Some((name, path, true));
                                }
                                if software.is_none() {
                                    software = Some((name, path, false));
                                }
                            }
                        }
                    }
                    Ok(None) => break,
                    Err(_) => break,
                }
            }
            software
        }

        fn caps_info(&self) -> serde_json::Value {
            let caps = self
                .capsfilter
                .as_ref()
                .and_then(|el| el.static_pad("src"))
                .and_then(|pad| pad.current_caps());
            match caps {
                Some(caps) => match caps.structure(0) {
                    Some(s) => serde_json::json!({
                        "width": s.get::<i32>("width").ok(),
                        "height": s.get::<i32>("height").ok(),
                        "framerate": s.get::<gst::Fraction>("framerate").ok()
                            .map(|f| format!("{}/{}", f.numer(), f.denom())),
                        "format": s.get::<&str>("format").ok(),
                    }),
                    None => serde_json::Value::Null,
                },
                None => serde_json::Value::Null,
            }
        }

        fn extra(&mut self, heartbeat: bool) -> serde_json::Value {
            let frames = self.frames.load(Ordering::Relaxed);
            let now = Instant::now();
            let fps = if heartbeat {
                let elapsed = now.duration_since(self.last_heartbeat).as_secs_f64();
                let delta = frames.saturating_sub(self.last_frames);
                self.last_heartbeat = now;
                self.last_frames = frames;
                if elapsed > 0.0 {
                    Some((delta as f64 / elapsed * 100.0).round() / 100.0)
                } else {
                    None
                }
            } else {
                None
            };
            let decoder = self.decoder_in_pipeline();
            serde_json::json!({
                "media": self.media.display().to_string(),
                "sink": self.args.sink.label(),
                "monitor": self.args.monitor,
                "title": self.args.title,
                "still": self.still,
                "paused": self.paused,
                "fps_cap": self.args.fps_cap,
                "fps_measured": fps,
                "frames_total": frames,
                "loops": self.loops,
                "uptime_secs": self.started.elapsed().as_secs(),
                "decoder": decoder.as_ref().map(|d| d.0.clone()),
                "decode_path": decoder.as_ref().map(|d| d.1)
                    .unwrap_or(if self.still { "still" } else { "unknown" }),
                "hardware_decode": decoder.as_ref().map(|d| d.2).unwrap_or(false),
                "caps": self.caps_info(),
                "fit": self.fit_note,
            })
        }

        fn print_state(&mut self, state: RendererState, what: &str) {
            let detail = format!(
                "{what}: '{}' via {} (sink {}, fps cap {}, loop {}, {})",
                self.media.display(),
                self.player_name,
                self.args.sink.label(),
                self.args.fps_cap,
                self.args.loop_playback,
                self.fit_note
            );
            let extra = self.extra(false);
            print_health_extra(
                &RendererHealth::new(state, detail),
                &self.hardware_decoders.clone(),
                extra,
            );
        }

        fn heartbeat_if_due(&mut self) {
            if self.last_heartbeat.elapsed() >= Duration::from_secs(2) {
                let state = if self.paused {
                    RendererState::Paused
                } else {
                    RendererState::Playing
                };
                let extra = self.extra(true);
                print_health_extra(
                    &RendererHealth::new(state, "heartbeat"),
                    &self.hardware_decoders.clone(),
                    extra,
                );
            }
        }

        /// Handle one bus message. Ok(Some(detail)) = playback finished.
        fn handle_message(&mut self, message: &gst::Message) -> Result<Option<String>, String> {
            match message.view() {
                gst::MessageView::Eos(_) => {
                    if self.args.loop_playback && !self.still {
                        self.segment_seek_to_start()?;
                        self.loops += 1;
                        Ok(None)
                    } else {
                        Ok(Some("playback finished (EOS)".to_string()))
                    }
                }
                gst::MessageView::SegmentDone(_) => {
                    if self.args.loop_playback && !self.still {
                        self.segment_seek_to_start()?;
                        self.loops += 1;
                    }
                    Ok(None)
                }
                gst::MessageView::Error(err) => Err(format!(
                    "playback error from {}: {}",
                    err.src().map(|s| s.path_string()).unwrap_or_default(),
                    err.error()
                )),
                _ => Ok(None),
            }
        }

        /// Looping is a segment seek inside this same pipeline — the
        /// process and pipeline are never respawned, which is what
        /// makes the loop seamless (no surface unmap/remap flicker).
        fn segment_seek_to_start(&self) -> Result<(), String> {
            let playbin = self.playbin.as_ref().ok_or("loop seek with no pipeline")?;
            playbin
                .seek(
                    1.0,
                    gst::SeekFlags::SEGMENT | gst::SeekFlags::FLUSH,
                    gst::SeekType::Set,
                    gst::ClockTime::ZERO,
                    gst::SeekType::None,
                    gst::ClockTime::NONE,
                )
                .map_err(|e| format!("loop segment seek failed: {e}"))
        }
    }

    pub fn play(args: &Args, media: &Path) -> Result<String, String> {
        if args.sink == SinkKind::Gtk4 && !cfg!(feature = "gtk4-window") {
            return Err("this hk-renderer was built without the 'gtk4-window' \
                 feature (rebuild with --features gtk4-window); \
                 refusing to fake a window"
                .to_string());
        }
        let control = spawn_control_reader();
        // Gtk.init BEFORE Gst.init (fd-3 pitfall): under a
        // WaylandClient-style launch the compositor hands the
        // connection as fd 3; a GStreamer child process spawned
        // before GTK connects could inherit and steal it. So for
        // the gtk4 sink we do NOT probe (Gst.init) here; the GTK
        // application initializes first and probes in activate.
        #[cfg(feature = "gtk4-window")]
        if args.sink == SinkKind::Gtk4 {
            return gtk_window::run(args, media, control);
        }
        let probe = probe()?;
        if !probe.missing.is_empty() {
            return Err(format!(
                "missing GStreamer elements: {}",
                probe.missing.join(", ")
            ));
        }

        // Headless / auto: bus loop with control + heartbeat polling.
        let mut player = Player::new(args, &probe, media);
        player.load(media)?;
        let result = run_loop(&mut player, &control);
        player.teardown_pipeline();
        result
    }

    fn run_loop(player: &mut Player, control: &Receiver<Command>) -> Result<String, String> {
        loop {
            // Drain control commands (non-blocking).
            loop {
                match control.try_recv() {
                    Ok(Command::Pause) => player.pause(),
                    Ok(Command::Resume) => player.resume(),
                    Ok(Command::Load(path)) => {
                        if !path.is_file() {
                            return Err(format!("load: media file not found: {}", path.display()));
                        }
                        player.load(&path)?;
                    }
                    Ok(Command::Shutdown) => {
                        return Ok("shutdown requested by supervisor".to_string())
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        return Ok("control channel closed; shutting down".to_string())
                    }
                }
            }

            if let Some(bus) = player.bus.clone() {
                if let Some(message) = bus.timed_pop_filtered(
                    gst::ClockTime::from_mseconds(200),
                    &[
                        gst::MessageType::Eos,
                        gst::MessageType::Error,
                        gst::MessageType::SegmentDone,
                    ],
                ) {
                    if let Some(detail) = player.handle_message(&message)? {
                        return Ok(detail);
                    }
                }
            } else {
                // Still image: no pipeline, just wait for commands.
                std::thread::sleep(Duration::from_millis(200));
            }
            player.heartbeat_if_due();
        }
    }

    /// GTK4 renderer window (v9). Launched by the extension via
    /// Meta.WaylandClient; title encodes the monitor index and
    /// the extension adopts the window as a DESKTOP toplevel.
    #[cfg(feature = "gtk4-window")]
    mod gtk_window {
        use std::cell::RefCell;
        use std::path::Path;
        use std::rc::Rc;
        use std::sync::mpsc::Receiver;
        use std::time::Duration;

        use gtk::prelude::*;
        use gtk4 as gtk;

        use super::Player;
        use crate::{Args, Command};

        pub fn run(
            args: &Args,
            media: &Path,
            control: Receiver<Command>,
        ) -> Result<String, String> {
            let app = gtk::Application::builder()
                .application_id("net.hotshells.HKLiveWallpaper.Renderer")
                .flags(gtk::gio::ApplicationFlags::NON_UNIQUE)
                .build();

            let result: Rc<RefCell<Option<Result<String, String>>>> = Rc::new(RefCell::new(None));
            let args_owned = args.clone();
            let media_owned = media.to_path_buf();
            let control = Rc::new(RefCell::new(Some(control)));
            let result_clone = Rc::clone(&result);

            app.connect_activate(move |app| {
                // GTK is initialized now; safe to Gst.init/probe.
                let probe = match super::probe() {
                    Ok(p) if p.missing.is_empty() && p.gtk4paintablesink => p,
                    Ok(p) => {
                        *result_clone.borrow_mut() = Some(Err(format!(
                            "missing GStreamer elements: {} (gtk4paintablesink={})",
                            p.missing.join(", "),
                            p.gtk4paintablesink
                        )));
                        app.quit();
                        return;
                    }
                    Err(e) => {
                        *result_clone.borrow_mut() = Some(Err(e));
                        app.quit();
                        return;
                    }
                };
                let picture = gtk::Picture::new();
                // One standard fit: always cover the screen.
                picture.set_content_fit(gtk::ContentFit::Cover);
                picture.set_can_shrink(true);
                picture.set_hexpand(true);
                picture.set_vexpand(true);
                // GraphicsOffload (v7): DMA-BUF frames go to a
                // Wayland subsurface, bypassing GSK texture upload
                // (the green-line path) and CPU copies. Black
                // background so letterbox/empty frames are black,
                // never transparent desktop bleed.
                let offload = gtk::GraphicsOffload::new(Some(&picture));
                // v9: offload with the default direct pipeline
                // (DESKTOP toplevel); disabled only for the BGRA
                // fallback, which is GSK-drawn.
                offload.set_enabled(if args_owned.pipeline_bgra {
                    gtk::GraphicsOffloadEnabled::Disabled
                } else {
                    gtk::GraphicsOffloadEnabled::Enabled
                });
                offload.set_property("black-background", true);
                // Monitor-size minimum: Mutter sends the WORK AREA
                // as configure_bounds and GTK clamps relayout to
                // it, shrinking the window by the panel height.
                // A monitor-sized minimum on the offload child
                // defeats the clamp (Mabel pitfall, adopted).
                if let (Some(w), Some(h)) = (args_owned.width, args_owned.height) {
                    offload.set_size_request(w as i32, h as i32);
                }

                // v9: window is monitor-sized from birth,
                // picture content-fit cover fills it. The
                // extension launched us via WaylandClient and
                // adopts this window as a DESKTOP toplevel
                // (set_type/stick/move_resize/lower) — the window
                // itself is the desktop layer, no reparent/clone.
                let window = gtk::ApplicationWindow::builder()
                    .application(app)
                    .title(&args_owned.title)
                    .decorated(false)
                    .resizable(true)
                    .deletable(false)
                    .focusable(false)
                    .default_width(args_owned.width.unwrap_or(1280) as i32)
                    .default_height(args_owned.height.unwrap_or(720) as i32)
                    .child(&offload)
                    .build();
                // Empty input region + monitor minimum on
                // enter-monitor: clicks pass to desktop/icons,
                // size follows the actual monitor.
                window.connect_realize(|win| {
                    if let Some(surface) = win.surface() {
                        surface.set_input_region(Some(&gtk::cairo::Region::create()));
                        let win_weak = win.downgrade();
                        surface.connect_enter_monitor(move |_s, monitor| {
                            let geo = monitor.geometry();
                            if let Some(win) = win_weak.upgrade() {
                                if let Some(child) = win.child() {
                                    child.set_size_request(geo.width(), geo.height());
                                }
                            }
                        });
                    }
                });

                let mut player = Player::new(&args_owned, &probe, &media_owned);
                player.picture = Some(picture);
                if let Err(e) = player.load(&media_owned) {
                    *result_clone.borrow_mut() = Some(Err(e));
                    app.quit();
                    return;
                }
                let player = Rc::new(RefCell::new(player));
                let control = control.borrow_mut().take();
                let Some(control) = control else {
                    *result_clone.borrow_mut() =
                        Some(Err("renderer window activated twice".to_string()));
                    app.quit();
                    return;
                };

                window.present();

                let app_weak = app.downgrade();
                let result_tick = Rc::clone(&result_clone);
                gtk::glib::timeout_add_local(Duration::from_millis(100), move || {
                    let mut player = player.borrow_mut();
                    // Control commands.
                    loop {
                        match control.try_recv() {
                            Ok(Command::Pause) => player.pause(),
                            Ok(Command::Resume) => player.resume(),
                            Ok(Command::Load(path)) => {
                                if !path.is_file() {
                                    *result_tick.borrow_mut() = Some(Err(format!(
                                        "load: media file not found: {}",
                                        path.display()
                                    )));
                                    if let Some(app) = app_weak.upgrade() {
                                        app.quit();
                                    }
                                    return gtk::glib::ControlFlow::Break;
                                }
                                if let Err(e) = player.load(&path) {
                                    *result_tick.borrow_mut() = Some(Err(e));
                                    if let Some(app) = app_weak.upgrade() {
                                        app.quit();
                                    }
                                    return gtk::glib::ControlFlow::Break;
                                }
                            }
                            Ok(Command::Shutdown) => {
                                *result_tick.borrow_mut() =
                                    Some(Ok("shutdown requested by supervisor".to_string()));
                                player.teardown_pipeline();
                                if let Some(app) = app_weak.upgrade() {
                                    app.quit();
                                }
                                return gtk::glib::ControlFlow::Break;
                            }
                            Err(std::sync::mpsc::TryRecvError::Empty) => break,
                            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                                *result_tick.borrow_mut() =
                                    Some(Ok("control channel closed; shutting down".to_string()));
                                player.teardown_pipeline();
                                if let Some(app) = app_weak.upgrade() {
                                    app.quit();
                                }
                                return gtk::glib::ControlFlow::Break;
                            }
                        }
                    }
                    // Bus messages (non-blocking drain).
                    if let Some(bus) = player.bus.clone() {
                        while let Some(message) = bus.pop_filtered(&[
                            gstreamer::MessageType::Eos,
                            gstreamer::MessageType::Error,
                            gstreamer::MessageType::SegmentDone,
                        ]) {
                            match player.handle_message(&message) {
                                Ok(Some(detail)) => {
                                    *result_tick.borrow_mut() = Some(Ok(detail));
                                    player.teardown_pipeline();
                                    if let Some(app) = app_weak.upgrade() {
                                        app.quit();
                                    }
                                    return gtk::glib::ControlFlow::Break;
                                }
                                Ok(None) => {}
                                Err(e) => {
                                    *result_tick.borrow_mut() = Some(Err(e));
                                    player.teardown_pipeline();
                                    if let Some(app) = app_weak.upgrade() {
                                        app.quit();
                                    }
                                    return gtk::glib::ControlFlow::Break;
                                }
                            }
                        }
                    }
                    player.tick_frame_hold();
                    player.heartbeat_if_due();
                    gtk::glib::ControlFlow::Continue
                });
            });

            // Empty argv: our own CLI was already parsed; GTK must not
            // reinterpret renderer flags.
            let exit = app.run_with_args::<&str>(&[]);
            let outcome = result.borrow_mut().take();
            match outcome {
                Some(res) => res,
                None => {
                    if exit == gtk::glib::ExitCode::SUCCESS {
                        Ok("renderer window closed".to_string())
                    } else {
                        Err(format!("gtk application exited with {exit:?}"))
                    }
                }
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::classify_decoder;

        #[test]
        fn decoder_classification_is_honest() {
            assert_eq!(classify_decoder("nvh264dec"), Some(("nvdec", true)));
            assert_eq!(classify_decoder("vah264dec"), Some(("vaapi", true)));
            assert_eq!(classify_decoder("avdec_h264"), Some(("software", false)));
            assert_eq!(classify_decoder("vp9dec"), Some(("software", false)));
            assert_eq!(classify_decoder("videoconvert"), None);
            assert_eq!(classify_decoder("playbin3"), None);
        }
    }
}
