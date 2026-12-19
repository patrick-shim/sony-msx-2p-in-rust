use super::*;

impl StudioApp {
    fn lamps(&self, ui: &mut egui::Ui) {
        let powered = self.snapshot.as_ref().is_some_and(|state| state.powered);
        let ready = powered && self.snapshot.as_ref().is_some_and(|state| state.running);
        let paused = self.snapshot.as_ref().is_some_and(|state| state.paused);
        let busy = self.snapshot.as_ref().is_some_and(|state| state.busy);
        led(
            ui,
            "PWR",
            powered.into(),
            theme::POWER_LAMP,
            "Emulated machine power",
        );
        led(
            ui,
            "RUN",
            (ready && !paused && !busy).into(),
            theme::AMBER,
            "Emulated execution running",
        );
        led(
            ui,
            "PAUSE",
            (ready && paused).into(),
            theme::AMBER,
            "Transport paused",
        );
        led(
            ui,
            "I/O",
            if busy { LedState::Blink } else { LedState::Off },
            theme::AMBER,
            "Host media loading, saving or capture in progress",
        );

        theme::vertical_rule(ui, 14.);
        let sound = self.snapshot.as_ref().is_some_and(|state| state.powered)
            && self
                .audio
                .as_ref()
                .is_some_and(|audio| !audio.metrics().failed)
            && !self.prefs.mute;

        led(
            ui,
            "AUDIO",
            sound.into(),
            theme::AMBER,
            "Output device available and unmuted",
        );
        led(
            ui,
            "LIB",
            if self.library.is_busy() {
                LedState::Blink
            } else {
                LedState::Off
            },
            theme::BLUE,
            self.library.status(),
        );

        led(
            ui,
            "KEYS",
            (self.routed_keyboard && powered).into(),
            theme::AMBER,
            "Click the screen to capture keys. F12 releases them.",
        );
        theme::vertical_rule(ui, 14.);
    }

    fn host_lamps(&self, ui: &mut egui::Ui) {
        let devices = self
            .snapshot
            .as_ref()
            .map(|s| s.devices)
            .unwrap_or_default();
        let powered = self.snapshot.as_ref().is_some_and(|s| s.powered);
        let control = powered && self.snapshot.as_ref().is_some_and(|s| s.boot_control);
        let tracing = powered && self.snapshot.as_ref().is_some_and(|s| s.trace_enabled);
        led(
            ui,
            "CAPS",
            (powered && devices.caps_led).into(),
            theme::AMBER,
            "CAPS lamp",
        );
        led(
            ui,
            "KANA",
            (powered && devices.kana_led).into(),
            theme::AMBER,
            "KANA lamp",
        );
        led(
            ui,
            "BOOT",
            control.into(),
            theme::AMBER,
            "CTRL held until frame 900 for disk startup. F12 cancels it.",
        );
        led(
            ui,
            "REC",
            if tracing {
                LedState::Blink
            } else {
                LedState::Off
            },
            theme::RED,
            "Diagnostic tracing",
        );
        led(
            ui,
            "ERR",
            if self.notice.is_some() {
                LedState::Blink
            } else {
                LedState::Off
            },
            theme::RED,
            self.notice.as_deref().unwrap_or("No current host error"),
        );
    }

    pub(super) fn message(&self) -> &str {
        if let Some(notice) = &self.notice {
            return notice;
        }
        let Some(state) = &self.snapshot else {
            return "Starting MSX session";
        };
        if !state.powered && !state.busy && state.bios_error.is_none() && state.error.is_none() {
            return "Power off";
        }
        // The worker retains the last command message until the next command.
        // Once the prompt is visible, show the current machine state instead.
        if state.status == "Booting Sony firmware"
            && state.running
            && !state.busy
            && state.error.is_none()
        {
            if state.screen_text.contains("MSX BASIC")
                && state.screen_text.lines().any(|l| l.trim() == "Ok")
            {
                return "MSX BASIC ready";
            }
            if state.video.is_some() {
                return "Running";
            }
        }
        &state.status
    }

    fn status_row(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing.x = if ui.available_width() < 1060. { 2. } else { 7. };
        self.lamps(ui);
        self.host_lamps(ui);
        theme::vertical_rule(ui, 16.);
        let error = self.notice.is_some();
        let message = self.message();
        let actions = if error { 156. } else { 64. };
        let room = (ui.available_width() - actions).max(30.);
        ui.allocate_ui_with_layout(
            egui::vec2(room, 20.),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.set_min_width(room);
                let ink = if error { theme::RED_TEXT } else { theme::MUTED };
                ui.add(egui::Label::new(RichText::new(message).size(11.).color(ink)).truncate())
                    .on_hover_text(message);
            },
        );
        let (label, width) = if error {
            ("Details", 62.)
        } else {
            ("Log", 48.)
        };
        if theme::button(ui, label, width, true, false)
            .on_hover_text("Open session activity and the complete message")
            .clicked()
        {
            self.open_tools(ToolTab::Activity);
        }
        if error
            && theme::button(ui, "Dismiss", 68., true, false)
                .on_hover_text("Dismiss the message and retain unsaved changes")
                .clicked()
        {
            self.notice = None;
        }
    }

    pub(super) fn status_bar(&mut self, ctx: &Context) {
        egui::TopBottomPanel::bottom("hardware_status")
            .frame(
                egui::Frame::new()
                    .fill(theme::PANEL)
                    .inner_margin(egui::Margin::symmetric(14, 5)),
            )
            .show(ctx, |ui| {
                theme::centered(ui, |ui| ui.horizontal(|ui| self.status_row(ui)));
            });
    }
}
