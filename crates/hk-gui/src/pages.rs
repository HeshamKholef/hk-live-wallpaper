//! Displays, Performance and Settings pages.

use eframe::egui::{self, Frame, RichText, ScrollArea};
use hk_core::LibraryIssue;

use crate::app::HkApp;
use crate::jobs;
use crate::theme;
use crate::widgets;

impl HkApp {
    pub(crate) fn displays_page(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading(RichText::new("Displays").color(theme::TEXT));
            if ui.button("Refresh").clicked() {
                self.refresh_displays();
            }
        });
        ui.add_space(8.0);
        let capabilities = self.core.host_capabilities();
        ui.label(
            RichText::new(format!(
                "Host: {} · behind desktop icons: {} · multi-monitor attach: {} · \
                 hardware decode: {}",
                capabilities.platform,
                if capabilities.behind_icons {
                    "yes (verified)"
                } else {
                    "implemented, not yet visually verified (M4 GNOME)"
                },
                if capabilities.multi_monitor {
                    "yes"
                } else {
                    "not yet"
                },
                capabilities
                    .hardware_decode
                    .as_deref()
                    .unwrap_or("not verified — not claimed"),
            ))
            .size(12.0)
            .color(theme::MUTED),
        );
        ui.add_space(10.0);

        if self.displays.is_none() {
            self.refresh_displays();
        }
        match self.displays.clone() {
            Some(Ok(displays)) if !displays.is_empty() => {
                let wallpapers = self.wallpapers.clone();
                let mut assignment_change: Option<(String, Option<i64>)> = None;
                ScrollArea::vertical().show(ui, |ui| {
                    for display in &displays {
                        Frame::new()
                            .fill(theme::CARD)
                            .stroke(theme::border_stroke())
                            .corner_radius(theme::card_radius())
                            .inner_margin(16)
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(&display.name)
                                            .size(16.0)
                                            .strong()
                                            .color(theme::TEXT),
                                    );
                                    if display.primary {
                                        ui.label(RichText::new("primary").color(theme::ACCENT));
                                    }
                                });
                                ui.add_space(4.0);
                                widgets::info_row(
                                    ui,
                                    "Resolution",
                                    &format!("{} × {}", display.width, display.height),
                                );
                                widgets::info_row(ui, "Scale", &format!("{:.2}×", display.scale));
                                widgets::info_row(
                                    ui,
                                    "Position",
                                    &format!("{}, {}", display.x, display.y),
                                );
                                widgets::info_row(ui, "Display id", &display.id);
                                ui.add_space(8.0);
                                let assigned_id =
                                    self.settings.display_assignments.get(&display.id).copied();
                                let assigned_label = assigned_id
                                    .and_then(|id| {
                                        wallpapers
                                            .iter()
                                            .find(|w| w.id == id)
                                            .map(|w| w.original_name.clone())
                                    })
                                    .unwrap_or_else(|| "No wallpaper assigned".to_string());
                                ui.horizontal(|ui| {
                                    ui.label("Wallpaper:");
                                    egui::ComboBox::from_id_salt(format!(
                                        "hk_display_assign_{}",
                                        display.id
                                    ))
                                    .selected_text(widgets::truncate(&assigned_label, 36))
                                    .width(300.0)
                                    .show_ui(ui, |ui| {
                                        if ui
                                            .selectable_label(
                                                assigned_id.is_none(),
                                                "No wallpaper assigned",
                                            )
                                            .clicked()
                                        {
                                            assignment_change = Some((display.id.clone(), None));
                                        }
                                        for wallpaper in &wallpapers {
                                            if ui
                                                .selectable_label(
                                                    assigned_id == Some(wallpaper.id),
                                                    &wallpaper.original_name,
                                                )
                                                .clicked()
                                            {
                                                assignment_change =
                                                    Some((display.id.clone(), Some(wallpaper.id)));
                                            }
                                        }
                                    });
                                });
                            });
                        ui.add_space(10.0);
                    }
                });
                if let Some((display_id, wallpaper_id)) = assignment_change {
                    match wallpaper_id {
                        Some(id) => {
                            self.settings.display_assignments.insert(display_id, id);
                        }
                        None => {
                            self.settings.display_assignments.remove(&display_id);
                        }
                    }
                    self.save_settings();
                    self.set_status(
                        false,
                        "Display assignment saved (Apply attaches it to that display)".to_string(),
                    );
                }
                ui.label(
                    RichText::new(
                        "Assignments are saved per display. On Linux, Apply \
                         places the wallpaper via the GNOME extension \
                         (behind icons, below panels); Windows WorkerW is \
                         M5. No floating-window fallback is offered.",
                    )
                    .size(12.0)
                    .color(theme::MUTED),
                );
            }
            Some(Ok(_)) => {
                ui.label(
                    RichText::new("No connected displays were reported by the host.")
                        .color(theme::MUTED),
                );
            }
            Some(Err(error)) => {
                Frame::new()
                    .fill(theme::SURFACE)
                    .stroke(theme::border_stroke())
                    .corner_radius(theme::card_radius())
                    .inner_margin(20)
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("Displays could not be enumerated.")
                                .size(15.0)
                                .color(theme::WARN),
                        );
                        ui.label(RichText::new(error).color(theme::MUTED));
                        ui.label(
                            RichText::new(
                                "No displays are invented here; on a real desktop \
                                 session the host reads them from the system.",
                            )
                            .size(12.0)
                            .color(theme::MUTED),
                        );
                    });
            }
            None => {}
        }
    }

    pub(crate) fn performance_page(&mut self, ui: &mut egui::Ui) {
        ui.heading(RichText::new("Performance").color(theme::TEXT));
        ui.add_space(10.0);
        let mut changed = false;

        widgets::section_heading(ui, "Renderer frame-rate cap");
        ui.horizontal(|ui| {
            for fps in [24u32, 30, 60] {
                if ui
                    .selectable_label(self.settings.fps_cap == fps, format!("{fps} FPS"))
                    .clicked()
                {
                    self.settings.fps_cap = fps;
                    changed = true;
                }
            }
            ui.label(
                RichText::new("(30 is the product default)")
                    .size(12.0)
                    .color(theme::MUTED),
            );
        });
        ui.add_space(12.0);

        widgets::section_heading(ui, "Smart pause");
        changed |= ui
            .checkbox(
                &mut self.settings.pause_on_fullscreen,
                "Pause when a fullscreen app is in front",
            )
            .changed();
        changed |= ui
            .checkbox(
                &mut self.settings.pause_on_battery,
                "Pause while on battery power",
            )
            .changed();
        ui.label(
            RichText::new(
                "Enforced by the renderer supervisor while a wallpaper \
                 is applied: fullscreen comes from the GNOME extension, \
                 battery from sysfs. Pausing freezes the last frame; \
                 it never respawns the renderer.",
            )
            .size(12.0)
            .color(theme::MUTED),
        );
        if changed {
            self.save_settings();
        }
        ui.add_space(16.0);
        ui.separator();
        ui.add_space(10.0);

        widgets::section_heading(ui, "Renderer health");
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    !self.renderer_check_running,
                    egui::Button::new("Run renderer check"),
                )
                .clicked()
            {
                self.renderer_check_running = true;
                self.renderer_check = None;
                jobs::spawn_renderer_check(self.job_tx.clone());
            }
            if self.renderer_check_running {
                ui.spinner();
            }
        });
        match &self.renderer_check {
            Some(message) => {
                ui.add_space(6.0);
                Frame::new()
                    .fill(theme::SURFACE)
                    .stroke(theme::border_stroke())
                    .corner_radius(theme::card_radius())
                    .inner_margin(12)
                    .show(ui, |ui| {
                        ui.label(RichText::new(message).size(12.0).color(theme::TEXT));
                    });
            }
            None => {
                ui.label(
                    RichText::new(
                        "Runs `hk-renderer --check` (separate process) and \
                         shows its real output, including which hardware \
                         decoders it actually found — never assumed.",
                    )
                    .size(12.0)
                    .color(theme::MUTED),
                );
            }
        }
        ui.add_space(12.0);
        let total_bytes: u64 = self.wallpapers.iter().map(|w| w.size_bytes).sum();
        widgets::info_row(
            ui,
            "Library",
            &format!(
                "{} wallpaper(s), {} in the vault",
                self.wallpapers.len(),
                widgets::human_size(total_bytes)
            ),
        );
        ui.label(
            RichText::new(
                "No live CPU/GPU numbers are shown: no renderer is running \
                 against the desktop yet, and estimated numbers would be fake.",
            )
            .size(12.0)
            .color(theme::MUTED),
        );
    }

    pub(crate) fn settings_page(&mut self, ui: &mut egui::Ui) {
        ui.heading(RichText::new("Settings").color(theme::TEXT));
        ui.add_space(10.0);
        if !self.core.is_open() {
            ui.label(
                RichText::new("The vault is not open, so settings cannot be loaded or saved.")
                    .color(theme::WARN),
            );
            if let Some(err) = self.core.open_error() {
                ui.label(RichText::new(err).color(theme::MUTED));
            }
            return;
        }
        ScrollArea::vertical().show(ui, |ui| {
            widgets::section_heading(ui, "Vault");
            widgets::info_row(
                ui,
                "Location",
                &self.core.vault_dir().display().to_string(),
            );
            let total_bytes: u64 = self.wallpapers.iter().map(|w| w.size_bytes).sum();
            widgets::info_row(
                ui,
                "Library",
                &format!(
                    "{} wallpaper(s) · {} playlist(s) · {}",
                    self.wallpapers.len(),
                    self.playlists.len(),
                    widgets::human_size(total_bytes)
                ),
            );
            ui.add_space(14.0);

            #[cfg(target_os = "linux")]
            self.linux_parity_section(ui);

            widgets::section_heading(ui, "Backup & restore");
            ui.label(
                RichText::new(
                    "One portable .hkvault file with media, playlists and \
                     settings — hash-verified on restore, works across \
                     Windows and Linux.",
                )
                .size(12.0)
                .color(theme::MUTED),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button("Export backup…").clicked() {
                    self.busy = Some("Choose backup destination…".to_string());
                    jobs::spawn_backup_picker(self.job_tx.clone());
                }
                if ui.button("Restore backup…").clicked() {
                    self.busy = Some("Choose backup file…".to_string());
                    jobs::spawn_restore_picker(self.job_tx.clone());
                }
            });
            ui.add_space(14.0);

            widgets::section_heading(ui, "Library integrity");
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(!self.verify_running, egui::Button::new("Verify library"))
                    .clicked()
                {
                    self.verify_running = true;
                    self.verify_report = None;
                    jobs::spawn_verify(self.job_tx.clone(), self.core.vault_dir().clone());
                }
                if self.verify_running {
                    ui.spinner();
                    ui.label("Re-hashing every stored file…");
                }
            });
            if let Some(report) = &self.verify_report {
                ui.add_space(6.0);
                match report {
                    Ok(issues) if issues.is_empty() => {
                        ui.label(
                            RichText::new("Library is healthy — every stored file matches its hash.")
                                .color(theme::ACCENT),
                        );
                    }
                    Ok(issues) => {
                        ui.label(
                            RichText::new(format!(
                                "{} problem(s) found:",
                                issues.len()
                            ))
                            .color(theme::WARN),
                        );
                        for issue in issues {
                            let text = match issue {
                                LibraryIssue::Missing { wallpaper_id, path } => {
                                    format!("• wallpaper {wallpaper_id}: stored file missing ({path})")
                                }
                                LibraryIssue::Corrupt { wallpaper_id, .. } => {
                                    format!(
                                        "• wallpaper {wallpaper_id}: stored file is corrupted (hash mismatch)"
                                    )
                                }
                            };
                            ui.label(RichText::new(text).size(12.0).color(theme::TEXT));
                        }
                    }
                    Err(error) => {
                        ui.label(
                            RichText::new(format!("Verification failed: {error}"))
                                .color(theme::WARN),
                        );
                    }
                }
            }
            ui.add_space(16.0);
            ui.separator();
            ui.add_space(10.0);

            widgets::section_heading(ui, "About");
            ui.label(
                RichText::new(format!("{} {}", hk_core::APP_NAME, env!("CARGO_PKG_VERSION")))
                    .color(theme::TEXT),
            );
            ui.label(RichText::new("Made with love by HotShells WSP").color(theme::MUTED));
            ui.hyperlink_to("www.hotshells.net", hk_core::HOMEPAGE);
            ui.add_space(6.0);
            ui.label(
                RichText::new(
                    "Native Rust (egui + GStreamer). No Electron, no web \
                     frontend. Desktop attach: GNOME extension on Linux \
                     (M4, visually unverified until on-device test); \
                     Windows WorkerW is M5.",
                )
                .size(12.0)
                .color(theme::MUTED),
            );
        });
    }
}

