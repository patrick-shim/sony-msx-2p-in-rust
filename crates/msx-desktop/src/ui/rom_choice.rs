//! Mapper uncertainty remains an explicit draft until its exact worker receipt.
use super::{
    app::{StudioApp, file_name},
    dialogs::DialogTransaction,
    theme,
};
use egui::{Context, Id, Modal};
use msx_session::{Command, Snapshot};
use sony_msx::devices::cartridge::MapperKind;

fn profile_name(kind: MapperKind) -> &'static str {
    match kind {
        MapperKind::Generic8k => "Generic 8 KB",
        MapperKind::Generic16k => "Generic 16 KB",
        _ => kind.name(),
    }
}

impl StudioApp {
    pub(super) fn observe_rom_choice(&mut self, snapshot: &Snapshot) {
        let terminal = self
            .session
            .as_ref()
            .filter(|session| session.is_finished())
            .map(msx_session::SessionHandle::snapshot);
        let finished = terminal.is_some() || self.session.is_none();
        let next = terminal.as_deref().unwrap_or(snapshot);
        if let Some(choice) = &next.pending_cartridge_choice {
            let previous = self
                .snapshot
                .as_ref()
                .and_then(|state| state.pending_cartridge_choice.as_ref());
            if previous.is_none_or(|old| {
                old.slot != choice.slot || old.path != choice.path || old.report != choice.report
            }) {
                // A size-valid candidate is not a recommendation. Only the
                // detector's explicit content-based suggestion may preselect.
                self.choice_profile = choice
                    .report
                    .suggested
                    .filter(|kind| choice.report.candidates.contains(kind));
                self.choice_transaction = DialogTransaction::default();
                self.prefs.keyboard_capture = false;
                self.release_input();
            }
        }
        if self.choice_transaction.observe(next, finished) == Some(false) {
            self.notice = self.choice_transaction.error().map(str::to_owned);
        }
    }

    pub(super) fn submit_rom_choice(&mut self, cancel: bool) -> bool {
        if self.choice_transaction.pending() || self.closing {
            return false;
        }
        let Some(choice) = self
            .snapshot
            .as_ref()
            .and_then(|state| state.pending_cartridge_choice.as_ref())
        else {
            return false;
        };
        let command = if cancel {
            Command::DismissCartridgeChoice
        } else {
            let Some(kind) = self
                .choice_profile
                .filter(|kind| choice.report.candidates.contains(kind))
            else {
                return false;
            };
            Command::MountCartridge {
                slot: choice.slot,
                path: choice.path.clone(),
                kind,
            }
        };
        self.prefs.keyboard_capture = false;
        self.release_input();
        let result = self.send_tracked(command);
        self.choice_transaction.submitted(result)
    }

    pub(super) fn rom_choice(&mut self, ctx: &Context) {
        if self.closing || self.confirmation.is_some() {
            return;
        }
        let Some(choice) = self
            .snapshot
            .as_ref()
            .and_then(|state| state.pending_cartridge_choice.clone())
        else {
            return;
        };
        self.prefs.keyboard_capture = false;
        let pending = self.choice_transaction.pending();
        let error = self.choice_transaction.error().map(str::to_owned);
        let width = (ctx.content_rect().width() - 48.0).clamp(280.0, 520.0);
        let body_height = (ctx.content_rect().height() - 310.0).clamp(80.0, 400.0);
        let response = Modal::new(Id::new("cartridge_auto_choice")).show(ctx, |ui| {
            ui.set_width(width);
            theme::eyebrow(ui, "ROM AUTO-DETECTION");
            ui.heading("Choose this ROM's mapper");
            let path = choice.path.display().to_string();
            ui.add(egui::Label::new(format!("{} · connector {}", file_name(&choice.path), choice.slot)).truncate()).on_hover_text(&path);
            ui.add(egui::Label::new(egui::RichText::new(&path).small().color(theme::MUTED)).truncate()).on_hover_text(&path);
            ui.separator();
            ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
            egui::ScrollArea::vertical().id_salt("cartridge_choice_evidence").max_height(body_height)
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
                .show(ui, |ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    ui.label("The current cartridge stays inserted until a valid replacement is ready.");
                    if choice.report.suggested.is_none() {
                        ui.label("No mapper is recommended for this content. Candidate order does not indicate compatibility; choose a verified cartridge type.");
                    }
                    if let Some(reason) = &choice.report.unsupported { ui.colored_label(theme::AMBER, reason); }
                    for evidence in &choice.report.evidence { ui.label(format!("• {evidence}")); }
                    if !choice.report.candidates.is_empty() {
                        ui.small(format!("Size-valid candidates: {}", choice.report.candidates.iter().copied().map(profile_name).collect::<Vec<_>>().join(", ")));
                    }
                });
            // These controls remain outside the evidence scroll area.
            ui.separator();
            ui.add_enabled_ui(!pending, |ui| {
                ui.label("Cartridge mapper");
                egui::ComboBox::from_id_salt("uncertain_rom_profile").width(ui.available_width() - 8.0).truncate()
                    .selected_text(self.choice_profile.map_or("Choose mapper…", profile_name))
                    .show_ui(ui, |ui| {
                        for kind in &choice.report.candidates {
                            ui.selectable_value(&mut self.choice_profile, Some(*kind), profile_name(*kind));
                        }
                    });
            });
            if let Some(error) = &error {
                ui.add(egui::Label::new(egui::RichText::new(error).color(theme::RED_TEXT)).truncate()).on_hover_text(error);
            }
            if pending { ui.horizontal(|ui| { ui.spinner(); ui.small("Waiting for the emulator to confirm…"); }); }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let valid = self.choice_profile.is_some_and(|kind| choice.report.candidates.contains(&kind));
                if theme::button(ui, "Load with this profile", 172.0, !pending && valid, true).clicked() { self.submit_rom_choice(false); }
                if theme::button(ui, "Cancel", 80.0, !pending, false).clicked() { self.submit_rom_choice(true); }
            });
            ui.small("This choice applies to this ROM; Auto-detect stays available for the next file.");
        });
        if response.should_close() && !pending {
            self.submit_rom_choice(true);
        }
    }
}

#[cfg(test)]
#[path = "rom_choice_tests.rs"]
mod tests;
