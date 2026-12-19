use super::{StudioApp, theme};
use crate::backend::VirtualKey;
use crate::ui::indicators::led;

impl StudioApp {
    pub(super) fn input_panel(&mut self, ui: &mut egui::Ui) {
        let snapshot = self.snapshot.as_deref();
        let ready = snapshot
            .is_some_and(|state| state.running && !state.paused && !state.busy && !state.typing)
            && !self.typing_requested;
        let hint = if snapshot.is_none_or(|state| !state.running) {
            "Power on the MSX to send key presses or typed text."
        } else if snapshot.is_some_and(|state| state.paused) {
            "Resume the MSX before sending key presses or typed text."
        } else if !ready {
            "Wait for the current operation or typing to finish."
        } else {
            "Key presses and text use the real MSX keyboard switches."
        };
        theme::full_card(ui, |ui| {
            theme::section_title(ui, "MSX keyboard");
            theme::muted(ui, hint);
            theme::muted(
                ui,
                "F1–F5 → MSX function keys\nF6 CAPS · F7 GRAPH · F8 KANA",
            );
            ui.horizontal(|ui| {
                for (label, key) in [
                    ("CAPS", VirtualKey::Caps),
                    ("GRAPH", VirtualKey::Graph),
                    ("KANA", VirtualKey::Code),
                ] {
                    if theme::button(ui, label, 72.0, ready, false)
                        .on_hover_text("Tap the corresponding MSX switch")
                        .clicked()
                    {
                        let (row, column) = key.matrix();
                        self.pulse_key(row, column);
                    }
                }
            });
            ui.separator();
            theme::section_title(ui, "Controllers");
            let mut game = self.keyboard.game_mode();
            if ui
                .checkbox(&mut game, "Keyboard game controls")
                .on_hover_text(
                    "Arrows + Z/X feed joystick port 1 while keyboard capture is enabled",
                )
                .changed()
            {
                self.release_input();
                self.keyboard.set_game_mode(game);
            }
            let devices = self.gamepads.devices();
            ui.horizontal(|ui| {
                for port in 0..2 {
                    led(
                        ui,
                        if port == 0 { "PAD1" } else { "PAD2" },
                        devices.iter().any(|d| d.port == Some(port)).into(),
                        theme::ACCENT,
                        "Physical controller connected to this port",
                    );
                }
            });
            if devices.is_empty() {
                theme::muted(ui, "Connect a controller to play.");
            }
            for device in devices {
                let port = device
                    .port
                    .map_or("Unassigned".into(), |port| format!("Port {}", port + 1));
                theme::muted(ui, format!("{port} · {}", device.name));
            }
            ui.separator();
            egui::CollapsingHeader::new("Type a BASIC command").show(ui, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut self.command_text)
                        .desired_rows(2)
                        .desired_width(f32::INFINITY)
                        .hint_text("PRINT \"HELLO, MSX\""),
                );
                if theme::button(ui, "Type into MSX + Return", 166., ready && !self.command_text.is_empty(), false).clicked() {
                    self.type_text(self.command_text.clone());
                }
                ui.small("Printable ASCII is typed through the real key matrix. Paste works while keys are captured.");
            });
        });
        theme::full_card(ui, |ui| {
            theme::section_title(ui, "Window behavior");
            ui.checkbox(
                &mut self.prefs.pause_on_focus_loss,
                "Pause when window loses focus",
            );
        });
    }
}
