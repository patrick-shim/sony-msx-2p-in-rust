use super::{StudioApp, theme};
use msx_session::Command;

impl StudioApp {
    pub(super) fn diagnostics_panel(&mut self, ui: &mut egui::Ui) {
        theme::full_card(ui, |ui| {
            theme::section_title(ui, "Disk startup");
            if theme::action(ui, "Restart with CTRL held", false).on_hover_text("For games that explicitly request CTRL during reset, including the Sangokushi II disk set").clicked() {
                    self.release_input(); self.confirmation = Some(crate::ui::app::Confirmation::ResetWithControl);
                }
            ui.small("The boot modifier is released automatically. F12 cancels it early.");
            ui.separator();
            if theme::action(ui, "Choose BIOS folder…", false).clicked() {
                self.pick("bios");
            }
            if let Some(snapshot) = self.snapshot.clone() {
                if snapshot.boot_control && theme::action(ui, "Cancel boot CTRL", false).clicked() {
                    self.send(Command::CancelBootControl);
                }
                theme::section_title(ui, "Memory expansion");
                ui.small(format!(
                    "Current mapper RAM: {} KiB",
                    snapshot.ram_bytes / 1024
                ));
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt("mapper_ram")
                        .selected_text(format!("{} KiB", self.ram_selection / 1024))
                        .show_ui(ui, |ui| {
                            for bytes in [65536, 131072, 262144, 524288] {
                                ui.selectable_value(
                                    &mut self.ram_selection,
                                    bytes,
                                    format!(
                                        "{} KiB{}",
                                        bytes / 1024,
                                        if bytes == 65536 { " (stock)" } else { "" }
                                    ),
                                );
                            }
                        });
                    if theme::button(
                        ui,
                        "Apply & restart",
                        116.,
                        self.ram_selection != snapshot.ram_bytes,
                        false,
                    )
                    .clicked()
                    {
                        self.release_input();
                        self.send(Command::SetRamBytes(self.ram_selection));
                    }
                });
                ui.small("Applying memory expansion saves media and restarts the MSX. Some disk games require 512 KiB.");
                ui.separator();
                if let Some(error) = &snapshot.bios_error {
                    ui.colored_label(theme::AMBER, error);
                }
                ui.small(snapshot.bios_directory.display().to_string());
                let mut trace = snapshot.trace_enabled;
                if ui
                    .checkbox(&mut trace, "Record bounded debug traces")
                    .changed()
                {
                    self.send(Command::SetTrace(trace));
                }
                ui.small("Capture exports enabled traces and recent PCM to artifacts/desktop.");
                ui.monospace(format!(
                    "PC {:04X}   cycles {}\nframes {}   CPU {:.2} MHz",
                    snapshot.pc,
                    snapshot.cycles,
                    snapshot.frames,
                    snapshot.metrics.emulated_hz / 1_000_000.0,
                ));
                if let Some(audio) = &self.audio {
                    let metrics = audio.metrics();
                    ui.monospace(format!(
                            "PCM {} / {} queued\nunderruns {}  dropped {}\ncallbacks {}  nonzero frames {}",
                            metrics.queue.queued,
                            metrics.queue.capacity,
                            metrics.queue.underrun,
                            metrics.queue.dropped,
                            metrics.callbacks,
                            metrics.nonzero_frames,
                        ));
                }
                ui.small(self.gamepads.status());
                egui::ComboBox::from_id_salt("speed")
                    .selected_text(format!("Speed {}%", self.speed))
                    .show_ui(ui, |ui| {
                        for speed in [50, 100, 200, 400] {
                            if ui
                                .selectable_value(&mut self.speed, speed, format!("{speed}%"))
                                .changed()
                            {
                                self.send(Command::SetSpeed(speed));
                            }
                        }
                    });
            }
        });
    }
}
