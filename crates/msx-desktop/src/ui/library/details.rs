//! Shared inspector with a scrollable body and a fixed action row.
use super::{DownloadState, MachineGeneration, MediaKind, art, status, theme};
use egui::{Align, Layout, RichText, Ui, vec2};

pub(super) fn panel<R>(
    ui: &mut Ui,
    height: f32,
    id: impl std::hash::Hash,
    body: impl FnOnce(&mut Ui),
    actions: impl FnOnce(&mut Ui) -> R,
) -> R {
    egui::Frame::new()
        .fill(theme::CARD)
        .inner_margin(16)
        .corner_radius(10)
        .show(ui, |ui| {
            let inner_height = height - 32.0;
            ui.set_height(inner_height);
            ui.set_min_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            let space = inner_height - theme::BUTTON_HEIGHT - 24.0;
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), space),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_height(space);
                    egui::ScrollArea::vertical()
                        .id_salt(("game_detail", id))
                        .max_height(space)
                        .show(ui, body);
                },
            );
            ui.separator();
            ui.horizontal(actions).inner
        })
        .inner
}

pub(super) fn heading(
    ui: &mut Ui,
    title: &str,
    system: MachineGeneration,
    kind: MediaKind,
    state: DownloadState,
) {
    ui.horizontal(|ui| {
        let wide = ui.available_width() > 440.0 && ui.ctx().content_rect().height() >= 760.0;
        let side = if wide { 108.0 } else { 68.0 };
        let (icon, _) = ui.allocate_exact_size(vec2(side, side), egui::Sense::hover());
        ui.painter().rect_filled(icon, 9, theme::PANEL);
        art::media(ui.painter(), icon.shrink(side / 12.0), kind);
        ui.add_space(4.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = if wide { 8.0 } else { 4.0 };
            if wide {
                ui.add_space(11.0);
            }
            let media = match kind {
                MediaKind::Rom => "ROM cartridge",
                MediaKind::Disk => "Floppy disk",
            };
            ui.label(
                RichText::new(format!("{system}  /  {media}"))
                    .size(12.0)
                    .color(theme::MUTED),
            );
            let size = if wide { 24.0 } else { 20.0 };
            ui.add(egui::Label::new(RichText::new(title).size(size).color(theme::TEXT)).truncate())
                .on_hover_text(title);
            status::badge(ui, state);
        });
    });
    ui.separator();
}

pub(super) fn caption(ui: &mut Ui, text: impl Into<String>) {
    ui.label(RichText::new(text).size(12.0).color(theme::MUTED));
}

pub(super) fn filename(ui: &mut Ui, text: &str, full: &str) {
    ui.add(egui::Label::new(RichText::new(text).color(theme::SILVER)).truncate())
        .on_hover_text(full);
}

/// Keep the exact metadata in tooltips. In the picker, avoid repeating the
/// title already shown above the selector, and separate adjacent release tags.
pub(super) fn variant(title: &str, label: &str) -> String {
    let suffix = label
        .strip_prefix(title)
        .filter(|suffix| suffix.starts_with([' ', '(', '[']))
        .unwrap_or(label)
        .trim();
    if suffix.is_empty() {
        return label.to_owned();
    }
    if let Some(tags) = suffix.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
        return tags.replace(")(", " · ");
    }
    suffix.to_owned()
}
