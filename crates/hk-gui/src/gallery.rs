//! Gallery page: responsive thumbnail grid, search, favorites filter,
//! sorting, Add Photo / Add Video / Add URL, context menus.

use eframe::egui::{self, Color32, Frame, RichText, ScrollArea, Sense, Stroke};
use hk_core::{MediaKind, Playlist, Wallpaper};

use crate::app::{HkApp, ThumbState};
use crate::jobs;
use crate::theme;
use crate::widgets;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SortOrder {
    #[default]
    Newest,
    Oldest,
    NameAsc,
    NameDesc,
    Largest,
    Smallest,
    Kind,
}

impl SortOrder {
    pub(crate) const ALL: [SortOrder; 7] = [
        SortOrder::Newest,
        SortOrder::Oldest,
        SortOrder::NameAsc,
        SortOrder::NameDesc,
        SortOrder::Largest,
        SortOrder::Smallest,
        SortOrder::Kind,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            SortOrder::Newest => "Newest first",
            SortOrder::Oldest => "Oldest first",
            SortOrder::NameAsc => "Name A–Z",
            SortOrder::NameDesc => "Name Z–A",
            SortOrder::Largest => "Largest first",
            SortOrder::Smallest => "Smallest first",
            SortOrder::Kind => "By type",
        }
    }
}

/// Sort a wallpaper list in place. Pure, unit-tested.
pub(crate) fn sort_wallpapers(list: &mut [Wallpaper], order: SortOrder) {
    match order {
        SortOrder::Newest => {
            list.sort_by(|a, b| b.added_at_unix.cmp(&a.added_at_unix).then(b.id.cmp(&a.id)))
        }
        SortOrder::Oldest => {
            list.sort_by(|a, b| a.added_at_unix.cmp(&b.added_at_unix).then(a.id.cmp(&b.id)))
        }
        SortOrder::NameAsc => list.sort_by(|a, b| {
            a.original_name
                .to_lowercase()
                .cmp(&b.original_name.to_lowercase())
        }),
        SortOrder::NameDesc => list.sort_by(|a, b| {
            b.original_name
                .to_lowercase()
                .cmp(&a.original_name.to_lowercase())
        }),
        SortOrder::Largest => list.sort_by_key(|w| std::cmp::Reverse(w.size_bytes)),
        SortOrder::Smallest => list.sort_by_key(|w| w.size_bytes),
        SortOrder::Kind => list.sort_by(|a, b| {
            a.kind.as_str().cmp(b.kind.as_str()).then(
                a.original_name
                    .to_lowercase()
                    .cmp(&b.original_name.to_lowercase()),
            )
        }),
    }
}

enum CardAction {
    Select(i64),
    ToggleFavorite(Wallpaper),
    Apply(i64),
    AddToPlaylist(i64, Wallpaper),
    Remove(Wallpaper),
}

