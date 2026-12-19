//! Host disk selection and ordering. Only acknowledged worker state identifies
//! the mounted disk; an editor draft never changes the bay's position label.
use super::{
    app::{StudioApp, file_name},
    theme,
};
use egui::{Align, Event, Key, Layout, RichText};
use msx_session::{Command, MAX_DISK_QUEUE, Snapshot};
use std::path::PathBuf;

#[cfg(test)]
pub(super) fn caption(snapshot: Option<&Snapshot>) -> String {
    caption_for(snapshot, None)
}

pub(super) fn caption_for(snapshot: Option<&Snapshot>, title: Option<&str>) -> String {
    let Some(snapshot) = snapshot else {
        return "No disk inserted".into();
    };
    let filename = title.map(str::to_owned).unwrap_or_else(|| {
        snapshot
            .disk
            .as_ref()
            .map_or("No disk inserted".into(), |disk| file_name(&disk.path))
    });
    let count = snapshot.disk_queue.entries.len();
    if count == 0 {
        return filename;
    }
    let position = snapshot
        .disk_queue
        .active_index
        .filter(|index| *index < count)
        .map_or("-".into(), |index| (index + 1).to_string());
    format!("[{position}/{count}] {filename}")
}

impl StudioApp {
    pub(super) fn replace_disk_queue(&mut self, paths: Vec<PathBuf>) -> bool {
        self.release_input();
        self.send(Command::SetDiskQueue { paths })
    }

    pub(super) fn open_disk_queue_editor(&mut self) {
        if self.dialog_operation_pending() || self.confirmation.is_some() || self.closing {
            return;
        }
        self.prefs.keyboard_capture = false;
        self.release_input();
        self.disk_queue_transaction = super::dialogs::DialogTransaction::default();
        self.disk_queue_editor = Some(self.snapshot.as_ref().map_or_else(Vec::new, |snapshot| {
            snapshot
                .disk_queue
                .entries
                .iter()
                .map(|entry| entry.path.clone())
                .collect()
        }));
    }

    pub(super) fn apply_disk_queue_editor(&mut self) -> bool {
        if self.dialog_operation_pending() || self.closing {
            return false;
        }
        let Some(paths) = self.disk_queue_editor.clone() else {
            return false;
        };
        self.release_input();
        let result = self.send_tracked(Command::EditDiskQueue { paths });
        self.disk_queue_transaction.submitted(result)
    }

    pub(super) fn cancel_disk_queue_editor(&mut self) {
        if !self.disk_queue_transaction.pending() {
            self.disk_queue_editor = None;
            self.disk_queue_transaction = super::dialogs::DialogTransaction::default();
        }
    }

