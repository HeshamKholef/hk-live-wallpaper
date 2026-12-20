//! Thumbnail generation and on-disk caching (M2).
//!
//! Cache layout (reserved by hk-core): `<vault>/thumbs/<sha256>.jpg`,
//! keyed by content hash, so a thumbnail can never belong to the wrong
//! wallpaper and duplicates share one thumbnail. Generation runs on
//! background threads (see `jobs`); this module is the pure work:
//!
//! - Image: decoded with the `image` crate, resized to fit
//!   [`THUMB_MAX_W`]×[`THUMB_MAX_H`], saved as JPEG.
//! - GIF: first frame, same treatment. Animated preview frames are
//!   decoded separately by [`gif_preview_frames`].
//! - Video: poster frame via GStreamer (feature `gstreamer`, on by
//!   default). Without the feature — or if decoding fails — the caller
//!   shows a labelled placeholder; nothing is faked.
//!
//! A sidecar `<sha256>.json` records the source dimensions (and video
//! duration when known) so the preview panel can show real metadata
//! without re-decoding.

use std::path::{Path, PathBuf};

use hk_core::{MediaKind, Wallpaper};
use serde::{Deserialize, Serialize};

/// Thumbnail bounding box. Cards render ~16:9; 480×270 stays crisp on
/// HiDPI without bloating the cache.
pub const THUMB_MAX_W: u32 = 480;
pub const THUMB_MAX_H: u32 = 270;
/// Cap on decoded GIF preview frames (memory bound).
pub const GIF_PREVIEW_MAX_FRAMES: usize = 90;
/// GIF preview bounding box.
pub const GIF_PREVIEW_MAX_W: u32 = 480;
pub const GIF_PREVIEW_MAX_H: u32 = 270;

/// Real source metadata learned while thumbnailing.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MediaMeta {
    pub width: u32,
    pub height: u32,
    /// Video duration in seconds, when the decoder reported it.
    pub duration_secs: Option<f64>,
}

/// Cache file name for a content hash: `<sha256>.jpg`.
pub fn thumb_file_name(sha256: &str) -> String {
    format!("{sha256}.jpg")
}

/// Full cache path for a wallpaper's thumbnail.
pub fn thumb_path(thumbs_dir: &Path, sha256: &str) -> PathBuf {
    thumbs_dir.join(thumb_file_name(sha256))
}

/// Sidecar metadata path for a content hash.
pub fn meta_path(thumbs_dir: &Path, sha256: &str) -> PathBuf {
    thumbs_dir.join(format!("{sha256}.json"))
}

/// Load cached metadata sidecar, if present and valid.
pub fn load_meta(thumbs_dir: &Path, sha256: &str) -> Option<MediaMeta> {
    let text = std::fs::read_to_string(meta_path(thumbs_dir, sha256)).ok()?;
    serde_json::from_str(&text).ok()
}

/// Fit `(w, h)` inside `(max_w, max_h)` preserving aspect ratio, never
/// upscaling. Pure helper, unit-tested.
pub fn fit_within(w: u32, h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    if w == 0 || h == 0 {
        return (0, 0);
    }
    if w <= max_w && h <= max_h {
        return (w, h);
    }
    let scale = (max_w as f64 / w as f64).min(max_h as f64 / h as f64);
    (
        ((w as f64 * scale).round() as u32).max(1),
        ((h as f64 * scale).round() as u32).max(1),
    )
}

/// Ensure a cached thumbnail exists for `wallpaper`, generating it if
/// needed. Returns the thumbnail path and source metadata. Errors are
/// descriptive strings for the UI status line; the caller falls back
/// to a labelled placeholder card.
pub fn ensure_thumbnail(
    vault_root: &Path,
    wallpaper: &Wallpaper,
) -> Result<(PathBuf, MediaMeta), String> {
    let thumbs_dir = vault_root.join("thumbs");
    std::fs::create_dir_all(&thumbs_dir)
        .map_err(|e| format!("cannot create thumbnail cache: {e}"))?;
    let dest = thumb_path(&thumbs_dir, &wallpaper.sha256);
    if dest.is_file() {
        if let Some(meta) = load_meta(&thumbs_dir, &wallpaper.sha256) {
            return Ok((dest, meta));
        }
        // Thumbnail exists but metadata sidecar is missing/corrupt:
        // regenerate both so the panel never shows guessed metadata.
    }
    let src = vault_root.join(&wallpaper.stored_rel_path);
    if !src.is_file() {
        return Err(format!(
            "stored file for '{}' is missing from the vault",
            wallpaper.original_name
        ));
    }
    let (image, meta) = match wallpaper.kind {
        MediaKind::Image | MediaKind::Gif => decode_image(&src)?,
        MediaKind::Video => decode_video_poster(&src)?,
    };
    let (tw, th) = fit_within(image.width(), image.height(), THUMB_MAX_W, THUMB_MAX_H);
    let thumb = if (tw, th) == (image.width(), image.height()) {
        image
    } else {
        image.resize_exact(tw, th, image::imageops::FilterType::Triangle)
    };
    // Write via temp + rename so a crash never leaves a half JPEG that
    // the cache would then trust forever.
    let tmp = thumbs_dir.join(format!(
        ".{}.tmp-{}.jpg",
        wallpaper.sha256,
        std::process::id()
    ));
    thumb
        .to_rgb8()
        .save_with_format(&tmp, image::ImageFormat::Jpeg)
        .map_err(|e| format!("cannot write thumbnail: {e}"))?;
    std::fs::rename(&tmp, &dest).map_err(|e| format!("cannot store thumbnail: {e}"))?;
    if let Ok(json) = serde_json::to_string(&meta) {
        let _ = std::fs::write(meta_path(&thumbs_dir, &wallpaper.sha256), json);
    }
    Ok((dest, meta))
}