impl HkApp {
    pub(crate) fn gallery(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading(RichText::new("Gallery").color(theme::TEXT));
            ui.add_space(12.0);
            let search = ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .id(egui::Id::unique("hk_search"))
                    .hint_text("Search your wallpapers…")
                    .desired_width(260.0),
            );
            if search.changed() {
                self.refresh();
            }
            let fav_label = "Favorites only";
            if ui
                .selectable_label(self.favorites_only, fav_label)
                .on_hover_text("Show favorites only")
                .clicked()
            {
                self.favorites_only = !self.favorites_only;
            }
            egui::ComboBox::from_id_salt("hk_sort")
                .selected_text(self.sort.label())
                .show_ui(ui, |ui| {
                    for order in SortOrder::ALL {
                        ui.selectable_value(&mut self.sort, order, order.label());
                    }
                });
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let add_photo =
                egui::Button::new(RichText::new("+ Add Photo").color(Color32::WHITE).strong())
                    .fill(theme::ACCENT)
                    .corner_radius(8);
            if ui.add(add_photo).clicked() {
                self.busy = Some("Choose photo(s)…".to_string());
                jobs::spawn_file_picker(self.job_tx.clone(), MediaKind::Image);
            }
            let add_video =
                egui::Button::new(RichText::new("+ Add Video").color(Color32::WHITE).strong())
                    .fill(theme::ACCENT)
                    .corner_radius(8);
            if ui.add(add_video).clicked() {
                self.busy = Some("Choose video(s)…".to_string());
                jobs::spawn_file_picker(self.job_tx.clone(), MediaKind::Video);
            }
            if ui.button("+ Add URL").clicked() {
                self.url_dialog_open = true;
                self.url_dialog_focus_pending = true;
            }
            if self.busy.is_some() {
                ui.spinner();
            }
        });
        ui.add_space(10.0);

        // Filter + sort a view of the library (vault order untouched).
        let mut view: Vec<Wallpaper> = self
            .wallpapers
            .iter()
            .filter(|w| !self.favorites_only || w.favorite)
            .cloned()
            .collect();
        sort_wallpapers(&mut view, self.sort);

        if view.is_empty() {
            self.gallery_empty_state(ui);
            return;
        }

        // Request thumbnails for everything visible; generation is
        // background + cached, so this is cheap after first run.
        for wallpaper in &view {
            self.request_thumbnail(wallpaper);
        }

        let playlists = self.playlists.clone();
        let mut action: Option<CardAction> = None;
        ScrollArea::vertical().show(ui, |ui| {
            // Deterministic rows (not horizontal_wrapped, which can
            // overflow the panel edge): columns from available width,
            // cards sized to fill the row exactly.
            let available = (ui.available_width() - 16.0).max(200.0);
            let cols = (((available + 12.0) / 232.0).floor() as usize).max(1);
            let card_w = (available - 12.0 * (cols as f32 - 1.0)) / cols as f32;
            for row in view.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
                    for wallpaper in row {
                        let thumb = self.thumbs.get(&wallpaper.id);
                        if let Some(card_action) = wallpaper_card(
                            ui,
                            wallpaper,
                            self.selected_id == Some(wallpaper.id),
                            thumb,
                            &playlists,
                            card_w,
                        ) {
                            action = Some(card_action);
                        }
                    }
                });
                ui.add_space(12.0);
            }
        });

        match action {
            Some(CardAction::Select(id)) => self.selected_id = Some(id),
            Some(CardAction::ToggleFavorite(wallpaper)) => self.toggle_favorite(&wallpaper),
            Some(CardAction::Apply(id)) => {
                self.selected_id = Some(id);
                self.apply_selected();
            }
            Some(CardAction::AddToPlaylist(playlist_id, wallpaper)) => {
                match self.core.add_to_playlist(playlist_id, wallpaper.id) {
                    Ok(()) => {
                        let playlist_name = self
                            .playlists
                            .iter()
                            .find(|p| p.id == playlist_id)
                            .map(|p| p.name.clone())
                            .unwrap_or_default();
                        self.set_status(
                            false,
                            format!(
                                "Added '{}' to playlist '{playlist_name}'",
                                wallpaper.original_name
                            ),
                        );
                        self.refresh_playlist_items();
                    }
                    Err(e) => self.set_status(true, e.to_string()),
                }
            }
            Some(CardAction::Remove(wallpaper)) => {
                self.confirm_remove_wallpaper = Some(wallpaper);
            }
            None => {}
        }
    }

    fn gallery_empty_state(&self, ui: &mut egui::Ui) {
        Frame::new()
            .fill(theme::SURFACE)
            .stroke(theme::border_stroke())
            .corner_radius(theme::card_radius())
            .inner_margin(28)
            .show(ui, |ui| {
                ui.set_min_width(420.0);
                if !self.core.is_open() {
                    ui.label(
                        RichText::new("The vault could not be opened.")
                            .size(16.0)
                            .color(theme::WARN),
                    );
                    if let Some(err) = self.core.open_error() {
                        ui.label(RichText::new(err).color(theme::MUTED));
                    }
                } else if !self.search.trim().is_empty() {
                    ui.label(
                        RichText::new("No wallpapers match your search.")
                            .size(16.0)
                            .color(theme::TEXT),
                    );
                    ui.label(
                        RichText::new("Try a different name, or clear the search box.")
                            .color(theme::MUTED),
                    );
                } else if self.favorites_only {
                    ui.label(
                        RichText::new("No favorites yet.")
                            .size(16.0)
                            .color(theme::TEXT),
                    );
                    ui.label(
                        RichText::new("Tap the star on any wallpaper to favorite it.")
                            .color(theme::MUTED),
                    );
                } else {
                    ui.label(
                        RichText::new("Your vault is empty.")
                            .size(16.0)
                            .color(theme::TEXT),
                    );
                    ui.label(
                        RichText::new(
                            "Add a photo, video or URL above and it will appear \
                             here. Nothing is pre-filled or demo content.",
                        )
                        .color(theme::MUTED),
                    );
                }
            });
    }
}

