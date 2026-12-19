use super::*;

impl StudioApp {
    pub fn send(&mut self, command: Command) -> bool {
        let result = self
            .session
            .as_ref()
            .ok_or_else(|| "The emulator worker is unavailable".to_owned())
            .and_then(|session| session.send(command).map_err(|error| error.to_string()));
        if let Err(error) = result {
            self.notice = Some(error);
            false
        } else {
            true
        }
    }
    pub fn release_input(&mut self) {
        self.keyboard.release_all();
        self.send(Command::ReleaseInput);
        self.sent_pads = [JoystickState::default(); 2];
        self.routed_keyboard = false;
        self.typing_requested = false;
    }
    pub(in crate::ui) fn floppy_turbo(&self) -> bool {
        self.snapshot
            .as_ref()
            .map_or(self.prefs.fdd_turbo, |s| s.fdd_mode == FddMode::Turbo)
    }
    pub(in crate::ui) fn set_floppy_turbo(&mut self, turbo: bool) {
        self.send(Command::SetFddMode(if turbo {
            FddMode::Turbo
        } else {
            FddMode::Native
        }));
    }
    pub(in crate::ui) fn toggle_power(&mut self) {
        self.release_input();
        if self.snapshot.as_ref().is_some_and(|s| s.running) {
            self.confirmation = Some(Confirmation::PowerOff);
        } else {
            self.send(Command::Boot);
        }
    }
    pub fn type_text(&mut self, text: String) {
        self.release_input();
        self.typing_requested = self.send(Command::TypeText(text));
    }
    pub fn pulse_key(&mut self, row: u8, column: u8) {
        self.release_input();
        self.typing_requested = self.send(Command::PulseKey {
            row,
            column,
            frames: 3,
        });
    }
    pub(super) fn deliver_edges(&mut self, edges: Vec<KeyEdge>) -> bool {
        for edge in edges {
            if !self.send(Command::Key {
                row: edge.row,
                column: edge.column,
                pressed: edge.pressed,
            }) {
                // ReleaseInput increments the urgent epoch even when the bounded
                // queue is full. Never forget a release after projecting it locally.
                self.release_input();
                return false;
            }
        }
        true
    }
    pub fn toggle_pause(&mut self) {
        if let Some(snapshot) = &self.snapshot {
            let paused = snapshot.paused;
            self.auto_paused = false;
            self.release_input();
            self.send(Command::SetPaused(!paused));
        }
    }
}
