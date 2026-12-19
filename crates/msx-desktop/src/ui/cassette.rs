use super::{app::StudioApp, indicators::led, session_controls::SessionPicker, theme};
use msx_session::Command;

impl StudioApp {
    pub(super) fn cassette_panel(&mut self, ui: &mut egui::Ui) {
        let powered = self
            .snapshot
            .as_ref()
            .is_some_and(|state| state.powered && state.running);
        let tape = self
            .snapshot
            .as_ref()
            .and_then(|state| state.cassette.clone());
        let available = powered && self.session_tools_available();
        let recording = tape.as_ref().is_some_and(|tape| tape.recording);
        let mounted = tape.as_ref().is_some_and(|tape| tape.path.is_some());
        theme::full_card(ui, |ui| {
            ui.horizontal(|ui| {
                theme::section_title(ui, "Data recorder");
                led(
                    ui,
                    "MOTOR",
                    (powered && tape.as_ref().is_some_and(|tape| tape.motor_on)).into(),
                    theme::ACCENT,
                    "Actual cassette motor output from the MSX",
                );
                led(
                    ui,
                    "REC",
                    (powered && recording).into(),
                    theme::RED,
                    "Digital cassette output capture is armed",
                );
            });
            let path = tape.as_ref().and_then(|tape| tape.path.as_ref());
            let caption = path.map_or_else(
                || "No cassette mounted".into(),
                |path| super::app::file_name(path),
            );
            ui.add(egui::Label::new(caption).truncate())
                .on_hover_text(path.map_or_else(
                    || "Open a local CAS or PCM WAV image".into(),
                    |path| path.display().to_string(),
                ));
            let progress = tape.as_ref().map_or(0.0, |tape| {
                if tape.duration_cycles == 0 {
                    0.0
                } else {
                    (tape.position_cycles as f64 / tape.duration_cycles as f64).clamp(0.0, 1.0)
                        as f32
                }
            });
            ui.add(
                egui::ProgressBar::new(progress)
                    .text(format!("Tape position {:.0}%", progress * 100.0)),
            );
            ui.horizontal_wrapped(|ui| {
                if theme::button(ui, "Open CAS/WAV…", 132.0, available && !recording, false)
                    .clicked()
                    && let Some(path) = self.choose_session_path(SessionPicker::OpenTape)
                {
                    self.submit_session_operation(
                        Command::MountCassette {
                            path,
                            baud: self.session_tools.cassette_baud,
                        },
                        "Cassette mount",
                    );
                }
                if theme::button(
                    ui,
                    "Rewind",
                    88.0,
                    available && mounted && !recording,
                    false,
                )
                .clicked()
                {
                    self.submit_session_operation(Command::RewindCassette, "Cassette rewind");
                }
                if theme::button(ui, "Eject", 72.0, available && mounted && !recording, false)
                    .clicked()
                {
                    self.submit_session_operation(Command::EjectCassette, "Cassette eject");
                }
            });
            ui.horizontal(|ui| {
                ui.label("CAS speed");
                egui::ComboBox::from_id_salt("cassette_baud")
                    .width(100.0).selected_text(format!("{} baud", self.session_tools.cassette_baud))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.session_tools.cassette_baud, 1200, "1200 baud");
                        ui.selectable_value(&mut self.session_tools.cassette_baud, 2400, "2400 baud");
                    }).response.on_hover_text("CAS files contain bytes; this chooses their generated tape signal speed. WAV uses its recorded signal.");
            });
            ui.small("Use the MSX cassette commands to load or save. The guest controls the motor; mounting does not run a BASIC command.");
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                if theme::button(ui, "Record output", 124.0, available && !recording, false)
                    .on_hover_text("Starts a new bounded capture of the MSX cassette output, replacing the previous in-memory capture.").clicked() {
                    self.submit_session_operation(Command::StartCassetteRecording, "Cassette recording start");
                }
                if theme::button(ui, "Stop", 72.0, available && recording, false).clicked() {
                    self.submit_session_operation(Command::StopCassetteRecording, "Cassette recording stop");
                }
                if theme::button(ui, "Export new WAV…", 144.0,
                    available && !recording && tape.as_ref().is_some_and(|tape| tape.recorded_edges > 0), false)
                    .on_hover_text("Save inside local/saves or artifacts. Existing files are never overwritten.").clicked()
                    && let Some(path) = self.choose_session_path(SessionPicker::ExportTape) {
                    self.submit_session_operation(Command::SaveCassetteRecording { path }, "Cassette WAV export");
                }
            });
            if let Some(tape) = &tape {
                theme::muted(ui, format!("{} recorded transitions", tape.recorded_edges));
                if tape.dropped > 0 {
                    ui.label(egui::RichText::new(format!("Capture full: {} transitions were dropped. Export or start a new recording.", tape.dropped)).color(theme::AMBER));
                }
            }
            if !powered {
                theme::muted(ui, "Power on the MSX to use the data recorder.");
            }
        });
    }
}