fn decode_image(src: &Path) -> Result<(image::DynamicImage, MediaMeta), String> {
    let image = image::ImageReader::open(src)
        .map_err(|e| format!("cannot open image: {e}"))?
        .with_guessed_format()
        .map_err(|e| format!("cannot detect image format: {e}"))?
        .decode()
        .map_err(|e| format!("cannot decode image: {e}"))?;
    let meta = MediaMeta {
        width: image.width(),
        height: image.height(),
        duration_secs: None,
    };
    Ok((image, meta))
}

/// One decoded GIF preview frame: RGBA pixels + display delay.
pub struct GifFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub delay_ms: u32,
}

/// Decode up to [`GIF_PREVIEW_MAX_FRAMES`] frames of a GIF, resized to
/// the preview box, for animated preview in the panel. Runs on a
/// background thread; errors are honest strings.
pub fn gif_preview_frames(src: &Path) -> Result<Vec<GifFrame>, String> {
    use image::AnimationDecoder;
    let file = std::fs::File::open(src).map_err(|e| format!("cannot open GIF: {e}"))?;
    let decoder = image::codecs::gif::GifDecoder::new(std::io::BufReader::new(file))
        .map_err(|e| format!("cannot decode GIF: {e}"))?;
    let mut frames = Vec::new();
    for frame in decoder.into_frames() {
        if frames.len() >= GIF_PREVIEW_MAX_FRAMES {
            break;
        }
        let frame = frame.map_err(|e| format!("cannot decode GIF frame: {e}"))?;
        let (numer, denom) = frame.delay().numer_denom_ms();
        let delay_ms = numer.checked_div(denom).unwrap_or(100).max(20);
        let image = image::DynamicImage::ImageRgba8(frame.into_buffer());
        let (tw, th) = fit_within(
            image.width(),
            image.height(),
            GIF_PREVIEW_MAX_W,
            GIF_PREVIEW_MAX_H,
        );
        let resized = if (tw, th) == (image.width(), image.height()) {
            image
        } else {
            image.resize_exact(tw, th, image::imageops::FilterType::Triangle)
        };
        let rgba = resized.to_rgba8();
        frames.push(GifFrame {
            width: rgba.width(),
            height: rgba.height(),
            rgba: rgba.into_raw(),
            delay_ms,
        });
    }
    if frames.is_empty() {
        return Err("GIF contains no frames".to_string());
    }
    Ok(frames)
}

#[cfg(not(feature = "gstreamer"))]
fn decode_video_poster(_src: &Path) -> Result<(image::DynamicImage, MediaMeta), String> {
    Err(
        "video poster frames need the GStreamer build feature, which is off in this build"
            .to_string(),
    )
}

