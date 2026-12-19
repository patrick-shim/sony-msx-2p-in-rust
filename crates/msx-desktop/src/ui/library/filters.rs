//! Search and filters share one row with a stable action slot during downloads.
use super::{
    LibraryPanel, LibraryTab, LibraryTask, MachineGeneration, MediaKind, theme,
    window::close_button,
};
use egui::{Align, Frame, Layout, Stroke, TextEdit, Ui, vec2};

impl LibraryPanel {
    pub(super) fn filters(&mut self, ui: &mut Ui) {
        let mut changed = false;
        ui.horizontal(|ui| {
            const PICKER: f32 = 124.0;
            const ACTION: f32 = 132.0;
            ui.spacing_mut().interact_size.y = theme::BUTTON_HEIGHT;
            let search_width =
                ui.available_width() - 2.0 * PICKER - ACTION - 3.0 * ui.spacing().item_spacing.x;
            changed |= search(ui, search_width, &mut self.query, self.tab);
            changed |= filter(
                ui,
                PICKER,
                "All systems",
                &mut self.generation,
                [
                    MachineGeneration::Msx,
                    MachineGeneration::Msx2,
                    MachineGeneration::Msx2Plus,
                ],
            );
            changed |= filter(
                ui,
                PICKER,
                "All media",
                &mut self.kind,
                [MediaKind::Rom, MediaKind::Disk],
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.jobs.is_busy() {
                    if theme::button(ui, "Cancel", ACTION, !self.close_requested, false).clicked() {
                        self.cancel();
                    }
                    return;
                }
                let (label, help, task) = if self.tab == LibraryTab::Browse {
                    (
                        "Refresh online",
                        "Check File-Hunter now, even if the saved list is current.",
                        LibraryTask::RefreshCatalog,
                    )
                } else {
                    (
                        "Rescan files",
                        "Check downloaded files on this computer. No internet connection needed.",
                        LibraryTask::Scan,
                    )
                };
                if theme::button(ui, label, ACTION, !self.is_busy(), false)
                    .on_hover_text(help)
                    .clicked()
                {
                    self.scan_then_catalog = false;
                    self.start(task);
                }
            });
        });
        if changed {
            self.rebuild_groups();
        }
    }
}

fn search(ui: &mut Ui, width: f32, query: &mut String, tab: LibraryTab) -> bool {
    let mut changed = false;
    Frame::new()
        .fill(theme::BG)
        .corner_radius(7)
        .show(ui, |ui| {
            ui.set_width(width);
            ui.set_height(theme::BUTTON_HEIGHT);
            ui.spacing_mut().item_spacing.x = 0.0;
            let (icon, _) =
                ui.allocate_exact_size(vec2(34.0, theme::BUTTON_HEIGHT), egui::Sense::hover());
            let stroke = Stroke::new(1.5_f32, theme::MUTED);
            let lens = icon.center() - vec2(1.5, 1.5);
            ui.painter().circle_stroke(lens, 5.5, stroke);
            ui.painter()
                .line_segment([lens + vec2(4.0, 4.0), lens + vec2(8.0, 8.0)], stroke);
            let hint = match tab {
                LibraryTab::Browse => "Search title, publisher or version",
                LibraryTab::Installed => "Search title, language or version",
            };
            let field = ui.add_sized(
                [ui.available_width() - 28.0, theme::BUTTON_HEIGHT],
                TextEdit::singleline(query)
                    .hint_text(hint)
                    .frame(false)
                    .vertical_align(Align::Center),
            );
            if field.has_focus() {
                ui.painter().rect_stroke(
                    ui.max_rect(),
                    7,
                    Stroke::new(1.0_f32, theme::ACCENT),
                    egui::StrokeKind::Inside,
                );
            }
            changed |= field.changed();
            if !query.is_empty() && close_button(ui, "Clear search").clicked() {
                query.clear();
                field.request_focus();
                changed = true;
            }
        });
    changed
}

fn filter<T: Copy + PartialEq + std::fmt::Display, const N: usize>(
    ui: &mut Ui,
    width: f32,
    all: &str,
    value: &mut Option<T>,
    options: [T; N],
) -> bool {
    let before = *value;
    egui::ComboBox::from_id_salt(all)
        .width(width)
        .truncate()
        .selected_text(value.map_or_else(|| all.to_owned(), |item| item.to_string()))
        .show_ui(ui, |ui| {
            ui.selectable_value(value, None, all);
            for option in options {
                ui.selectable_value(value, Some(option), option.to_string());
            }
        });
    before != *value
}