    pub(super) fn disk_queue_shortcuts(
        &mut self,
        ctx: &egui::Context,
        focused: bool,
        blocked: bool,
    ) {
        if !ctx.input(|input| input.modifiers.ctrl) {
            self.disk_shortcut_held = false;
        }
        if !focused || blocked || ctx.wants_keyboard_input() {
            return;
        }
        let (consumed, delta) = ctx.input_mut(|input| {
            let is_cycle = |event: &Event| {
                matches!(event,
                Event::Key { key: Key::PageDown | Key::PageUp, modifiers, .. }
                    if modifiers.ctrl && !modifiers.alt && !modifiers.shift && !modifiers.mac_cmd)
            };
            let delta = input.events.iter().find_map(|event| match event {
                Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    ..
                } if is_cycle(event) => Some(if *key == Key::PageDown { 1 } else { -1 }),
                _ => None,
            });
            // Held-key repeats and releases belong to this host shortcut too.
            let consumed = input.events.iter().any(is_cycle);
            input.events.retain(|event| !is_cycle(event));
            (consumed, delta)
        });
        if consumed {
            if !self.disk_shortcut_held {
                self.release_input();
            }
            self.disk_shortcut_held = true;
        }
        if let Some(delta) = delta {
            self.send(Command::CycleDisk { delta });
        }
    }

    pub(super) fn disk_queue_dialog(&mut self, ctx: &egui::Context) {
        if self.closing || self.confirmation.is_some() {
            return;
        }
        let Some(mut draft) = self.disk_queue_editor.clone() else {
            return;
        };
        let mut close = false;
        let pending = self.disk_queue_transaction.pending();
        let error = self.disk_queue_transaction.error().map(str::to_owned);
        let response = egui::Modal::new(egui::Id::new("disk_queue_editor")).show(ctx, |ui| {
            ui.set_width(600.0_f32.min(ctx.content_rect().width() - 48.0));
            ui.heading("Disk queue");
            ui.label("Ctrl+PageDown: next disk · Ctrl+PageUp: previous disk");
            ui.small("Cycles wrap around. The worker saves changes before swapping; the running game is not reset.");
            if let Some(error) = &error {
                ui.colored_label(theme::RED_TEXT, error);
                ui.small("Your order is still here. Restore the missing image or adjust the list, then retry.");
            }
            if pending {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Applying order…");
                });
            }
            ui.separator();
            if draft.is_empty() {
                theme::muted(ui, "No queued disks. Use Disk options → Queue disks to select up to 64 images.");
            }
            let mounted = self.snapshot.as_ref().and_then(|s| s.disk.as_ref()).map(|disk| disk.path.clone());
            let mut change = None;
            egui::ScrollArea::vertical().max_height((ctx.content_rect().height() - 235.0).clamp(80.0, 350.0))
                .show(ui, |ui| {
                    for (index, path) in draft.iter().enumerate() {
                        ui.push_id(index, |ui| ui.horizontal(|ui| {
                            ui.add_sized([26.0, 28.0], egui::Label::new(format!("{}", index + 1)));
                            let controls = 56.0 * 2.0 + 68.0 + ui.spacing().item_spacing.x * 3.0;
                            let room = (ui.available_width() - controls).max(30.0);
                            ui.allocate_ui_with_layout(egui::vec2(room, 28.0), Layout::left_to_right(Align::Center), |ui| {
                                ui.set_min_width(room);
                                let label = if mounted.as_ref() == Some(path) { format!("{} · mounted", file_name(path)) } else { file_name(path) };
                                ui.add(egui::Label::new(RichText::new(label).size(12.0)).truncate()).on_hover_text(path.display().to_string());
                            });
                            if theme::button(ui, "Up", 56.0, !pending && index != 0, false).clicked() { change = Some((index, -1)); }
                            if theme::button(ui, "Down", 56.0, !pending && index + 1 < draft.len(), false).clicked() { change = Some((index, 1)); }
                            if theme::button(ui, "Remove", 68.0, !pending, false).clicked() { change = Some((index, 0)); }
                        }));
                    }
                });
            if let Some((index, delta)) = change {
                match delta { -1 => draft.swap(index, index - 1), 1 => draft.swap(index, index + 1), _ => { draft.remove(index); } }
            }
            ui.separator();
            ui.small(format!("{} / {MAX_DISK_QUEUE} disks. Editing order or removing a row keeps the currently mounted disk.", draft.len()));
            ui.horizontal(|ui| {
                if theme::button(ui, "Apply order", 96.0, !pending, true).clicked() {
                    self.disk_queue_editor = Some(draft.clone());
                    self.apply_disk_queue_editor();
                }
                if theme::button(ui, "Cancel", 76.0, !pending, false).clicked() { close = true; }
                if theme::button(ui, "Clear queue", 96.0, !pending && !draft.is_empty(), false).clicked()
                    && !self.disk_queue_transaction.pending()
                { draft.clear(); }
            });
        });
        close |= response.should_close();
        if close && !self.disk_queue_transaction.pending() {
            self.cancel_disk_queue_editor();
        } else {
            self.disk_queue_editor = Some(draft);
        }
    }
}
