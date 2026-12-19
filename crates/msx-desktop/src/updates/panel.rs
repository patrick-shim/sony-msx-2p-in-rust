use super::{Install, UpdateCenter, release::CURRENT};
use crate::ui::action;
use std::sync::atomic::Ordering;

impl UpdateCenter {
    pub fn panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.strong("Software updates");
            ui.weak(format!("v{CURRENT}"));
        });
        if self.platform.is_none() {
            ui.weak(self.status);
            return;
        }
        if let Some(store) = &mut self.store {
            let mut settings = store.settings;
            let check_changed = ui
                .checkbox(
                    &mut settings.automatic,
                    "Check at launch and every 24 hours",
                )
                .changed();
            let download_changed = ui
                .add_enabled(
                    settings.automatic,
                    egui::Checkbox::new(
                        &mut settings.download,
                        "Download new installers automatically",
                    ),
                )
                .on_hover_text(
                    "Downloads run in the background and are verified before installation.",
                )
                .changed();
            let install_changed = ui
                .add_enabled(
                    self.managed && settings.background_download(),
                    egui::Checkbox::new(
                        &mut settings.install_on_exit,
                        "Install after saving on quit",
                    ),
                )
                .changed();
            if !self.managed {
                ui.small("Portable builds require manual installation.");
            } else if cfg!(target_os = "macos") {
                ui.small("macOS opens Installer on quit and may require your approval.");
            }
            if check_changed || download_changed || install_changed {
                if store.save(settings).is_err() {
                    self.store = None;
                } else if !settings.background_download() {
                    self.transfer.cancelled.store(true, Ordering::Relaxed);
                } else if download_changed
                    && self.available()
                    && self.worker.is_none()
                    && self.installer.is_none()
                {
                    self.download();
                }
            }
        }
        if self.store.is_none() {
            ui.label("Automatic checks unavailable. Check local/settings/updates.json.");
        }
        if let Some(release) = &self.release {
            ui.strong(format!(
                "MSX Studio {}   ·   {:.1} MB",
                release.version,
                release.size as f64 / 1e6
            ));
            if self.worker.is_some() {
                let value = self.transfer.received.load(Ordering::Relaxed);
                ui.add(
                    egui::ProgressBar::new(value as f32 / release.size as f32).show_percentage(),
                );
            }
        }
        ui.label(self.status);
        if self.installer.is_some() && self.auto_install() {
            ui.small("Setup will start when you quit after a successful save.");
        }
        ui.horizontal_wrapped(|ui| {
            if self.worker.is_some() {
                ui.spinner();
                if self.available() && action(ui, "Cancel", false).clicked() {
                    self.transfer.cancelled.store(true, Ordering::Relaxed);
                }
            } else if self.installer.is_some() {
                if action(ui, "Save, quit & install", true).clicked() {
                    self.install = Install::Requested;
                }
                if action(ui, "Discard download", false).clicked() {
                    self.installer = None;
                    self.status = "Update available";
                }
            } else if self.available() {
                if action(ui, "Download installer", true).clicked() {
                    self.download();
                }
                if action(ui, "Later", false).clicked() {
                    self.release = None;
                    self.status = "Update postponed.";
                }
            } else if action(ui, "Check now", false).clicked() {
                self.check(false);
            }
        });
    }
}
