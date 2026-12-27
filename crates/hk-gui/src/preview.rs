//! Right preview panel: live-ish preview, wallpaper info, Apply/Stop,
//! display assignment, playback status.
//!
//! Preview honesty: images show their real thumbnail large; GIFs play
//! their real decoded frames; videos show the real GStreamer poster
//! frame (the desktop itself is the live preview once applied).
//! Apply/Stop drive the Linux supervisor + GNOME extension (M3/M4);
//! Windows WorkerW is M5 and says so honestly.

use std::time::Duration;

use eframe::egui::{self, Color32, Frame, RichText, ScrollArea};
use hk_core::MediaKind;

use crate::app::{HkApp, ThumbState};
use crate::theme;
use crate::widgets;

impl HkApp {
    pub(crate) fn preview_panel(&mut self, ui: &mut egui::Ui) {
        ui.add_space(14.0);
        ui.label(
            RichText::new("Preview")
                .size(16.0)
                .strong()
                .color(theme::TEXT),
        );
        ui.add_space(8.0);
        ScrollArea::vertical().show(ui, |ui| match self.selected().cloned() {
            Some(wallpaper) => {
                self.request_thumbnail(&wallpaper);
                self.preview_image(ui, &wallpaper);
                ui.add_space(10.0);
                Frame::new()
                    .fill(theme::CARD)
                    .stroke(theme::border_stroke())
                    .corner_radius(theme::card_radius())
                    .inner_margin(14)
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(widgets::kind_label(wallpaper.kind))
                                .size(12.0)
                                .strong()
                                .color(theme::ACCENT),
                        );
                        ui.label(
                            RichText::new(&wallpaper.original_name)
                                .size(15.0)
                                .color(theme::TEXT),
                        );
                        ui.add_space(6.0);
                        widgets::info_row(ui, "Kind", wallpaper.kind.as_str());
                        widgets::info_row(ui, "Size", &widgets::human_size(wallpaper.size_bytes));
                        if let Some(ThumbState::Ready(_, meta)) = self.thumbs.get(&wallpaper.id) {
                            widgets::info_row(
                                ui,
                                "Dimensions",
                                &format!("{} × {}", meta.width, meta.height),
                            );
                            if let Some(duration) = meta.duration_secs {
                                widgets::info_row(
                                    ui,
                                    "Duration",
                                    &widgets::format_duration(duration),
                                );
                            }
                        }
                        widgets::info_row(
                            ui,
                            "Added",
                            &widgets::format_date(wallpaper.added_at_unix),
                        );
                        widgets::info_row(
                            ui,
                            "SHA-256",
                            &format!("{}…", &wallpaper.sha256[..12.min(wallpaper.sha256.len())]),
                        );
                        widgets::info_row(
                            ui,
                            "Favorite",
                            if wallpaper.favorite { "yes" } else { "no" },
                        );
                    });
                ui.add_space(12.0);
                self.display_assignment(ui, &wallpaper);
                ui.add_space(10.0);
                let apply =
                    egui::Button::new(RichText::new("Apply").color(Color32::WHITE).strong())
                        .fill(theme::ACCENT)
                        .corner_radius(8)
                        .min_size(egui::vec2(ui.available_width(), 32.0));
                if ui.add(apply).clicked() {
                    self.apply_selected();
                }
                ui.add_space(6.0);
                let stop = egui::Button::new(RichText::new("Stop").color(theme::TEXT))
                    .fill(theme::SURFACE)
                    .stroke(theme::border_stroke())
                    .corner_radius(8)
                    .min_size(egui::vec2(ui.available_width(), 32.0));
                if ui.add(stop).clicked() {
                    self.stop();
                }
                ui.add_space(6.0);
                // Playback controls for the applied playlist /
                // shared library folder (daemon-owned).
                ui.horizontal(|ui| {
                    let next = egui::Button::new("Next")
                        .corner_radius(8)
                        .min_size(egui::vec2(ui.available_width() / 2.0 - 3.0, 32.0));
                    if ui.add(next).clicked() {
                        self.next_wallpaper();
                    }
                    let pause_label = if self.playback_paused {
                        "Resume"
                    } else {
                        "Pause"
                    };
                    let pause = egui::Button::new(pause_label)
                        .corner_radius(8)
                        .min_size(egui::vec2(ui.available_width(), 32.0));
                    if ui.add(pause).clicked() {
                        self.toggle_pause();
                    }
                });
                ui.add_space(8.0);
                ui.label(
                    RichText::new(self.playback_label.clone())
                        .size(12.0)
                        .color(theme::MUTED),
                );
                ui.add_space(8.0);
                let fav_label = if wallpaper.favorite {
                    "Remove from favorites"
                } else {
                    "Add to favorites"
                };
                if ui.button(fav_label).clicked() {
                    self.toggle_favorite(&wallpaper);
                }
                if ui.button("Remove from vault…").clicked() {
                    self.confirm_remove_wallpaper = Some(wallpaper.clone());
                }
            }
            None => {
                ui.label(
                    RichText::new("Select a wallpaper in the gallery to preview it here.")
                        .color(theme::MUTED),
                );
            }
        });
    }

    fn preview_image(&mut self, ui: &mut egui::Ui, wallpaper: &hk_core::Wallpaper) {
        let width = ui.available_width();
        let height = width * 9.0 / 16.0;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
        let painter = ui.painter();
        painter.rect_filled(rect, 12, theme::CARD);

        // Animated GIF preview: real decoded frames, timed.
        if wallpaper.kind == MediaKind::Gif {
            if let Some(preview) = &self.gif_preview {
                if preview.wallpaper_id == wallpaper.id && !preview.frames.is_empty() {
                    let total_ms: u64 = preview.frames.iter().map(|(_, d)| *d as u64).sum();
                    let elapsed_ms = preview.started.elapsed().as_millis() as u64 % total_ms.max(1);
                    let mut acc = 0u64;
                    let mut current = &preview.frames[0];
                    for frame in &preview.frames {
                        acc += frame.1 as u64;
                        if elapsed_ms < acc {
                            current = frame;
                            break;
                        }
                    }
                    draw_cover(painter, rect, &current.0);
                    ui.ctx()
                        .request_repaint_after(Duration::from_millis(current.1 as u64));
                    return;
                }
            }
            if self.gif_loading_for == Some(wallpaper.id) {
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "Decoding GIF preview…",
                    egui::FontId::proportional(13.0),
                    theme::MUTED,
                );
                return;
            }
        }

        match self.thumbs.get(&wallpaper.id) {
            Some(ThumbState::Ready(texture, _)) => {
                draw_cover(painter, rect, texture);
                if wallpaper.kind == MediaKind::Video {
                    // Poster frame, labelled as such.
                    let label_rect = egui::Rect::from_min_size(
                        rect.left_bottom() + egui::vec2(8.0, -26.0),
                        egui::vec2(150.0, 18.0),
                    );
                    painter.rect_filled(label_rect, 6, Color32::from_black_alpha(170));
                    painter.text(
                        label_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "poster frame",
                        egui::FontId::proportional(11.0),
                        Color32::WHITE,
                    );
                }
            }
            Some(ThumbState::Loading) | None => {
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "Generating preview…",
                    egui::FontId::proportional(13.0),
                    theme::MUTED,
                );
            }
            Some(ThumbState::Failed(error)) => {
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    widgets::kind_label(wallpaper.kind),
                    egui::FontId::proportional(16.0),
                    theme::ACCENT,
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!("Preview unavailable: {error}"))
                        .size(11.0)
                        .color(theme::WARN),
                );
            }
        }
        if wallpaper.kind == MediaKind::Video {
            ui.add_space(4.0);
            ui.label(
                RichText::new("Poster frame shown; Apply to see it live on the desktop.")
                    .size(11.0)
                    .color(theme::MUTED),
            );
        }
    }

    fn display_assignment(&mut self, ui: &mut egui::Ui, wallpaper: &hk_core::Wallpaper) {
        if self.displays.is_none() {
            self.refresh_displays();
        }
        widgets::section_heading(ui, "Display");
        match &self.displays {
            Some(Ok(displays)) if !displays.is_empty() => {
                let current_label = displays
                    .iter()
                    .find(|d| Some(&d.id) == self.selected_display_id.as_ref())
                    .map(|d| format!("{} ({}×{})", d.name, d.width, d.height))
                    .unwrap_or_else(|| "Select display".to_string());
                let mut chosen: Option<String> = None;
                egui::ComboBox::from_id_salt("hk_preview_display")
                    .selected_text(current_label)
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        for display in displays {
                            let label = format!(
                                "{} ({}×{}){}",
                                display.name,
                                display.width,
                                display.height,
                                if display.primary { " · primary" } else { "" }
                            );
                            if ui
                                .selectable_label(
                                    self.selected_display_id.as_deref()
                                        == Some(display.id.as_str()),
                                    label,
                                )
                                .clicked()
                            {
                                chosen = Some(display.id.clone());
                            }
                        }
                    });
                if let Some(id) = chosen {
                    self.selected_display_id = Some(id);
                }
                if let Some(display_id) = self.selected_display_id.clone() {
                    let assigned = self.settings.display_assignments.get(&display_id);
                    if assigned == Some(&wallpaper.id) {
                        ui.label(
                            RichText::new(
                                "Assigned to this display (saved; Apply attaches it there).",
                            )
                            .size(12.0)
                            .color(theme::ACCENT),
                        );
                    } else if ui.button("Assign to this display").clicked() {
                        self.settings
                            .display_assignments
                            .insert(display_id, wallpaper.id);
                        self.save_settings();
                        self.set_status(
                            false,
                            format!(
                                "Assigned '{}' to the selected display (saved; \
                                 Apply attaches it there)",
                                wallpaper.original_name
                            ),
                        );
                    }
                }
            }
            Some(Ok(_)) => {
                ui.label(
                    RichText::new("No connected displays were reported by the host.")
                        .size(12.0)
                        .color(theme::MUTED),
                );
            }
            Some(Err(error)) => {
                ui.label(
                    RichText::new(format!("Displays unavailable: {error}"))
                        .size(12.0)
                        .color(theme::WARN),
                );
            }
            None => {}
        }
    }
}

/// Draw a texture cover-cropped into `rect` (centre crop, no stretch).
fn draw_cover(painter: &egui::Painter, rect: egui::Rect, texture: &egui::TextureHandle) {
    let tex_size = texture.resolution_vec2();
    if tex_size.x <= 0.0 || tex_size.y <= 0.0 {
        return;
    }
    let scale = (rect.width() / tex_size.x).max(rect.height() / tex_size.y);
    let drawn = tex_size * scale;
    let uv = egui::Rect::from_center_size(
        egui::pos2(0.5, 0.5),
        egui::vec2(rect.width() / drawn.x, rect.height() / drawn.y),
    );
    painter.image(texture.id(), rect, uv, Color32::WHITE);
}
