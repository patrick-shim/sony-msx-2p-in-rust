//! Confirmations for reset, media removal and shutdown failures.
use super::{
    app::{Confirmation, StudioApp},
    theme,
};
use egui::{Context, Id, Modal};
use msx_session::{Command, CommandId, Snapshot};

/// A dialog owns its draft until the worker acknowledges this exact command.
/// Ordinary input and later global errors cannot acknowledge an earlier action.
#[derive(Default)]
pub(super) struct DialogTransaction {
    pending: Option<CommandId>,
    error: Option<String>,
}

impl DialogTransaction {
    pub(super) fn pending(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub(super) fn submitted(&mut self, result: Result<CommandId, String>) -> bool {
        if self.pending() {
            return false;
        }
        match result {
            Ok(id) => {
                self.pending = Some(id);
                self.error = None;
                true
            }
            Err(error) => {
                self.error = Some(error);
                false
            }
        }
    }

    pub(super) fn observe(&mut self, snapshot: &Snapshot, worker_finished: bool) -> Option<bool> {
        let id = self.pending?;
        let result = if let Some(outcome) = snapshot.command_results.iter().find(|r| r.id == id) {
            outcome.result.clone()
        } else if worker_finished {
            Err("The emulator worker stopped before confirming this action. Your dialog has been kept open.".into())
        } else {
            return None;
        };
        self.pending = None;
        let success = result.is_ok();
        self.error = result.err();
        Some(success)
    }
}

fn confirmation_command(confirmation: &Confirmation, discard: bool) -> Option<Command> {
    match (confirmation, discard) {
        (Confirmation::Reset, false) => Some(Command::PowerReset),
        (Confirmation::ResetWithControl, false) => Some(Command::PowerResetWithControl),
        (Confirmation::PowerOff, false) => Some(Command::PowerOff),
        (Confirmation::EjectDisk, discard) => Some(Command::EjectDisk { discard }),
        (Confirmation::EjectCartridge(slot), discard) => Some(Command::EjectCartridge {
            slot: *slot,
            discard,
        }),
        // Restart/power-off never offer an implicit discard operation.
        _ => None,
    }
}

impl StudioApp {
    pub(super) fn dialog_operation_pending(&self) -> bool {
        self.confirmation_transaction.pending()
            || self.disk_queue_transaction.pending()
            || self.choice_transaction.pending()
            || self.library.launch_pending()
            || self.session_tools.pending()
    }

    pub(super) fn send_tracked(&mut self, command: Command) -> Result<CommandId, String> {
        let result = self
            .session
            .as_ref()
            .ok_or_else(|| "The emulator worker is unavailable".to_owned())
            .and_then(|session| {
                session
                    .send_tracked(command)
                    .map_err(|error| error.to_string())
            });
        if let Err(error) = &result {
            self.notice = Some(error.clone());
        }
        result
    }

    pub(super) fn observe_dialog_transactions(&mut self, snapshot: &Snapshot) {
        // The worker can finish between this frame's snapshot read and this
        // check. Its final publication may contain the receipt missing from
        // `snapshot`, so inspect that before reporting an unacknowledged stop.
        let terminal_snapshot = self
            .session
            .as_ref()
            .filter(|session| session.is_finished())
            .map(msx_session::SessionHandle::snapshot);
        let finished = terminal_snapshot.is_some() || self.session.is_none();
        let snapshot = terminal_snapshot.as_deref().unwrap_or(snapshot);
        if let Some(success) = self.confirmation_transaction.observe(snapshot, finished) {
            if success {
                self.confirmation = None;
            } else {
                self.notice = self.confirmation_transaction.error.clone();
            }
        }
        if let Some(success) = self.disk_queue_transaction.observe(snapshot, finished) {
            if success {
                self.disk_queue_editor = None;
            } else {
                self.notice = self.disk_queue_transaction.error.clone();
            }
        }
        self.observe_session_operation(snapshot, finished);
    }

    pub(super) fn submit_confirmation(&mut self, discard: bool) -> bool {
        if self.dialog_operation_pending() || self.closing {
            return false;
        }
        let Some(command) = self
            .confirmation
            .as_ref()
            .and_then(|confirmation| confirmation_command(confirmation, discard))
        else {
            return false;
        };
        self.prefs.keyboard_capture = false;
        self.release_input();
        let result = self.send_tracked(command);
        self.confirmation_transaction.submitted(result)
    }

