use super::*;

impl StudioApp {
    pub(super) fn transport_bar(&mut self, ctx: &Context) {
        egui::TopBottomPanel::top("transport")
            .frame(
                egui::Frame::new()
                    .fill(theme::PANEL)
                    .stroke(Stroke::new(1.0_f32, theme::LINE))
                    .inner_margin(egui::Margin::symmetric(14, 10)),
            )
            .show(ctx, |ui| {
                theme::centered(ui, |ui| {
                    let mut band = ui.available_rect_before_wrap();
                    band.set_height(36.);
                    let mut group = |id, rect, layout, f: fn(&mut Self, &mut egui::Ui)| {
                        ui.scope_builder(
                            egui::UiBuilder::new()
                                .id_salt(id)
                                .max_rect(rect)
                                .layout(layout),
                            |ui| f(self, ui),
                        );
                    };
                    group(
                        "brand",
                        band,
                        Layout::left_to_right(Align::Center),
                        Self::identity,
                    );
                    let middle = egui::Rect::from_center_size(band.center(), egui::vec2(260., 36.));
                    group(
                        "play",
                        middle,
                        Layout::left_to_right(Align::Center),
                        Self::transport,
                    );
                    group(
                        "tools",
                        band,
                        Layout::right_to_left(Align::Center),
                        Self::audio_tools,
                    );
                });
            });
    }

    fn identity(&mut self, ui: &mut egui::Ui) {
        let powered = self.snapshot.as_ref().is_some_and(|s| s.powered);
        let busy = self.snapshot.as_ref().is_some_and(|s| s.busy);
        if Icon::Power
            .button(
                ui,
                "Power",
                36.,
                !busy,
                if powered { Style::Lit } else { Style::Standard },
            )
            .on_hover_text(if powered {
                "Save media and power off"
            } else {
                "Power on"
            })
            .clicked()
        {
            self.toggle_power();
        }
        ui.add_space(3.);
        theme::vertical_rule(ui, 28.);
        ui.add_space(4.);
        branding::identity(ui);
    }

    fn transport(&mut self, ui: &mut egui::Ui) {
        let ready = self.snapshot.as_ref().is_some_and(|s| s.running);
        let paused = self.snapshot.as_ref().is_some_and(|s| s.paused);
        let (icon, label, style) = if paused {
            (Icon::Play, "Resume", Style::Primary)
        } else {
            (Icon::Pause, "Pause", Style::Primary)
        };
        if icon
            .button(ui, label, 98., ready, style)
            .on_hover_text("Pause or resume · F9")
            .clicked()
        {
            self.toggle_pause();
        }
        if Icon::Step
            .button(ui, "Step", 64., ready, Style::Standard)
            .on_hover_text("Advance one frame · F10")
            .clicked()
        {
            self.release_input();
            self.send(Command::StepFrame);
        }
        if Icon::Restart
            .button(ui, "Restart", 86., ready, Style::Standard)
            .on_hover_text("Restart the MSX")
            .clicked()
        {
            self.release_input();
            self.confirmation = Some(Confirmation::Reset);
        }
    }

    fn audio_tools(&mut self, ui: &mut egui::Ui) {
        if Icon::Library
            .button(ui, "Library", 98., true, Style::Silver)
            .on_hover_text("Browse games and play downloads")
            .clicked()
        {
            self.open_library();
        }
        let tools = Icon::Settings.button(ui, "Tools", 80., true, Style::Standard);
        if tools.clicked() {
            self.open_tools(if self.updates.available() {
                ToolTab::Updates
            } else {
                ToolTab::Input
            });
        }
        if self.updates.available() {
            ui.painter()
                .circle_filled(tools.rect.right_top(), 4., theme::AMBER);
            tools.on_hover_text("A new version is available");
        }
        theme::vertical_rule(ui, 20.);
        if theme::button(
            ui,
            &format!("{:.0}%", self.prefs.volume * 100.),
            52.,
            true,
            false,
        )
        .on_hover_text("Volume and playback settings")
        .clicked()
        {
            self.open_tools(ToolTab::PictureSound);
        }
        let (icon, label) = if self.prefs.mute {
            (Icon::Silent, "Unmute")
        } else {
            (Icon::Sound, "Mute")
        };
        if icon
            .button(ui, label, 32., true, Style::Standard)
            .on_hover_text(label)
            .clicked()
        {
            self.prefs.mute = !self.prefs.mute;
            if let Some(audio) = &self.audio {
                audio.set_muted(self.prefs.mute);
            }
        }
    }
}
