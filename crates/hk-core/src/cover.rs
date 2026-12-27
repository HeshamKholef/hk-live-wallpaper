//! Cover-fit geometry — the one HK scaling rule.
//!
//! Hesham's rule (2026-12-20, reaffirmed in the remake brief): the
//! wallpaper always covers the whole display, no black bars, no
//! fit/stretch options. This module is the single pure-math home for
//! that rule so the Linux renderer, the Windows Media Foundation
//! renderer and the shader stage all crop identically.
//!
//! Two forms are provided:
//! - [`cover_source_rect`]: normalized source rectangle to sample
//!   (what MF `TransferVideoFrame` / a shader UV transform wants).
//! - [`cover_dest_rect`]: destination rectangle larger than the
//!   display, centered (what a swapchain blit / GtkPicture wants).

/// Normalized source rectangle `[left, top, right, bottom]` in
/// `0.0..=1.0` that cover-crops media of `media_w`×`media_h` onto a
/// display of `disp_w`×`disp_h`. Degenerate inputs return the full
/// frame rather than NaN — a wrong crop beats a black desktop.
pub fn cover_source_rect(media_w: u32, media_h: u32, disp_w: u32, disp_h: u32) -> [f32; 4] {
    if media_w == 0 || media_h == 0 || disp_w == 0 || disp_h == 0 {
        return [0.0, 0.0, 1.0, 1.0];
    }
    let media_aspect = media_w as f32 / media_h as f32;
    let disp_aspect = disp_w as f32 / disp_h as f32;
    if media_aspect > disp_aspect {
        // Media is wider: crop left/right.
        let visible = disp_aspect / media_aspect;
        let inset = (1.0 - visible) / 2.0;
        [inset, 0.0, 1.0 - inset, 1.0]
    } else {
        // Media is taller (or equal): crop top/bottom.
        let visible = media_aspect / disp_aspect;
        let inset = (1.0 - visible) / 2.0;
        [0.0, inset, 1.0, 1.0 - inset]
    }
}

/// Destination rectangle `(x, y, w, h)` in display pixels: media
/// scaled so it fully covers the display, centered, overflow cropped
/// by the surface. `x`/`y` are ≤ 0 when cropping on that axis.
pub fn cover_dest_rect(
    media_w: u32,
    media_h: u32,
    disp_w: u32,
    disp_h: u32,
) -> (i32, i32, u32, u32) {
    if media_w == 0 || media_h == 0 || disp_w == 0 || disp_h == 0 {
        return (0, 0, disp_w, disp_h);
    }
    let scale = (disp_w as f32 / media_w as f32).max(disp_h as f32 / media_h as f32);
    let w = (media_w as f32 * scale).ceil() as u32;
    let h = (media_h as f32 * scale).ceil() as u32;
    let x = (disp_w as i32 - w as i32) / 2;
    let y = (disp_h as i32 - h as i32) / 2;
    (x, y, w, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_aspect_is_full_frame() {
        assert_eq!(
            cover_source_rect(1920, 1080, 1920, 1080),
            [0.0, 0.0, 1.0, 1.0]
        );
        assert_eq!(cover_dest_rect(1920, 1080, 1920, 1080), (0, 0, 1920, 1080));
    }

    #[test]
    fn portrait_media_on_landscape_display_crops_top_bottom() {
        // 1080x1920 phone video on 1920x1080: visible height fraction
        // = (1080/1920) / (1920/1080) = 0.3164, inset 0.3418 each side.
        let r = cover_source_rect(1080, 1920, 1920, 1080);
        assert_eq!(r[0], 0.0);
        assert_eq!(r[2], 1.0);
        assert!((r[1] - 0.3418).abs() < 0.001, "{r:?}");
        assert!((r[3] - 0.6582).abs() < 0.001, "{r:?}");
        let (x, y, w, h) = cover_dest_rect(1080, 1920, 1920, 1080);
        assert_eq!((x, w), (0, 1920));
        assert!(h > 1080 && y < 0, "must overflow vertically: {y} {h}");
    }

    #[test]
    fn ultrawide_media_crops_left_right() {
        let r = cover_source_rect(3440, 1440, 1920, 1080);
        assert_eq!((r[1], r[3]), (0.0, 1.0));
        assert!(r[0] > 0.0 && r[2] < 1.0);
        // Centered: insets equal.
        assert!((r[0] - (1.0 - r[2])).abs() < f32::EPSILON);
    }

    #[test]
    fn degenerate_inputs_never_nan() {
        assert_eq!(cover_source_rect(0, 0, 1920, 1080), [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(cover_dest_rect(0, 1080, 1920, 1080), (0, 0, 1920, 1080));
    }

    #[test]
    fn dest_always_covers_display() {
        for (mw, mh) in [
            (640, 480),
            (1080, 1920),
            (3440, 1440),
            (800, 800),
            (3840, 2160),
        ] {
            let (x, y, w, h) = cover_dest_rect(mw, mh, 1920, 1080);
            assert!(
                x <= 0 && y <= 0 && x + w as i32 >= 1920 && y + h as i32 >= 1080,
                "{mw}x{mh} -> {x},{y} {w}x{h} leaves a gap"
            );
        }
    }
}
