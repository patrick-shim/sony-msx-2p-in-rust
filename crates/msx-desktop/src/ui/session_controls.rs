//! State/tape actions own one receipt at a time. Drafts survive worker errors.
use super::{app::StudioApp, dialogs::DialogTransaction, theme};
use msx_session::{Command, Snapshot};
use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
#[cfg(test)]
#[path = "session_controls_tests.rs"]
mod tests;

pub(super) struct SessionTools {
    pub slot: u8,
    pub cassette_baud: u16,
    transaction: DialogTransaction,
    operation: Option<&'static str>,
    owned_notice: Option<String>,
}
impl Default for SessionTools {
    fn default() -> Self {
        Self {
            slot: 0,
            cassette_baud: 1200,
            transaction: DialogTransaction::default(),
            operation: None,
            owned_notice: None,
        }
    }
}
impl SessionTools {
    pub fn pending(&self) -> bool {
        self.transaction.pending()
    }
    pub fn observe(&mut self, snapshot: &Snapshot, finished: bool) -> Option<Result<(), String>> {
        self.transaction.observe(snapshot, finished).map(|success| {
            let operation = self.operation.take().unwrap_or("Session operation");
            if success {
                Ok(())
            } else {
                Err(format!(
                    "{operation}: {}",
                    self.transaction.error().unwrap_or("Operation failed")
                ))
            }
        })
    }
}

#[derive(Clone, Copy)]
pub(super) enum SessionPicker {
    SaveState,
    LoadState,
    OpenTape,
    ExportTape,
}

impl StudioApp {
    pub(super) fn observe_session_operation(&mut self, snapshot: &Snapshot, finished: bool) {
        match self.session_tools.observe(snapshot, finished) {
            Some(Ok(())) => {
                // The worker status and state/tape details already describe
                // success. Only clear an error owned by this operation: a
                // concurrent audio/media error must remain visible.
                if self.session_tools.owned_notice.is_some()
                    && self.notice == self.session_tools.owned_notice
                {
                    self.notice = None;
                }
                self.session_tools.owned_notice = None;
            }
            Some(Err(error)) => {
                self.notice = Some(error.clone());
                self.session_tools.owned_notice = Some(error);
            }
            None => {}
        }
    }

    pub(super) fn session_panel(&mut self, ui: &mut egui::Ui) {
        self.state_panel(ui);
        self.cassette_panel(ui);
        if self.session_tools.pending() {
            theme::muted(ui, "Waiting for the emulator worker…");
        }
        if let Some(error) = self.session_tools.transaction.error() {
            ui.add(egui::Label::new(egui::RichText::new(error).color(theme::RED_TEXT)).wrap());
        }
    }

    pub(super) fn session_tools_available(&self) -> bool {
        self.session.is_some()
            && !self.closing
            && !self.dialog_operation_pending()
            && self.snapshot.as_ref().is_none_or(|state| !state.busy)
    }

    pub(super) fn submit_session_operation(
        &mut self,
        command: Command,
        label: &'static str,
    ) -> bool {
        if !self.session_tools_available() {
            return false;
        }
        self.prefs.keyboard_capture = false;
        if matches!(
            &command,
            Command::LoadState { .. } | Command::QuickLoad { .. }
        ) {
            // A delayed native focus-gain continuation must not undo the
            // worker's always-paused restore policy.
            self.auto_paused = false;
        }
        self.release_input();
        let result = self.send_tracked(command);
        if let Err(error) = &result {
            self.session_tools.owned_notice = Some(error.clone());
        }
        self.session_tools.operation = Some(label);
        self.session_tools.transaction.submitted(result)
    }

