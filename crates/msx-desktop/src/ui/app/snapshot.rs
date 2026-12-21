use super::*;

impl StudioApp {
    pub(super) fn refresh(&mut self, ctx: &Context) {
        if let Some(session) = &self.session {
            let next = session.snapshot();
            self.accept_snapshot(ctx, next);
        }
    }
    pub(super) fn accept_snapshot(&mut self, _ctx: &Context, next: Arc<Snapshot>) {
        self.observe_dialog_transactions(&next);
        if let Some(warning) = &next.startup_warning
            && self
                .snapshot
                .as_ref()
                .and_then(|old| old.startup_warning.as_ref())
                != Some(warning)
        {
            self.notice = Some(warning.clone());
        }
        self.prefs.fdd_turbo = next.fdd_mode == FddMode::Turbo;
        if !next.powered || !next.running {
            self.completed_frame = None;
            self.texture_frame = None;
            self.texture = None;
        }
        if next.running
            && next.bios_error.is_none()
            && self
                .snapshot
                .as_ref()
                .is_none_or(|old| old.bios_directory != next.bios_directory)
        {
            self.prefs.bios_dir = next.bios_directory.clone();
        }
        if self
            .snapshot
            .as_ref()
            .is_none_or(|old| old.ram_bytes != next.ram_bytes)
        {
            self.ram_selection = next.ram_bytes;
        }
        self.prefs.ram_bytes = next.ram_bytes;
        let now = self.started.elapsed().as_secs_f64();
        let running = next.running && !next.paused;
        self.read_pulse
            .observe(next.devices.disk_read_bytes, now, running);
        self.write_pulse
            .observe(next.devices.disk_written_bytes, now, running);
        if let Some(disk) = &next.disk
            && self
                .snapshot
                .as_ref()
                .and_then(|s| s.disk.as_ref())
                .is_none_or(|old| old.path != disk.path)
        {
            self.prefs.remember(disk.path.clone());
        }
        for (index, cartridge) in next.cartridges.iter().enumerate() {
            if let Some(cartridge) = cartridge
                && self
                    .snapshot
                    .as_ref()
                    .and_then(|s| s.cartridges[index].as_ref())
                    .is_none_or(|old| old.path != cartridge.path)
            {
                self.prefs.remember(cartridge.path.clone());
            }
        }
        self.observe_rom_choice(&next);
        if next.error != self.seen_error {
            if next.error.is_none() && self.notice.as_ref() == self.seen_error.as_ref() {
                self.notice = None;
            }
            self.seen_error = next.error.clone();
            if let Some(error) = &next.error {
                self.typing_requested = false;
                self.notice = Some(error.clone());
            }
        }
        if next.typing {
            self.typing_requested = false;
        }
        if self.closing && next.shutdown_complete && self.settings_error.is_none() {
            self.allow_close = self.save_preferences();
        }
        if self.closing
            && next.shutdown_attempt > self.close_sent_at
            && next.shutdown_error.is_some()
            && !next.shutdown_complete
        {
            self.close_failed = true;
        }
        if next.powered
            && next.running
            && let Some(frame) = &next.video
        {
            // Retention is independent of GPU upload. The draw path owns the
            // current physical geometry and uploads with that sampling once.
            self.completed_frame = Some(Arc::clone(frame));
        }
        let paused = !next.running || next.paused || self.closing;
        if paused != self.audio_paused {
            if let Some(audio) = &self.audio {
                audio.set_paused(paused);
            }
            self.audio_paused = paused;
        }
        self.snapshot = Some(next);
        self.sync_hd();
    }
}