/// One gallery card with thumbnail (or honest placeholder), play badge
/// on animated media, favorite star and context menu.
fn wallpaper_card(
    ui: &mut egui::Ui,
    wallpaper: &Wallpaper,
    selected: bool,
    thumb: Option<&ThumbState>,
    playlists: &[Playlist],
    card_w: f32,
) -> Option<CardAction> {
    let mut action: Option<CardAction> = None;
    let frame = Frame::new()
        .fill(theme::CARD)
        .stroke(if selected {
            Stroke::new(2.0, theme::ACCENT)
        } else {
            theme::border_stroke()
        })
        .corner_radius(theme::card_radius())
        .inner_margin(10);
    let inner = frame.show(ui, |ui| {
        ui.set_width(card_w - 20.0);
        ui.vertical(|ui| {
            // Thumbnail area, fixed 16:9.
            let thumb_w = card_w - 20.0;
            let thumb_h = thumb_w * 9.0 / 16.0;
            let (rect, _) = ui.allocate_exact_size(egui::vec2(thumb_w, thumb_h), Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(rect, 10, theme::SURFACE);
            match thumb {
                Some(ThumbState::Ready(texture, _)) => {
                    // Cover-crop: centre the image, crop overflow via UV.
                    let tex_size = texture.resolution_vec2();
                    let scale = (rect.width() / tex_size.x).max(rect.height() / tex_size.y);
                    let drawn = tex_size * scale;
                    let uv_w = rect.width() / drawn.x;
                    let uv_h = rect.height() / drawn.y;
                    let uv =
                        egui::Rect::from_center_size(egui::pos2(0.5, 0.5), egui::vec2(uv_w, uv_h));
                    painter.image(texture.id(), rect, uv, Color32::WHITE);
                }
                Some(ThumbState::Loading) | None => {
                    painter.text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "…",
                        egui::FontId::proportional(18.0),
                        theme::MUTED,
                    );
                }
                Some(ThumbState::Failed(_)) => {
                    painter.text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        widgets::kind_label(wallpaper.kind),
                        egui::FontId::proportional(14.0),
                        theme::ACCENT,
                    );
                }
            }
            // Play badge on animated media.
            if widgets::is_animated(wallpaper.kind) {
                let badge_center = rect.left_bottom() + egui::vec2(18.0, -18.0);
                painter.circle_filled(badge_center, 12.0, Color32::from_black_alpha(160));
                widgets::draw_play(painter, badge_center, 11.0, Color32::WHITE);
            }
            if wallpaper.favorite {
                widgets::draw_star(
                    painter,
                    rect.right_top() + egui::vec2(-16.0, 16.0),
                    9.0,
                    theme::ACCENT,
                );
            }
            ui.add_space(8.0);
            ui.label(
                RichText::new(widgets::truncate(&wallpaper.original_name, 30))
                    .size(14.0)
                    .color(theme::TEXT),
            )
            .on_hover_text(&wallpaper.original_name);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "{} · {}",
                        widgets::kind_label(wallpaper.kind),
                        widgets::human_size(wallpaper.size_bytes)
                    ))
                    .size(12.0)
                    .color(theme::MUTED),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let star = if wallpaper.favorite { "Faved" } else { "Fav" };
                    let color = if wallpaper.favorite {
                        theme::ACCENT
                    } else {
                        theme::MUTED
                    };
                    if ui
                        .button(RichText::new(star).size(12.0).color(color))
                        .on_hover_text("Toggle favorite")
                        .clicked()
                    {
                        action = Some(CardAction::ToggleFavorite(wallpaper.clone()));
                    }
                });
            });
        });
    });

    let response = inner.response.interact(Sense::click());
    if response.clicked() && action.is_none() {
        action = Some(CardAction::Select(wallpaper.id));
    }
    if response.double_clicked() {
        action = Some(CardAction::Apply(wallpaper.id));
    }
    response.context_menu(|ui| {
        if ui.button("Apply").clicked() {
            action = Some(CardAction::Apply(wallpaper.id));
            ui.close();
        }
        let fav_label = if wallpaper.favorite {
            "Remove from favorites"
        } else {
            "Add to favorites"
        };
        if ui.button(fav_label).clicked() {
            action = Some(CardAction::ToggleFavorite(wallpaper.clone()));
            ui.close();
        }
        ui.menu_button("Add to playlist", |ui| {
            if playlists.is_empty() {
                ui.label(RichText::new("No playlists yet").color(theme::MUTED));
            }
            for playlist in playlists {
                if ui.button(&playlist.name).clicked() {
                    action = Some(CardAction::AddToPlaylist(playlist.id, wallpaper.clone()));
                    ui.close();
                }
            }
        });
        ui.separator();
        if ui.button("Remove from vault…").clicked() {
            action = Some(CardAction::Remove(wallpaper.clone()));
            ui.close();
        }
    });
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wp(id: i64, name: &str, kind: MediaKind, size: u64, added: i64) -> Wallpaper {
        Wallpaper {
            id,
            sha256: format!("{id:064x}"),
            original_name: name.to_string(),
            stored_rel_path: format!("media/00/{id}.png"),
            kind,
            size_bytes: size,
            added_at_unix: added,
            favorite: false,
        }
    }

    fn ids(list: &[Wallpaper]) -> Vec<i64> {
        list.iter().map(|w| w.id).collect()
    }

    #[test]
    fn sorting_orders() {
        let base = vec![
            wp(1, "banana.mp4", MediaKind::Video, 300, 100),
            wp(2, "Apple.png", MediaKind::Image, 100, 300),
            wp(3, "cherry.gif", MediaKind::Gif, 200, 200),
        ];
        let mut list = base.clone();
        sort_wallpapers(&mut list, SortOrder::Newest);
        assert_eq!(ids(&list), vec![2, 3, 1]);
        sort_wallpapers(&mut list, SortOrder::Oldest);
        assert_eq!(ids(&list), vec![1, 3, 2]);
        sort_wallpapers(&mut list, SortOrder::NameAsc);
        assert_eq!(ids(&list), vec![2, 1, 3]);
        sort_wallpapers(&mut list, SortOrder::NameDesc);
        assert_eq!(ids(&list), vec![3, 1, 2]);
        sort_wallpapers(&mut list, SortOrder::Largest);
        assert_eq!(ids(&list), vec![1, 3, 2]);
        sort_wallpapers(&mut list, SortOrder::Smallest);
        assert_eq!(ids(&list), vec![2, 3, 1]);
        sort_wallpapers(&mut list, SortOrder::Kind);
        // gif < image < video alphabetically by kind name.
        assert_eq!(ids(&list), vec![3, 2, 1]);
    }
}
