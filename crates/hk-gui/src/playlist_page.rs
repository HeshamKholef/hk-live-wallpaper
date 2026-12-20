//! Playlist page: create/rename/delete playlists, add/remove/reorder
//! items, shuffle + rotation interval wired to core settings.

use eframe::egui::{self, Frame, RichText, ScrollArea};
use hk_core::Wallpaper;

use crate::app::HkApp;
use crate::theme;
use crate::widgets;

impl HkApp {
    pub(crate) fn playlist_page(&mut self, ui: &mut egui::Ui) {
        ui.heading(RichText::new("Playlist").color(theme::TEXT));
        ui.add_space(8.0);

        // Create playlist.
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.new_playlist_name)
                    .id(egui::Id::unique("hk_new_playlist_name"))
                    .hint_text("New playlist name…")
                    .desired_width(240.0),
            );
            if ui.button("Create playlist").clicked() {
                let name = self.new_playlist_name.trim().to_string();
                match self.core.create_playlist(&name) {
                    Ok(playlist) => {
                        self.new_playlist_name.clear();
                        self.selected_playlist_id = Some(playlist.id);
                        self.set_status(false, format!("Created playlist '{}'", playlist.name));
                        self.refresh();
                    }
                    Err(e) => self.set_status(true, e.to_string()),
                }
            }
        });
        ui.add_space(12.0);

        if self.playlists.is_empty() {
            Frame::new()
                .fill(theme::SURFACE)
                .stroke(theme::border_stroke())
                .corner_radius(theme::card_radius())
                .inner_margin(24)
                .show(ui, |ui| {
                    ui.label(
                        RichText::new("No playlists yet.")
                            .size(16.0)
                            .color(theme::TEXT),
                    );
                    ui.label(
                        RichText::new(
                            "Create one above, then add wallpapers from the \
                             gallery (right-click a card, Add to playlist) \
                             or from the list below.",
                        )
                        .color(theme::MUTED),
                    );
                });
            self.rotation_controls(ui);
            return;
        }

        // Playlist selector chips.
        let playlists = self.playlists.clone();
        ui.horizontal_wrapped(|ui| {
            for playlist in &playlists {
                let selected = self.selected_playlist_id == Some(playlist.id);
                let active = self.settings.active_playlist_id == Some(playlist.id);
                let label = if active {
                    format!("{} (active)", playlist.name)
                } else {
                    playlist.name.clone()
                };
                if ui.selectable_label(selected, label).clicked() {
                    self.selected_playlist_id = Some(playlist.id);
                    self.refresh_playlist_items();
                }
            }
        });
        ui.add_space(10.0);

        let Some(playlist) = playlists
            .iter()
            .find(|p| Some(p.id) == self.selected_playlist_id)
            .cloned()
        else {
            return;
        };

        // Rename / delete / set active.
        ui.horizontal(|ui| match &mut self.rename_playlist {
            Some((id, text)) if *id == playlist.id => {
                ui.add(
                    egui::TextEdit::singleline(text)
                        .id(egui::Id::unique("hk_rename_playlist"))
                        .desired_width(200.0)
                        .hint_text("Playlist name"),
                );
                if ui.button("Save name").clicked() {
                    let name = text.clone();
                    match self.core.rename_playlist(playlist.id, &name) {
                        Ok(renamed) => {
                            self.rename_playlist = None;
                            self.set_status(
                                false,
                                format!("Renamed playlist to '{}'", renamed.name),
                            );
                            self.refresh();
                        }
                        Err(e) => self.set_status(true, e.to_string()),
                    }
                }
                if ui.button("Cancel").clicked() {
                    self.rename_playlist = None;
                }
            }
            _ => {
                if ui.button("Rename").clicked() {
                    self.rename_playlist = Some((playlist.id, playlist.name.clone()));
                }
                if ui.button("Delete playlist…").clicked() {
                    self.confirm_delete_playlist = Some(playlist.clone());
                }
                let is_active = self.settings.active_playlist_id == Some(playlist.id);
                if is_active {
                    ui.label(RichText::new("Active rotation playlist").color(theme::ACCENT));
                } else if ui.button("Set as active").clicked() {
                    self.settings.active_playlist_id = Some(playlist.id);
                    self.save_settings();
                    self.set_status(
                        false,
                        format!("'{}' is now the active rotation playlist", playlist.name),
                    );
                }
            }
        });
        ui.add_space(12.0);

        // Items with reorder/remove.
        widgets::section_heading(
            ui,
            &format!(
                "{} — {} wallpaper(s)",
                playlist.name,
                self.playlist_items.len()
            ),
        );
        let items = self.playlist_items.clone();
        let mut move_item: Option<(usize, isize)> = None;
        let mut remove_item: Option<Wallpaper> = None;
        let mut select_item: Option<i64> = None;
        ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
            if items.is_empty() {
                ui.label(
                    RichText::new(
                        "This playlist is empty. Add wallpapers below or \
                             from the gallery context menu.",
                    )
                    .color(theme::MUTED),
                );
            }
            for (index, wallpaper) in items.iter().enumerate() {
                self.request_thumbnail(wallpaper);
                Frame::new()
                    .fill(theme::CARD)
                    .stroke(theme::border_stroke())
                    .corner_radius(theme::card_radius())
                    .inner_margin(10)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(format!("{}", index + 1)).color(theme::MUTED));
                            if let Some(crate::app::ThumbState::Ready(texture, _)) =
                                self.thumbs.get(&wallpaper.id)
                            {
                                ui.add(
                                    egui::Image::new((texture.id(), egui::vec2(64.0, 36.0)))
                                        .corner_radius(6),
                                );
                            }
                            let name = ui
                                .selectable_label(
                                    self.selected_id == Some(wallpaper.id),
                                    widgets::truncate(&wallpaper.original_name, 36),
                                )
                                .on_hover_text(&wallpaper.original_name);
                            if name.clicked() {
                                select_item = Some(wallpaper.id);
                            }
                            ui.label(
                                RichText::new(format!(
                                    "{} · {}",
                                    widgets::kind_label(wallpaper.kind),
                                    widgets::human_size(wallpaper.size_bytes)
                                ))
                                .size(12.0)
                                .color(theme::MUTED),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.button("Remove").clicked() {
                                        remove_item = Some(wallpaper.clone());
                                    }
                                    if ui
                                        .add_enabled(
                                            index + 1 < items.len(),
                                            egui::Button::new("Down"),
                                        )
                                        .clicked()
                                    {
                                        move_item = Some((index, 1));
                                    }
                                    if ui.add_enabled(index > 0, egui::Button::new("Up")).clicked()
                                    {
                                        move_item = Some((index, -1));
                                    }
                                },
                            );
                        });
                    });
                ui.add_space(6.0);
            }
        });

        if let Some(id) = select_item {
            self.selected_id = Some(id);
        }
        if let Some((index, delta)) = move_item {
            let mut ids: Vec<i64> = items.iter().map(|w| w.id).collect();
            let target = (index as isize + delta) as usize;
            ids.swap(index, target);
            match self.core.reorder_playlist(playlist.id, &ids) {
                Ok(()) => self.refresh_playlist_items(),
                Err(e) => self.set_status(true, e.to_string()),
            }
        }
        if let Some(wallpaper) = remove_item {
            match self.core.remove_from_playlist(playlist.id, wallpaper.id) {
                Ok(()) => {
                    self.set_status(
                        false,
                        format!(
                            "Removed '{}' from '{}'",
                            wallpaper.original_name, playlist.name
                        ),
                    );
                    self.refresh_playlist_items();
                }
                Err(e) => self.set_status(true, e.to_string()),
            }
        }

        // Add wallpapers to this playlist.
        ui.add_space(10.0);
        widgets::section_heading(ui, "Add to this playlist");
        let in_playlist: std::collections::HashSet<i64> = items.iter().map(|w| w.id).collect();
        let candidates: Vec<Wallpaper> = self
            .wallpapers
            .iter()
            .filter(|w| !in_playlist.contains(&w.id))
            .cloned()
            .collect();
        if candidates.is_empty() {
            ui.label(
                RichText::new(if self.wallpapers.is_empty() {
                    "The vault is empty — add wallpapers in the Gallery first."
                } else {
                    "Every wallpaper is already in this playlist."
                })
                .color(theme::MUTED),
            );
        } else {
            let mut add_id: Option<Wallpaper> = None;
            egui::ComboBox::from_id_salt("hk_playlist_add")
                .selected_text("Choose a wallpaper…")
                .width(320.0)
                .show_ui(ui, |ui| {
                    for wallpaper in &candidates {
                        if ui
                            .selectable_label(false, &wallpaper.original_name)
                            .clicked()
                        {
                            add_id = Some(wallpaper.clone());
                        }
                    }
                });
            if let Some(wallpaper) = add_id {
                match self.core.add_to_playlist(playlist.id, wallpaper.id) {
                    Ok(()) => {
                        self.set_status(
                            false,
                            format!("Added '{}' to '{}'", wallpaper.original_name, playlist.name),
                        );
                        self.refresh_playlist_items();
                    }
                    Err(e) => self.set_status(true, e.to_string()),
                }
            }
        }

        ui.add_space(10.0);
        if ui
            .add_enabled(
                !self.playlist_items.is_empty() && !self.applying,
                egui::Button::new("Apply playlist with rotation"),
            )
            .clicked()
        {
            self.apply_playlist();
        }
        self.rotation_controls(ui);
    }

    fn rotation_controls(&mut self, ui: &mut egui::Ui) {
        ui.add_space(16.0);
        ui.separator();
        ui.add_space(10.0);
        widgets::section_heading(ui, "Rotation");
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.label("Rotate every (seconds, 0 = off)");
            changed |= ui
                .add(
                    egui::DragValue::new(&mut self.settings.rotation_interval_secs)
                        .range(0..=86_400),
                )
                .changed();
        });
        changed |= ui
            .checkbox(
                &mut self.settings.shuffle,
                "Shuffle (no repeats until the playlist is exhausted)",
            )
            .changed();
        ui.label(
            RichText::new(
                "Rotation runs in the renderer supervisor while the \
                 playlist is applied (Linux/GNOME). Shuffle draws every \
                 item once per cycle with no immediate repeats.",
            )
            .size(12.0)
            .color(theme::MUTED),
        );
        if changed {
            self.save_settings();
        }
    }
}