    fn state_panel(&mut self, ui: &mut egui::Ui) {
        let available = self.session_tools_available();
        let can_save = available
            && self
                .snapshot
                .as_ref()
                .is_some_and(|state| state.powered && state.running);
        let branch = self
            .snapshot
            .as_ref()
            .and_then(|state| state.state_branch.clone());
        let last_path = self
            .snapshot
            .as_ref()
            .and_then(|state| state.last_state_path.clone());
        theme::full_card(ui, |ui| {
            theme::section_title(ui, "Save states");
            ui.small("Loading restores a paused machine. Writable disks and battery saves use a separate branch; original files stay intact.");
            ui.horizontal_wrapped(|ui| {
                egui::ComboBox::from_id_salt("quick_state_slot")
                    .width(116.0)
                    .selected_text(format!("Quick slot {}", self.session_tools.slot + 1))
                    .show_ui(ui, |ui| {
                        for slot in 0..10 { ui.selectable_value(&mut self.session_tools.slot, slot, format!("Quick slot {}", slot + 1)); }
                    });
                if theme::button(ui, "Quick save", 104.0, can_save, false)
                    .on_hover_text("Save the powered machine into local/states. The selected quick slot is replaced atomically.")
                    .clicked() {
                    self.submit_session_operation(Command::QuickSave { slot: self.session_tools.slot }, "Quick save");
                }
                if theme::button(ui, "Quick load", 104.0, available, false)
                    .on_hover_text("Restore this slot, release host input and stay paused. Resume when ready.")
                    .clicked() {
                    self.submit_session_operation(Command::QuickLoad { slot: self.session_tools.slot }, "Quick load");
                }
            });
            ui.horizontal_wrapped(|ui| {
                if theme::button(ui, "Save file…", 116.0, can_save, false).clicked()
                    && let Some(path) = self.choose_session_path(SessionPicker::SaveState)
                {
                    self.submit_session_operation(Command::SaveState { path }, "State save");
                }
                if theme::button(ui, "Load file…", 116.0, available, false).clicked()
                    && let Some(path) = self.choose_session_path(SessionPicker::LoadState)
                {
                    self.submit_session_operation(Command::LoadState { path }, "State load");
                }
            });
            if !can_save {
                theme::muted(
                    ui,
                    "Power on the MSX to save a state. Loading can start from an idle worker.",
                );
            }
            if let Some(path) = last_path {
                ui.add(
                    egui::Label::new(format!("Last state: {}", super::app::file_name(&path)))
                        .truncate(),
                )
                .on_hover_text(path.display().to_string());
            }
            if let Some(branch) = branch {
                ui.separator();
                ui.add(egui::Label::new(format!("Restore branch: {}", branch.id)).truncate())
                    .on_hover_text(format!(
                        "Battery saves: {}\nWritable disks: {}",
                        branch.saves_directory.display(),
                        branch.disks_directory.display()
                    ));
            }
        });
    }

    pub(super) fn choose_session_path(&mut self, kind: SessionPicker) -> Option<PathBuf> {
        self.prefs.keyboard_capture = false;
        self.release_input();
        let resume = self
            .snapshot
            .as_ref()
            .is_some_and(|state| state.running && !state.paused);
        if resume {
            self.send(Command::SetPaused(true));
        }
        if let Some(audio) = &self.audio {
            audio.set_paused(true);
        }
        self.audio_paused = true;
        let default = match kind {
            SessionPicker::SaveState | SessionPicker::LoadState => {
                self.workspace.join("local/states")
            }
            SessionPicker::ExportTape => self.workspace.join("local/saves"),
            SessionPicker::OpenTape => self.workspace.clone(),
        };
        let directory = if default.is_dir() {
            default
        } else {
            self.workspace.clone()
        };
        let dialog = rfd::FileDialog::new().set_directory(directory);
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let selected = match kind {
            SessionPicker::SaveState => dialog
                .set_title("Save a new MSX state in local/states")
                .add_filter("MSX Studio state", &["msxstate"])
                .set_file_name(format!("state-{timestamp}.msxstate"))
                .save_file(),
            SessionPicker::LoadState => dialog
                .set_title("Restore an MSX state (paused)")
                .add_filter("MSX Studio state", &["msxstate"])
                .pick_file(),
            SessionPicker::OpenTape => dialog
                .set_title("Open a cassette image")
                .add_filter("Cassette image", &["cas", "wav"])
                .pick_file(),
            SessionPicker::ExportTape => dialog
                .set_title("Export a new recording in local/saves")
                .add_filter("PCM WAV recording", &["wav"])
                .set_file_name(format!("tape-{timestamp}.wav"))
                .save_file(),
        };
        // Resume before submitting the selected action. A subsequent LoadState
        // then applies its own always-paused policy instead of being unpaused
        // by a stale native-picker continuation.
        if resume {
            self.send(Command::SetPaused(false));
        }
        if let Some(audio) = &self.audio {
            audio.clear();
        }
        selected
    }
}
