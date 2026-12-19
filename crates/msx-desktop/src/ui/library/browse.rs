//! All games. Prefer the catalog language order, and only offer local play
//! for the exact release chosen in the inspector.
use super::{
    DownloadState, GameGroup, LibraryPanel, LibraryTab, LibraryTask, LocalIndex, details, rows,
    theme,
};
use egui::Ui;
use msx_media_library::CatalogRelease;

enum Intent {
    Install { play: bool },
    PlayLocal,
}

impl LibraryPanel {
    pub(super) fn browse(&mut self, ui: &mut Ui, height: f32) {
        if self.catalog.is_none() {
            ui.vertical_centered(|ui| {
                ui.add_space(height * 0.24);
                if self.jobs.is_busy() {
                    ui.heading("Opening your library…");
                } else {
                    ui.heading("No saved catalog");
                    details::caption(
                        ui,
                        "Load the list of MSX, MSX2 and MSX2+ games from File-Hunter.",
                    );
                    if theme::action(ui, "Load catalog", true).clicked() {
                        self.start(LibraryTask::Catalog);
                    }
                }
                if !self.installed.is_empty()
                    && theme::action(ui, "Open Downloads", false).clicked()
                {
                    self.tab = LibraryTab::Installed;
                    self.scan_then_catalog = false;
                }
            });
            return;
        }
        if self.groups.is_empty() {
            self.no_matches(ui, height);
            return;
        }

        ui.columns(2, |panes| {
            let local = self
                .group_downloads
                .iter()
                .filter(|count| **count > 0)
                .count();
            let heading = format!(
                "{}   /   {local} with downloads",
                rows::count(self.groups.len(), "game")
            );
            rows::list(
                &mut panes[0],
                "library_games",
                heading,
                height,
                self.groups.len(),
                |ui, index| {
                    if self.browse_row(ui, index) {
                        self.selected_group = Some(index);
                        self.select_preferred_release();
                    }
                },
            );

            let Some(group) = self.selected_group.and_then(|i| self.groups.get(i)) else {
                return;
            };
            let mut chosen = self.selected_release;
            let intent = details::panel(
                &mut panes[1],
                height,
                (&group.title, group.machine, group.kind),
                |ui| release_details(ui, group, &self.local_index, &mut chosen),
                |ui| {
                    let release = group.releases.get(self.selected_release)?;
                    let enabled = release.complete && !self.is_busy() && !self.close_requested;
                    actions(ui, self.local_index.find(release).is_some(), enabled)
                },
            );
            self.selected_release = chosen;
            match intent {
                Some(Intent::PlayLocal) => {
                    if let Some(set) = group
                        .releases
                        .get(chosen)
                        .and_then(|r| self.local_release(r))
                    {
                        self.play_cached(set);
                    }
                }
                Some(Intent::Install { play }) => self.install_selected(play),
                None => {}
            }
        });
    }

    fn browse_row(&self, ui: &mut Ui, index: usize) -> bool {
        let group = &self.groups[index];
        let selected = self.selected_group == Some(index);
        let release = if selected {
            group.releases.get(self.selected_release)
        } else {
            group.preferred_release().or_else(|| group.releases.first())
        };
        let language =
            release.map_or_else(|| "Unknown language".into(), |r| r.language.to_string());
        let archives = release.map_or(0, |r| r.entries.len());
        let subtitle = format!(
            "{} · {} · {} · {} · {}",
            group.machine,
            group.kind,
            language,
            rows::count(archives, "archive"),
            rows::count(group.releases.len(), "version")
        );
        let state = if release.is_some_and(|r| self.local_index.find(r).is_some()) {
            DownloadState::Downloaded
        } else if self
            .group_downloads
            .get(index)
            .is_some_and(|count| *count > 0)
        {
            DownloadState::OtherVersion
        } else {
            DownloadState::NotDownloaded
        };
        rows::entry(ui, group.kind, &group.title, &subtitle, selected, state)
    }

    pub(super) fn no_matches(&mut self, ui: &mut Ui, height: f32) {
        ui.vertical_centered(|ui| {
            ui.add_space(height * 0.28);
            ui.heading("No matching games");
            details::caption(ui, "Try another title or clear the current filters.");
            if theme::action(ui, "Clear filters", true).clicked() {
                self.query.clear();
                self.generation = None;
                self.kind = None;
                self.rebuild_groups();
            }
        });
    }
}

fn release_details(ui: &mut Ui, group: &GameGroup, local: &LocalIndex, chosen: &mut usize) {
    let Some(release) = group.releases.get(*chosen) else {
        return;
    };
    let state = if local.find(release).is_some() {
        DownloadState::Downloaded
    } else {
        DownloadState::NotDownloaded
    };
    details::heading(ui, &group.title, group.machine, group.kind, state);
    details::caption(ui, "Version and language");
    ui.spacing_mut().interact_size.y = theme::BUTTON_HEIGHT;
    egui::ComboBox::from_id_salt("library_release")
        .width(ui.available_width())
        .truncate()
        .selected_text(format!(
            "{}  ·  {}",
            release.language,
            details::variant(&group.title, &release.label)
        ))
        .show_ui(ui, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            for (index, option) in group.releases.iter().enumerate() {
                let status = if !option.complete {
                    "Incomplete"
                } else if local.find(option).is_some() {
                    "Downloaded"
                } else {
                    "Not downloaded"
                };
                ui.selectable_value(
                    chosen,
                    index,
                    format!(
                        "{} · {status} · {}",
                        option.language,
                        details::variant(&group.title, &option.label)
                    ),
                )
                .on_hover_text(&option.label);
            }
        })
        .response
        .on_hover_text(&release.label);
    if !release.complete {
        ui.colored_label(
            theme::AMBER,
            "This disk set is incomplete. Choose another version.",
        );
    }
    if state == DownloadState::NotDownloaded
        && let Some((index, other)) = downloaded_alternative(group, local)
        && ui
            .link(format!("Use downloaded version · {}", other.language))
            .clicked()
    {
        *chosen = index;
    }
    details::caption(
        ui,
        format!(
            "File-Hunter  /  {}",
            rows::count(release.entries.len(), "archive")
        ),
    );
    for entry in &release.entries {
        // Disk sets often differ only at the end of a long, shared filename.
        if entry.disk.is_some()
            && let Some((stem, _)) = entry.filename.rsplit_once('.')
        {
            details::filename(ui, &details::variant(&release.label, stem), &entry.filename);
        } else {
            details::filename(ui, &entry.filename, &entry.filename);
        }
    }
}

fn downloaded_alternative<'a>(
    group: &'a GameGroup,
    local: &LocalIndex,
) -> Option<(usize, &'a CatalogRelease)> {
    group
        .releases
        .iter()
        .enumerate()
        .find(|(_, r)| r.complete && local.find(r).is_some())
}

fn actions(ui: &mut Ui, local: bool, enabled: bool) -> Option<Intent> {
    if local {
        if theme::button(ui, "Play local", ui.available_width(), enabled, true)
            .on_hover_text("Verify this download and play it offline.")
            .clicked()
        {
            return Some(Intent::PlayLocal);
        }
    } else {
        let width = ui.available_width() - ui.spacing().item_spacing.x;
        if theme::button(ui, "Download & Play", width * 0.55, enabled, true)
            .on_hover_text("Save this version to Downloads, then restart the emulator with it.")
            .clicked()
        {
            return Some(Intent::Install { play: true });
        }
        if theme::button(ui, "Download only", width * 0.45, enabled, false).clicked() {
            return Some(Intent::Install { play: false });
        }
    }
    None
}