#[cfg(target_os = "linux")]
impl HkApp {
    /// Shared library folder + autostart (Linux parity with the
    /// Windows E:\HKMedia\LiveWallpaper folder; docs/LINUX-PARITY.md).
    pub(crate) fn linux_parity_section(&mut self, ui: &mut egui::Ui) {
        widgets::section_heading(ui, "Shared library folder");
        ui.label(
            RichText::new(
                "Linux equivalent of E:\\HKMedia\\LiveWallpaper. Default \
                 ~/HKMedia/LiveWallpaper; point it at a mounted shared \
                 drive to use the same folder as Windows. Scan is \
                 read-only; import copies into the vault (deduped), \
                 Play runs the folder in place as a playlist.",
            )
            .size(12.0)
            .color(theme::MUTED),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.library_dir_text)
                    .id(egui::Id::unique("hk_library_dir"))
                    .hint_text("~/HKMedia/LiveWallpaper")
                    .desired_width(420.0),
            );
            if ui.button("Browse…").clicked() {
                self.busy = Some("Choose shared library folder…".to_string());
                jobs::spawn_library_folder_picker(self.job_tx.clone());
            }
            if ui.button("Save folder").clicked() {
                self.save_library_dir();
            }
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button("Scan & import into vault").clicked() {
                let root = std::path::PathBuf::from(self.library_dir_text.trim());
                self.busy = Some("Scanning shared library folder…".to_string());
                jobs::spawn_library_import(
                    self.job_tx.clone(),
                    self.core.vault_dir().clone(),
                    root,
                );
            }
            if ui.button("Play folder").clicked() {
                self.apply_library_folder();
            }
            if ui.button("Next").clicked() {
                self.next_wallpaper();
            }
        });
        ui.add_space(14.0);

        widgets::section_heading(ui, "Login autostart");
        let mut autostart_on = hk_host_linux::autostart::is_enabled();
        if ui
            .checkbox(&mut autostart_on, "Restore the applied wallpaper on login")
            .changed()
        {
            self.set_autostart(autostart_on);
        }
        ui.label(
            RichText::new(
                "Per-user XDG autostart entry (hk-gui --daemon --restore). \
                 Apply writes it, Stop removes it with the saved \
                 assignment. Turning it off here also stops Apply from \
                 recreating it.",
            )
            .size(12.0)
            .color(theme::MUTED),
        );
        ui.add_space(14.0);
    }

    fn set_autostart(&mut self, enabled: bool) {
        let result = hk_host_linux::library::load_config().and_then(|mut config| {
            config.autostart = Some(enabled);
            hk_host_linux::library::save_config(&config)
        });
        if let Err(e) = result {
            self.set_status(true, format!("Could not save autostart preference: {e}"));
            return;
        }
        let result = if enabled {
            std::env::current_exe()
                .map_err(|e| hk_core::Error::Unsupported(e.to_string()))
                .and_then(|exe| hk_host_linux::autostart::enable(&exe).map(|_| ()))
        } else {
            hk_host_linux::autostart::disable()
        };
        match result {
            Ok(()) => self.set_status(
                false,
                if enabled {
                    "Login autostart on — the applied wallpaper will restore on login".to_string()
                } else {
                    "Login autostart off".to_string()
                },
            ),
            Err(e) => self.set_status(true, format!("Autostart change failed: {e}")),
        }
    }
}
