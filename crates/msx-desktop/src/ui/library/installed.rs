//! Library downloads only. Personal media is opened directly from the media deck.
use super::{
    DownloadState, InstalledSet, LibraryPanel, LibraryTab, MediaKind, details, rows, theme,
};
use crate::ui::app::file_name;
use egui::Ui;

impl LibraryPanel {
    pub(super) fn installed_view(&mut self, ui: &mut Ui, height: f32) -> Option<InstalledSet> {
        if self.installed.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space(height * 0.24);
                ui.heading("No Library downloads yet");
                details::caption(
                    ui,
                    "Games you download from All games appear here for offline play.",
                );
                if theme::action(ui, "Browse all games", true).clicked() {
                    self.tab = LibraryTab::Browse;
                    self.request_catalog();
                }
            });
            return None;
        }
        let visible = self.visible_downloads();
        if visible.is_empty() {
            self.no_matches(ui, height);
            return None;
        }
        let mut selected = visible
            .iter()
            .copied()
            .find(|index| {
                self.selected_installed.as_ref() == Some(&self.installed[*index].directory)
            })
            .unwrap_or_else(|| {
                self.selected_image = 0;
                visible[0]
            });

        ui.columns(2, |panes| {
            let heading = format!(
                "{}   /   Library downloads only",
                rows::count(visible.len(), "release")
            );
            rows::list(
                &mut panes[0],
                "library_installed",
                heading,
                height,
                visible.len(),
                |ui, row| {
                    let index = visible[row];
                    let set = &self.installed[index];
                    let subtitle = format!(
                        "{} · {} · {} · {}",
                        set.generation,
                        set.kind,
                        set.language.as_deref().unwrap_or("Unknown language"),
                        rows::count(set.paths.len(), "image")
                    );
                    if rows::entry(
                        ui,
                        set.kind,
                        &set.title,
                        &subtitle,
                        selected == index,
                        DownloadState::Downloaded,
                    ) {
                        selected = index;
                        self.selected_image = 0;
                    }
                },
            );
            let set = &self.installed[selected];
            if self.selected_installed.as_ref() != Some(&set.directory) {
                self.selected_installed = Some(set.directory.clone());
            }
            let enabled = !self.is_busy() && !self.close_requested && !set.paths.is_empty();
            let play = details::panel(
                &mut panes[1],
                height,
                &set.directory,
                |ui| download_details(ui, set, &mut self.selected_image),
                |ui| {
                    theme::button(ui, "Play", ui.available_width(), enabled, true)
                        .on_hover_text(
                            "Check the downloaded files and restart the emulator with this game.",
                        )
                        .clicked()
                },
            );
            play.then(|| selection(set, self.selected_image))
        })
    }

    fn visible_downloads(&self) -> Vec<usize> {
        let query = self.query.to_lowercase();
        self.installed
            .iter()
            .enumerate()
            .filter(|(_, set)| {
                self.generation.is_none_or(|g| set.generation == g)
                    && self.kind.is_none_or(|k| set.kind == k)
                    && (query.is_empty()
                        || format!(
                            "{} {} {}",
                            set.title,
                            set.language.as_deref().unwrap_or_default(),
                            set.variant.as_deref().unwrap_or_default()
                        )
                        .to_lowercase()
                        .contains(&query))
            })
            .map(|(index, _)| index)
            .collect()
    }
}

fn download_details(ui: &mut Ui, set: &InstalledSet, index: &mut usize) {
    details::heading(
        ui,
        &set.title,
        set.generation,
        set.kind,
        DownloadState::Downloaded,
    );
    let language = set.language.as_deref().unwrap_or("Unknown language");
    details::caption(ui, format!("Library download  /  {language}"));
    if let Some(variant) = &set.variant {
        details::filename(ui, &details::variant(&set.title, variant), variant);
    }
    if set.paths.len() > 1 {
        details::caption(
            ui,
            if set.kind == MediaKind::Rom {
                "ROM image"
            } else {
                "Starting disk"
            },
        );
        *index = (*index).min(set.paths.len() - 1);
        choose_image(ui, set, index);
    } else if let Some(path) = set.paths.first() {
        details::filename(ui, &file_name(path), &path.display().to_string());
    }
    ui.horizontal(|ui| {
        let folder = set.directory.display().to_string();
        if ui.link("Copy folder path").on_hover_text(&folder).clicked() {
            ui.ctx().copy_text(folder.clone());
        }
        details::filename(ui, &file_name(&set.directory), &folder);
    });
    if set.kind == MediaKind::Disk {
        details::caption(ui, "Use a writable copy for disk saves.");
    }
}

fn choose_image(ui: &mut Ui, set: &InstalledSet, index: &mut usize) {
    let current = &set.paths[*index];
    let choices = |ui: &mut Ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
        ui.spacing_mut().item_spacing.y = 2.0;
        for (n, path) in set.paths.iter().enumerate() {
            ui.radio_value(index, n, file_name(path))
                .on_hover_text(path.display().to_string());
        }
    };
    if set.paths.len() <= 4 {
        ui.scope(choices);
    } else {
        egui::ComboBox::from_id_salt("library_image")
            .width(ui.available_width())
            .truncate()
            .selected_text(file_name(current))
            .show_ui(ui, choices)
            .response
            .on_hover_text(set.paths[*index].display().to_string());
    }
}

/// The launch order is temporary. Keep the on-disk set and its index untouched.
fn selection(set: &InstalledSet, selected: usize) -> InstalledSet {
    let mut chosen = set.clone();
    if !chosen.paths.is_empty() {
        let first = selected.min(chosen.paths.len() - 1);
        if chosen.kind == MediaKind::Rom {
            chosen.paths = vec![chosen.paths[first].clone()];
        } else {
            chosen.paths.rotate_left(first);
        }
    }
    chosen
}