    pub(super) fn cancel_confirmation(&mut self) {
        if !self.confirmation_transaction.pending() {
            self.confirmation = None;
            self.confirmation_transaction = DialogTransaction::default();
        }
    }

    pub(super) fn confirmations(&mut self, ctx: &Context) {
        if self.confirmation.is_some() && !self.closing {
            // Closing a modal must not immediately recapture guest keys in the
            // same frame. The canvas click is the explicit capture action.
            self.prefs.keyboard_capture = false;
            let pending = self.confirmation_transaction.pending();
            let error = self.confirmation_transaction.error().map(str::to_owned);
            let response = Modal::new(Id::new("confirm_machine_action")).show(ctx, |ui| {
                ui.set_max_width(420.0);
                let reset = matches!(self.confirmation, Some(Confirmation::Reset | Confirmation::ResetWithControl));
                let power_off = matches!(self.confirmation, Some(Confirmation::PowerOff));
                ui.heading(if reset {
                    if matches!(self.confirmation, Some(Confirmation::ResetWithControl)) { "Restart with CTRL held?" } else { "Restart the MSX?" }
                } else if power_off {
                    "Switch the MSX off?"
                } else {
                    "Save changes before ejecting?"
                });
                ui.label(if reset {
                    "The current program and RAM will be lost. Disk and SRAM changes will be saved first."
                } else if power_off {
                    "Disk and battery changes will be saved before power is switched off. Powering on starts a fresh machine; the current program and RAM are not a saved checkpoint."
                } else {
                    "Saving must succeed before this medium is removed. You can also explicitly discard its unsaved changes."
                });
                if let Some(error) = &error {
                    ui.colored_label(theme::RED_TEXT, error);
                }
                if pending {
                    ui.horizontal_wrapped(|ui| {
                        ui.spinner();
                        ui.label("Waiting for the worker to finish…");
                    });
                }
                ui.add_space(10.0);
                ui.add_enabled_ui(!pending, |ui| ui.horizontal_wrapped(|ui| {
                    let label = if reset { "Save & restart" } else if power_off { "Save & power off" } else { "Save & eject" };
                    if theme::action(ui, label, true).clicked() {
                        self.submit_confirmation(false);
                    }
                    if theme::action(ui, "Keep working", false).clicked() {
                        self.cancel_confirmation();
                    }
                    if !reset && !power_off
                        && theme::destructive_action(ui, "Discard changes")
                            .clicked()
                    {
                        self.submit_confirmation(true);
                    }
                }));
            });
            // Consume Escape even while pending, but never pretend it cancels a
            // command already accepted by the worker.
            if response.should_close() {
                self.cancel_confirmation();
            }
        }
        if self.closing {
            Modal::new(Id::new("closing_msx_studio")).show(ctx, |ui| {
                ui.set_max_width(420.0);
                if let Some(error) = self.settings_error.clone() {
                    ui.heading("Machine saved; settings need attention");
                    ui.colored_label(theme::AMBER, error);
                    ui.label("The machine has stopped and its media are safe. Retry saving preferences, or close while keeping the existing settings file.");
                    ui.horizontal_wrapped(|ui| {
                        if theme::action(ui, "Retry settings", false).clicked() { self.allow_close = self.save_preferences(); }
                        if theme::action(ui, "Close with existing settings", false).clicked() { self.allow_close = true; }
                    });
                } else if self.close_failed {
                    ui.heading("Your changes could not be saved");
                    if let Some(error) = self.snapshot.as_ref().and_then(|s| s.shutdown_error.as_ref()) {
                        ui.colored_label(theme::RED_TEXT, error);
                    }
                    ui.label("The machine is still open. Repair the destination and retry, keep working, or discard unsaved disk and SRAM changes.");
                    ui.horizontal_wrapped(|ui| {
                        if theme::action(ui, "Retry saving", true).clicked() {
                            self.begin_close();
                        }
                        if theme::action(ui, "Keep open", false).clicked() {
                            self.closing = false;
                            self.close_failed = false;
                        }
                        if theme::destructive_action(ui, "Close without saving")
                            .clicked()
                        {
                            self.discard_and_close();
                        }
                    });
                } else {
                    ui.spinner();
                    ui.heading("Saving media and closing…");
                }
            });
        }
    }
}
