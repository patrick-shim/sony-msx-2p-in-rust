use super::*;

impl StudioApp {
    pub(in crate::ui) fn toggle_fullscreen(&mut self, ctx: &Context) {
        self.fullscreen = !self.fullscreen;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
    }

    pub(super) fn display_controls(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let powered = self.snapshot.as_ref().is_some_and(|s| s.powered);
            let compact = ui.available_width() < 690.;
            let mode = self.snapshot.as_ref().filter(|state| state.powered).map_or(
                "Standby".into(),
                |state| {
                    if state.paused {
                        format!("{}  ·  Paused", state.mode)
                    } else {
                        format!(
                            "{}  ·  {:.1} fps",
                            state.mode, state.metrics.presentation_fps
                        )
                    }
                },
            );
            ui.allocate_ui_with_layout(
                egui::vec2(if compact { 128. } else { 152. }, 32.),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.set_min_width(if compact { 128. } else { 152. });
                    ui.add(
                        egui::Label::new(
                            RichText::new(&mode)
                                .monospace()
                                .size(11.)
                                .color(theme::SILVER),
                        )
                        .truncate(),
                    )
                    .on_hover_text(mode);
                },
            );
            theme::vertical_rule(ui, 18.0);
            for (label, integer) in [("Pixels", true), ("Fit 4:3", false)] {
                if theme::switch(ui, label, 64., self.prefs.integer_scale == integer)
                    .on_hover_text(if integer {
                        "Integer zoom with correct pixel aspect"
                    } else {
                        "Fit the full picture in a 4:3 frame"
                    })
                    .clicked()
                {
                    self.prefs.integer_scale = integer;
                }
            }
            if !compact {
                theme::vertical_rule(ui, 18.);
                let filter = if self.prefs.smooth_scaling {
                    "Smooth"
                } else {
                    "Sharp"
                };
                if theme::button(ui, filter, 70., powered, false)
                    .on_hover_text("Toggle Sharp / Smooth scaling")
                    .clicked()
                {
                    self.prefs.smooth_scaling = !self.prefs.smooth_scaling;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if Icon::Expand
                    .button(ui, "Fullscreen", 34., true, Style::Standard)
                    .on_hover_text("Fullscreen · F11")
                    .clicked()
                {
                    self.toggle_fullscreen(ui.ctx());
                }
                let capture = self.prefs.keyboard_capture;
                let label = if capture {
                    "Release · F12"
                } else {
                    "Keyboard"
                };
                if Icon::Keyboard
                    .button(
                        ui,
                        label,
                        if compact { 34. } else { 122. },
                        powered && !self.session_tools.pending(),
                        if capture { Style::Lit } else { Style::Standard },
                    )
                    .on_hover_text("Route keys to the MSX. Press F12 to release.")
                    .clicked()
                {
                    self.prefs.keyboard_capture = !capture;
                    self.release_input();
                }
                theme::vertical_rule(ui, 18.);
                let width = if ui.available_width() >= 220. {
                    94.
                } else {
                    34.
                };
                if Icon::Camera
                    .button(ui, "Capture", width, powered, Style::Standard)
                    .on_hover_text("Capture frame and enabled traces")
                    .clicked()
                {
                    self.capture();
                }
                if Icon::Save
                    .button(ui, "Save", width.min(78.), powered, Style::Standard)
                    .on_hover_text("Save disks, cartridge SRAM and machine batteries")
                    .clicked()
                {
                    self.send(Command::Save);
                }
            });
        });
    }

    pub(super) fn power_screen(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let needs_bios = self
            .snapshot
            .as_ref()
            .is_none_or(|s| s.bios_error.is_some());
        let logo_rect = egui::Rect::from_center_size(
            rect.center() - egui::vec2(0.0, 43.0),
            egui::vec2(112.0, 46.5),
        );
        branding::logo(ui, logo_rect);
        ui.painter().text(
            rect.center() - egui::vec2(0.0, 2.0),
            Align2::CENTER_CENTER,
            "SONY  HB-F1XV",
            FontId::monospace(12.0),
            theme::SILVER,
        );
        ui.painter().text(
            rect.center() + egui::vec2(0.0, 22.0),
            Align2::CENTER_CENTER,
            if needs_bios {
                "Select the Sony BIOS folder to begin"
            } else {
                "Power is off"
            },
            FontId::proportional(12.0),
            theme::MUTED,
        );
        let button = egui::Rect::from_center_size(
            rect.center() + egui::vec2(0.0, 57.0),
            egui::vec2(192.0, 32.0),
        );
        let label = if needs_bios {
            "Choose BIOS folder…"
        } else {
            "Power on"
        };
        if ui
            .scope_builder(
                egui::UiBuilder::new()
                    .max_rect(button)
                    .layout(Layout::left_to_right(Align::Center)),
                |ui| Icon::Power.button(ui, label, button.width(), true, Style::Silver),
            )
            .inner
            .clicked()
        {
            if needs_bios {
                self.pick("bios");
            } else {
                self.toggle_power();
            }
        }
    }
}
