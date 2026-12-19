//! Matching media bays: each action occupies the same column and row.
use super::{
    app::{Confirmation, StudioApp, file_name},
    branding,
    indicators::{LedState, led},
    library::art,
    theme,
};
use egui::{Align, Layout, RichText, Stroke};
use msx_media_library::MediaKind;
use msx_session::{Command, Snapshot};
use sony_msx::devices::cartridge::MapperKind;

const SELECTOR_WIDTH: f32 = 110.0;
const OPEN_WIDTH: f32 = 84.0;
const EJECT_WIDTH: f32 = 54.0;

fn row(ui: &mut egui::Ui, height: f32, contents: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), height),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.set_min_height(height);
            contents(ui);
        },
    );
}

fn file_label(ui: &mut egui::Ui, filename: String, tooltip: String, occupied: bool) {
    row(ui, 20.0, |ui| {
        let slot =
            egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), 20.))
                .expand2(egui::vec2(4., 1.));
        ui.painter().rect_filled(slot, 3, theme::BG);
        ui.painter().hline(
            slot.x_range().shrink(2.),
            slot.bottom(),
            Stroke::new(1.0_f32, theme::LINE),
        );
        ui.add(
            egui::Label::new(RichText::new(filename).size(13.0).color(if occupied {
                theme::TEXT
            } else {
                theme::MUTED
            }))
            .halign(Align::Min)
            .truncate(),
        )
        .on_hover_text(tooltip);
    });
}

fn heading(ui: &mut egui::Ui, icon: MediaKind, title: &str) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(26., 20.), egui::Sense::hover());
    art::media(ui.painter(), rect.expand2(egui::vec2(0., 3.)), icon);
    ui.label(RichText::new(title).strong().size(15.));
    ui.add_space(4.);
}

