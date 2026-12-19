use super::*;

impl StudioApp {
    pub fn begin_close(&mut self) {
        self.request_close(false);
    }
    pub fn discard_and_close(&mut self) {
        self.request_close(true);
    }
    pub(super) fn request_close(&mut self, discard: bool) {
        if self.library.is_busy() {
            self.library.close_requested = true;
            self.library.visible = true;
            self.library.cancel();
            return;
        }
        if self.dialog_operation_pending() {
            self.notice =
                Some("Wait for the media operation to finish, then close the window again.".into());
            return;
        }
        self.release_input();
        if self.session.as_ref().is_none_or(SessionHandle::is_finished) {
            self.updates.cancel_install();
            self.auto_paused = false;
            self.confirmation = None;
            self.disk_queue_editor = None;
            self.closing = true;
            self.allow_close = self.save_preferences();
            return;
        }
        let close_sent_at = self
            .session
            .as_ref()
            .map_or(0, |s| s.snapshot().shutdown_attempt);
        if self.send(Command::Shutdown { discard }) {
            self.updates.prepare_shutdown(discard);
            self.auto_paused = false;
            self.confirmation = None;
            self.disk_queue_editor = None;
            self.close_sent_at = close_sent_at;
            self.closing = true;
            self.close_failed = false;
        }
    }
    pub fn save_preferences(&mut self) -> bool {
        if let Some(Err(error)) = self.store.as_mut().map(|store| store.save(&self.prefs)) {
            self.settings_error = Some(format!("Desktop settings were not saved: {error}"));
            false
        } else {
            self.settings_error = None;
            true
        }
    }
}
