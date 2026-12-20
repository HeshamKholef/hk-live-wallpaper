//! Small shared UI helpers: formatting, labels, info rows.

use eframe::egui::{self, RichText};
use hk_core::MediaKind;

use crate::theme;

pub fn kind_label(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Image => "IMAGE",
        MediaKind::Gif => "GIF",
        MediaKind::Video => "VIDEO",
    }
}

pub fn is_animated(kind: MediaKind) -> bool {
    matches!(kind, MediaKind::Gif | MediaKind::Video)
}

pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{size:.1} {}", UNITS[unit])
    }
}

pub fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        let cut: String = text.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{cut}…")
    }
}

/// `YYYY-MM-DD` (UTC) from unix seconds, no date crate needed.
/// Civil-from-days algorithm (Howard Hinnant), unit-tested.
pub fn format_date(unix_secs: i64) -> String {
    let days = unix_secs.div_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

pub fn format_duration(secs: f64) -> String {
    let total = secs.round().max(0.0) as u64;
    format!("{}:{:02}", total / 60, total % 60)
}

pub fn info_row(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(12.0).color(theme::MUTED));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(value).size(12.0).color(theme::TEXT));
        });
    });
}

/// Draw a filled 5-point star (the default egui font has no star
/// glyph, so icons are drawn, not typeset).
pub fn draw_star(painter: &egui::Painter, center: egui::Pos2, radius: f32, color: egui::Color32) {
    let mut points = Vec::with_capacity(10);
    for i in 0..10 {
        let angle = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
        let r = if i % 2 == 0 { radius } else { radius * 0.45 };
        points.push(center + egui::vec2(angle.cos() * r, angle.sin() * r));
    }
    painter.add(egui::Shape::convex_polygon(
        points,
        color,
        egui::Stroke::NONE,
    ));
}

/// Draw a filled play triangle.
pub fn draw_play(painter: &egui::Painter, center: egui::Pos2, size: f32, color: egui::Color32) {
    let points = vec![
        center + egui::vec2(-size * 0.4, -size * 0.55),
        center + egui::vec2(-size * 0.4, size * 0.55),
        center + egui::vec2(size * 0.65, 0.0),
    ];
    painter.add(egui::Shape::convex_polygon(
        points,
        color,
        egui::Stroke::NONE,
    ));
}

pub fn section_heading(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(15.0).strong().color(theme::TEXT));
    ui.add_space(4.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_formatting() {
        assert_eq!(format_date(0), "1970-01-01");
        assert_eq!(format_date(1_700_000_000), "2023-11-14");
        assert_eq!(format_date(1_766_000_000), "2025-12-17");
        assert_eq!(format_date(-86_400), "1969-12-31");
    }

    #[test]
    fn size_and_duration_formatting() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(2048), "2.0 KB");
        assert_eq!(human_size(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(format_duration(65.4), "1:05");
        assert_eq!(format_duration(0.0), "0:00");
    }
}