impl StudioApp {
    pub(super) fn media_panel(&mut self, ui: &mut egui::Ui, stacked: bool) {
        let snapshot = self.snapshot.clone();
        let tall = stacked && ui.available_height() >= 552.;
        let badge = stacked && ui.available_height() >= 595.;
        let mut bay = |index, ui: &mut egui::Ui| {
            ui.push_id(("media_bay", index), |ui| {
                egui::Frame::new()
                    .fill(if stacked { theme::PANEL } else { theme::CARD })
                    .corner_radius(if stacked { 0 } else { 4 })
                    .inner_margin(if tall {
                        egui::Margin::symmetric(21, 14)
                    } else {
                        egui::Margin::symmetric(12, 8)
                    })
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = if tall { 7.0 } else { 4.0 };
                        if index == 0 {
                            self.floppy_bay(ui, snapshot.as_deref());
                        } else {
                            self.cartridge_bay(ui, snapshot.as_deref(), index - 1);
                        }
                    });
            });
        };
        if stacked {
            egui::Frame::new()
                .fill(theme::PANEL)
                .corner_radius(6)
                .stroke(Stroke::new(1.0_f32, theme::LINE))
                .inner_margin(egui::Margin::symmetric(0, 3))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.;
                    if badge {
                        branding::fascia(ui);
                    }
                    for i in 0..3 {
                        if i > 0 || badge {
                            let (rule, _) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), 2.),
                                egui::Sense::hover(),
                            );
                            ui.painter().hline(
                                rule.x_range(),
                                rule.top(),
                                Stroke::new(1.0_f32, theme::BG),
                            );
                            ui.painter().hline(
                                rule.x_range(),
                                rule.bottom() - 1.,
                                Stroke::new(1.0_f32, theme::LINE),
                            );
                        }
                        bay(i, ui);
                    }
                });
        } else {
            theme::centered(ui, |ui| {
                ui.columns(3, |cols| {
                    for (i, col) in cols.iter_mut().enumerate() {
                        bay(i, col);
                    }
                })
            });
        }
    }

    fn floppy_bay(&mut self, ui: &mut egui::Ui, snapshot: Option<&Snapshot>) {
        let powered = snapshot.is_some_and(|s| s.powered);
        let devices = snapshot.map(|s| s.devices).unwrap_or_default();
        let disk = snapshot.and_then(|s| s.disk.as_ref());
        row(ui, 20.0, |ui| {
            heading(ui, MediaKind::Disk, "Drive A");
            led(
                ui,
                "DISK",
                if powered && devices.disk_busy && snapshot.is_some_and(|s| !s.paused) {
                    LedState::Blink
                } else {
                    (powered && devices.disk_present).into()
                },
                theme::POWER_LAMP,
                "Off: no disk. On: inserted. Blinking: controller command in progress.",
            );
            led(
                ui,
                "MOTOR",
                (powered && devices.disk_motor).into(),
                theme::AMBER,
                "Actual floppy motor line",
            );
        });
        file_label(
            ui,
            super::disk_queue::caption_for(
                snapshot,
                disk.and_then(|d| self.library.downloaded_title(&d.path)),
            ),
            disk.map_or("Open an MSX disk image".into(), |d| {
                format!(
                    "{}\nCtrl+PageDown: next queued disk\nCtrl+PageUp: previous queued disk",
                    d.path.display()
                )
            }),
            disk.is_some(),
        );
        row(ui, theme::BUTTON_HEIGHT, |ui| {
            let menu = theme::button(ui, "Disk options", SELECTOR_WIDTH, true, false);
            egui::Popup::menu(&menu).show(|ui| {
                if ui.button("Queue disks…").clicked() {
                    ui.close();
                    self.pick("disk-queue");
                }
                if ui.button("Manage disk queue…").clicked() {
                    ui.close();
                    self.open_disk_queue_editor();
                }
                ui.separator();
                if ui.button("New blank 720K").clicked() {
                    self.send(Command::NewDisk720K { path: None });
                    ui.close();
                }
                if let Some(disk) = disk {
                    if ui.button("Create writable copy").clicked() {
                        self.send(Command::ImportDisk {
                            source: disk.path.clone(),
                            writable: true,
                        });
                        ui.close();
                    }
                    let mut protected = disk.write_protected;
                    if ui.checkbox(&mut protected, "Write protection").changed() {
                        self.send(Command::SetDiskWriteProtected(protected));
                    }
                }
                if ui.button("Save disk and battery data").clicked() {
                    self.send(Command::Save);
                    ui.close();
                }
            });
            if theme::button(ui, "Open disk", OPEN_WIDTH, true, false).clicked() {
                self.pick("disk");
            }
            if theme::button(ui, "Eject", EJECT_WIDTH, disk.is_some(), false).clicked() {
                self.release_input();
                if disk.is_some_and(|d| d.dirty) {
                    self.confirmation = Some(Confirmation::EjectDisk);
                } else {
                    self.send(Command::EjectDisk { discard: false });
                }
            }
        });
        row(ui, 20.0, |ui| {
            let now = self.started.elapsed().as_secs_f64();
            led(
                ui,
                "READ",
                (powered && self.read_pulse.active(now)).into(),
                theme::AMBER,
                "Recently transferred disk bytes to the guest CPU",
            );
            led(
                ui,
                "WRITE",
                (powered && self.write_pulse.active(now)).into(),
                theme::RED,
                "Recently wrote actual bytes to the disk image",
            );
            led(
                ui,
                "LOCK",
                (powered && disk.is_some_and(|d| d.write_protected)).into(),
                theme::AMBER,
                "Disk write protection",
            );
            led(
                ui,
                "DIRTY",
                (powered && disk.is_some_and(|d| d.dirty)).into(),
                theme::AMBER,
                "Unsaved disk changes",
            );
        });
        row(ui, theme::BUTTON_HEIGHT, |ui| {
            ui.label(RichText::new("Drive speed").size(12.0).color(theme::MUTED));
            let turbo = self.floppy_turbo();
            for (label, enabled) in [("Native", false), ("Turbo", true)] {
                if theme::switch(ui,label,61.,turbo==enabled)
                    .on_hover_text(if enabled {
                    "Faster floppy transfers; emulated CPU speed is unchanged. Change while the controller is idle."
                    } else {
                    "Original floppy rotation and transfer timing. Change while the controller is idle."
                    })
                    .clicked()
                {
                    self.set_floppy_turbo(enabled);
                }
            }
        });
    }

    fn cartridge_bay(&mut self, ui: &mut egui::Ui, snapshot: Option<&Snapshot>, index: usize) {
        let powered = snapshot.is_some_and(|s| s.powered);
        let cart = snapshot.and_then(|s| s.cartridges[index].as_ref());
        row(ui, 20.0, |ui| {
            heading(ui, MediaKind::Rom, &format!("Cartridge {}", index + 1));
            led(
                ui,
                "ROM",
                (powered && cart.is_some()).into(),
                theme::AMBER,
                "Cartridge inserted",
            );
        });
        file_label(
            ui,
            cart.map_or("No cartridge inserted".into(), |c| {
                self.library
                    .downloaded_title(&c.path)
                    .map_or_else(|| file_name(&c.path), str::to_owned)
            }),
            cart.map_or("Open a ROM to boot it automatically".into(), |c| {
                format!(
                    "{}\nLoading another ROM saves media and reboots automatically",
                    c.path.display()
                )
            }),
            cart.is_some(),
        );
        row(ui, theme::BUTTON_HEIGHT, |ui| {
            let selected = self.mapper[index].map_or("Auto-detect", MapperKind::name);
            // ComboBox::width is a minimum. Give truncation a real, bounded
            // parent width so long manual profiles cannot shift other actions.
            ui.allocate_ui_with_layout(
                egui::vec2(SELECTOR_WIDTH, theme::BUTTON_HEIGHT),
                Layout::left_to_right(Align::Center),
                |ui| {
                    egui::ComboBox::from_id_salt("mapper")
                        .width(SELECTOR_WIDTH)
                        .height(300.0)
                        .truncate()
                        .selected_text(selected)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.mapper[index], None, "Auto-detect");
                            for kind in MapperKind::ALL {
                                ui.selectable_value(
                                    &mut self.mapper[index],
                                    Some(kind),
                                    kind.name(),
                                );
                            }
                        })
                        .response
                        .on_hover_text(selected);
                },
            );
            if theme::button(ui, "Open ROM", OPEN_WIDTH, true, false).clicked() {
                self.pick(if index == 0 { "cart1" } else { "cart2" });
            }
            if theme::button(ui, "Eject", EJECT_WIDTH, cart.is_some(), false).clicked() {
                self.release_input();
                if cart.is_some_and(|c| c.dirty) {
                    self.confirmation = Some(Confirmation::EjectCartridge(index as u8 + 1));
                } else {
                    self.send(Command::EjectCartridge {
                        slot: index as u8 + 1,
                        discard: false,
                    });
                }
            }
        });
        row(ui, 20.0, |ui| {
            led(
                ui,
                "SRAM",
                (powered && cart.is_some_and(|c| c.kind.sram_size().is_some())).into(),
                theme::AMBER,
                "Cartridge has battery-backed SRAM",
            );
            led(
                ui,
                "DIRTY",
                (powered && cart.is_some_and(|c| c.dirty)).into(),
                theme::AMBER,
                "Unsaved cartridge battery data",
            );
            let report = cart.and_then(|c| c.detection.as_ref());
            led(
                ui,
                "AUTO",
                (powered && report.is_some()).into(),
                theme::AMBER,
                &report.map_or("Mapper selected manually".into(), |r| {
                    format!("{:?} confidence\n{}", r.confidence, r.evidence.join("\n"))
                }),
            );
        });
        row(ui, theme::BUTTON_HEIGHT, |ui| {
            let profile = cart.map_or("Automatic mapper selection", |c| c.kind.name());
            ui.add(
                egui::Label::new(
                    RichText::new(profile)
                        .monospace()
                        .size(11.0)
                        .color(theme::MUTED),
                )
                .halign(Align::Min)
                .truncate(),
            )
            .on_hover_text(profile);
        });
    }
}