/// Grab a poster frame with GStreamer: decode, seek ~1s in (or 10% for
/// short clips), pull one RGB frame from an appsink. Software decode
/// is fine here — this is a single thumbnail frame, and we make no
/// hardware-decode claim for it.
#[cfg(feature = "gstreamer")]
fn decode_video_poster(src: &Path) -> Result<(image::DynamicImage, MediaMeta), String> {
    use gstreamer::prelude::*;
    use gstreamer_app::AppSink;

    gstreamer::init().map_err(|e| format!("GStreamer init failed: {e}"))?;
    let uri = gstreamer::glib::filename_to_uri(src, None)
        .map_err(|e| format!("cannot build file URI: {e}"))?;
    let pipeline = gstreamer::parse::launch(&format!(
        "uridecodebin uri=\"{uri}\" ! videoconvert ! video/x-raw,format=RGB ! appsink name=sink max-buffers=1 drop=true"
    ))
    .map_err(|e| format!("cannot build poster pipeline: {e}"))?
    .downcast::<gstreamer::Pipeline>()
    .map_err(|_| "poster pipeline is not a Pipeline".to_string())?;
    let sink = pipeline
        .by_name("sink")
        .ok_or("poster pipeline has no appsink")?
        .downcast::<AppSink>()
        .map_err(|_| "poster sink is not an appsink".to_string())?;

    let result = (|| {
        pipeline
            .set_state(gstreamer::State::Paused)
            .map_err(|e| format!("poster pipeline failed to pause: {e}"))?;
        // Wait for preroll so duration/seek are meaningful.
        let bus = pipeline.bus().ok_or("poster pipeline has no bus")?;
        let _ = bus.timed_pop_filtered(
            gstreamer::ClockTime::from_seconds(10),
            &[
                gstreamer::MessageType::AsyncDone,
                gstreamer::MessageType::Error,
            ],
        );
        let duration = pipeline.query_duration::<gstreamer::ClockTime>();
        let duration_secs = duration.map(|d| d.nseconds() as f64 / 1e9);
        let seek_to = match duration {
            Some(d) if d > gstreamer::ClockTime::from_seconds(2) => {
                gstreamer::ClockTime::from_seconds(1)
            }
            Some(d) => gstreamer::ClockTime::from_nseconds(d.nseconds() / 10),
            None => gstreamer::ClockTime::ZERO,
        };
        if seek_to > gstreamer::ClockTime::ZERO {
            let _ = pipeline.seek_simple(
                gstreamer::SeekFlags::FLUSH | gstreamer::SeekFlags::KEY_UNIT,
                seek_to,
            );
            let _ = bus.timed_pop_filtered(
                gstreamer::ClockTime::from_seconds(10),
                &[
                    gstreamer::MessageType::AsyncDone,
                    gstreamer::MessageType::Error,
                ],
            );
        }
        let sample = sink
            .try_pull_preroll(gstreamer::ClockTime::from_seconds(10))
            .ok_or("no poster frame decoded (unsupported codec?)")?;
        let caps = sample.caps().ok_or("poster frame has no caps")?;
        let structure = caps.structure(0).ok_or("poster caps are empty")?;
        let width: i32 = structure
            .get("width")
            .map_err(|_| "poster caps have no width")?;
        let height: i32 = structure
            .get("height")
            .map_err(|_| "poster caps have no height")?;
        let buffer = sample.buffer().ok_or("poster sample has no buffer")?;
        let map = buffer
            .map_readable()
            .map_err(|_| "poster buffer is not readable")?;
        let (width, height) = (width.max(0) as u32, height.max(0) as u32);
        // Rows may be padded; rebuild tightly packed RGB.
        let stride = if height > 0 {
            map.len() / height as usize
        } else {
            0
        };
        let mut rgb = Vec::with_capacity((width * height * 3) as usize);
        for row in 0..height as usize {
            let start = row * stride;
            let end = start + (width as usize * 3);
            if end > map.len() {
                return Err("poster frame buffer is truncated".to_string());
            }
            rgb.extend_from_slice(&map[start..end]);
        }
        let image = image::RgbImage::from_raw(width, height, rgb)
            .ok_or("poster frame dimensions do not match its buffer")?;
        Ok((
            image::DynamicImage::ImageRgb8(image),
            MediaMeta {
                width,
                height,
                duration_secs,
            },
        ))
    })();
    let _ = pipeline.set_state(gstreamer::State::Null);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(label: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "hk-gui-thumb-test-{label}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn cache_paths_are_keyed_by_hash() {
        let dir = Path::new("/vault/thumbs");
        assert_eq!(
            thumb_path(dir, "abc123"),
            PathBuf::from("/vault/thumbs/abc123.jpg")
        );
        assert_eq!(
            meta_path(dir, "abc123"),
            PathBuf::from("/vault/thumbs/abc123.json")
        );
        assert_eq!(thumb_file_name("deadbeef"), "deadbeef.jpg");
    }

    #[test]
    fn fit_within_preserves_aspect_and_never_upscales() {
        assert_eq!(fit_within(1920, 1080, 480, 270), (480, 270));
        assert_eq!(fit_within(1000, 1000, 480, 270), (270, 270));
        assert_eq!(fit_within(320, 200, 480, 270), (320, 200));
        assert_eq!(fit_within(0, 100, 480, 270), (0, 0));
        assert_eq!(fit_within(10000, 10, 480, 270), (480, 1));
    }

    fn fake_wallpaper(sha: &str, rel: &str, kind: MediaKind) -> Wallpaper {
        Wallpaper {
            id: 1,
            sha256: sha.to_string(),
            original_name: "test.png".to_string(),
            stored_rel_path: rel.to_string(),
            kind,
            size_bytes: 0,
            added_at_unix: 0,
            favorite: false,
        }
    }

    #[test]
    fn image_thumbnail_generates_and_caches() {
        let root = temp_dir("image");
        std::fs::create_dir_all(root.join("media/ab")).unwrap();
        let src = root.join("media/ab/abcdef.png");
        image::RgbImage::from_pixel(960, 540, image::Rgb([242, 101, 34]))
            .save(&src)
            .unwrap();
        let wallpaper = fake_wallpaper("abcdef", "media/ab/abcdef.png", MediaKind::Image);

        let (path, meta) = ensure_thumbnail(&root, &wallpaper).unwrap();
        assert_eq!(path, root.join("thumbs/abcdef.jpg"));
        assert!(path.is_file());
        assert_eq!((meta.width, meta.height), (960, 540));
        let thumb = image::open(&path).unwrap();
        assert_eq!((thumb.width(), thumb.height()), (480, 270));

        // Second call hits the cache (same path, metadata from sidecar).
        let (path2, meta2) = ensure_thumbnail(&root, &wallpaper).unwrap();
        assert_eq!(path2, path);
        assert_eq!(meta2, meta);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn gif_thumbnail_uses_first_frame_and_preview_decodes() {
        let root = temp_dir("gif");
        std::fs::create_dir_all(root.join("media/cd")).unwrap();
        let src = root.join("media/cd/cdefab.gif");
        {
            let file = std::fs::File::create(&src).unwrap();
            let mut encoder = image::codecs::gif::GifEncoder::new(file);
            for shade in [40u8, 200] {
                let frame = image::Frame::new(image::RgbaImage::from_pixel(
                    64,
                    36,
                    image::Rgba([shade, 80, 30, 255]),
                ));
                encoder.encode_frame(frame).unwrap();
            }
        }
        let wallpaper = fake_wallpaper("cdefab", "media/cd/cdefab.gif", MediaKind::Gif);
        let (path, meta) = ensure_thumbnail(&root, &wallpaper).unwrap();
        assert!(path.is_file());
        assert_eq!((meta.width, meta.height), (64, 36));

        let frames = gif_preview_frames(&src).unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!((frames[0].width, frames[0].height), (64, 36));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_stored_file_is_an_honest_error() {
        let root = temp_dir("missing");
        let wallpaper = fake_wallpaper("001122", "media/00/001122.png", MediaKind::Image);
        let err = ensure_thumbnail(&root, &wallpaper).unwrap_err();
        assert!(err.contains("missing"), "unexpected error: {err}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Encode a real 2s WebM with GStreamer, then poster-thumbnail it.
    /// Skips (with a printed reason) if the encoder elements are not
    /// installed — poster decoding itself is what is under test.
    #[cfg(feature = "gstreamer")]
    #[test]
    fn video_poster_thumbnail_generates() {
        use gstreamer::prelude::*;
        let root = temp_dir("video");
        std::fs::create_dir_all(root.join("media/ef")).unwrap();
        let src = root.join("media/ef/ef0123.webm");
        if gstreamer::init().is_err() {
            eprintln!("skipping: GStreamer init failed");
            return;
        }
        let uri = gstreamer::glib::filename_to_uri(&src, None).unwrap();
        let pipeline = match gstreamer::parse::launch(&format!(
            "videotestsrc num-buffers=60 pattern=ball ! video/x-raw,width=320,height=180,framerate=30/1 \
             ! videoconvert ! vp8enc deadline=1 ! webmmux ! filesink location=\"{}\"",
            src.display()
        )) {
            Ok(pipeline) => pipeline,
            Err(e) => {
                eprintln!("skipping: cannot build test encoder pipeline ({e}); uri={uri}");
                return;
            }
        };
        pipeline.set_state(gstreamer::State::Playing).unwrap();
        let bus = pipeline.bus().unwrap();
        let msg = bus.timed_pop_filtered(
            gstreamer::ClockTime::from_seconds(30),
            &[gstreamer::MessageType::Eos, gstreamer::MessageType::Error],
        );
        let _ = pipeline.set_state(gstreamer::State::Null);
        assert!(
            matches!(
                msg.as_ref().map(|m| m.type_()),
                Some(gstreamer::MessageType::Eos)
            ),
            "test video encode did not finish cleanly: {msg:?}"
        );
        assert!(src.is_file() && std::fs::metadata(&src).unwrap().len() > 0);

        let wallpaper = fake_wallpaper("ef0123", "media/ef/ef0123.webm", MediaKind::Video);
        let (path, meta) = ensure_thumbnail(&root, &wallpaper).unwrap();
        assert!(path.is_file());
        assert_eq!((meta.width, meta.height), (320, 180));
        assert!(
            meta.duration_secs.unwrap_or(0.0) > 1.0,
            "duration: {meta:?}"
        );
        let thumb = image::open(&path).unwrap();
        assert_eq!((thumb.width(), thumb.height()), (320, 180));
        let _ = std::fs::remove_dir_all(&root);
    }
}
