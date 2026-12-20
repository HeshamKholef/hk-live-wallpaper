//! HK Live Wallpaper visual theme: charcoal surfaces, one orange accent,
//! 16px card corners. Deliberately restrained — no gradients, no glow.

use eframe::egui::{Color32, CornerRadius, Stroke, Style, Visuals};

/// App background, `#17181c`.
pub const BG: Color32 = Color32::from_rgb(0x17, 0x18, 0x1c);
/// Slightly lifted surface for cards and the sidebar.
pub const SURFACE: Color32 = Color32::from_rgb(0x1f, 0x20, 0x25);
/// Card fill.
pub const CARD: Color32 = Color32::from_rgb(0x23, 0x24, 0x2a);
/// Brand accent, `#F26522`.
pub const ACCENT: Color32 = Color32::from_rgb(0xf2, 0x65, 0x22);
/// Primary text.
pub const TEXT: Color32 = Color32::from_rgb(0xe8, 0xe9, 0xeb);
/// Secondary text.
pub const MUTED: Color32 = Color32::from_rgb(0x9a, 0x9d, 0xa6);
/// Hairline borders.
pub const BORDER: Color32 = Color32::from_rgb(0x2e, 0x30, 0x37);
/// Error/status-warning text (kept distinct from the accent).
pub const WARN: Color32 = Color32::from_rgb(0xe8, 0x8a, 0x5a);

/// Card corner radius used across the gallery and panels.
pub const CARD_RADIUS: u8 = 16;

pub fn card_radius() -> CornerRadius {
    CornerRadius::same(CARD_RADIUS)
}

pub fn border_stroke() -> Stroke {
    Stroke::new(1.0, BORDER)
}

/// Build the full egui style for the app.
pub fn style() -> Style {
    let mut visuals = Visuals::dark();
    visuals.panel_fill = BG;
    visuals.window_fill = BG;
    visuals.extreme_bg_color = Color32::from_rgb(0x11, 0x12, 0x15);
    visuals.faint_bg_color = SURFACE;
    visuals.override_text_color = Some(TEXT);
    visuals.selection.bg_fill = ACCENT;
    visuals.selection.stroke = Stroke::new(1.0, ACCENT);
    visuals.hyperlink_color = ACCENT;
    visuals.window_corner_radius = card_radius();
    visuals.menu_corner_radius = CornerRadius::same(8);

    // Widget states: quiet charcoal, orange only for the active/selected edge.
    let w = &mut visuals.widgets;
    w.noninteractive.bg_fill = SURFACE;
    w.noninteractive.corner_radius = CornerRadius::same(8);
    w.noninteractive.bg_stroke = border_stroke();
    w.inactive.bg_fill = SURFACE;
    w.inactive.corner_radius = CornerRadius::same(8);
    w.inactive.bg_stroke = border_stroke();
    w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    w.hovered.bg_fill = CARD;
    w.hovered.corner_radius = CornerRadius::same(8);
    w.hovered.bg_stroke = Stroke::new(1.0, ACCENT);
    w.hovered.fg_stroke = Stroke::new(1.0, TEXT);
    w.active.bg_fill = CARD;
    w.active.corner_radius = CornerRadius::same(8);
    w.active.bg_stroke = Stroke::new(1.0, ACCENT);
    w.active.fg_stroke = Stroke::new(1.0, ACCENT);
    w.open.bg_fill = CARD;
    w.open.corner_radius = CornerRadius::same(8);
    w.open.bg_stroke = border_stroke();

    let mut style = Style {
        visuals,
        ..Style::default()
    };
    style.spacing.item_spacing = eframe::egui::vec2(10.0, 10.0);
    // Smaller rectangular buttons, 8px curved edges, no pills
    // (Hesham 2026-12-20).
    style.spacing.button_padding = eframe::egui::vec2(10.0, 5.0);
    style
}
