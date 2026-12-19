//! Keep the chosen release stable across refreshes, matching all source URLs.
use super::{InstalledSet, LibraryPanel, LocalIndex, index};

impl LibraryPanel {
    pub(super) fn rebuild_groups(&mut self) {
        let previous_release = self
            .selected_group
            .and_then(|i| self.groups.get(i))
            .and_then(|group| group.releases.get(self.selected_release))
            .cloned();
        let previous = self
            .selected_group
            .and_then(|i| self.groups.get(i))
            .map(|g| (g.title.clone(), g.machine, g.kind));
        self.groups = self.catalog.as_ref().map_or_else(Vec::new, |catalog| {
            catalog.groups(&self.query, self.generation, self.kind)
        });
        self.selected_group = previous
            .and_then(|key| {
                self.groups
                    .iter()
                    .position(|g| g.title == key.0 && g.machine == key.1 && g.kind == key.2)
            })
            .or_else(|| (!self.groups.is_empty()).then_some(0));
        self.select_preferred_release();
        if let Some(previous_release) = previous_release
            && let Some(group) = self.selected_group.and_then(|i| self.groups.get(i))
            && let Some(index) = group
                .releases
                .iter()
                .position(|release| index::same_release(release, &previous_release))
        {
            self.selected_release = index;
        }
        self.refresh_downloads();
    }

    pub(super) fn sort_installed(&mut self) {
        self.installed.sort_by_key(|set| {
            (
                set.title.to_lowercase(),
                set.generation,
                set.kind,
                match set.language.as_deref() {
                    Some("English") => 0,
                    Some("Japanese") => 1,
                    None | Some("Unknown language") => 2,
                    _ => 3,
                },
                set.variant.clone(),
            )
        });
        self.local_index = LocalIndex::new(&self.installed);
        self.refresh_downloads();
    }

    fn refresh_downloads(&mut self) {
        self.group_downloads = self
            .groups
            .iter()
            .map(|group| {
                group
                    .releases
                    .iter()
                    .filter(|release| self.local_index.find(release).is_some())
                    .count()
            })
            .collect();
    }

    pub(super) fn local_release(
        &self,
        release: &msx_media_library::CatalogRelease,
    ) -> Option<InstalledSet> {
        self.local_index
            .find(release)
            .and_then(|index| self.installed.get(index))
            .cloned()
    }

    pub(super) fn clear_search(&mut self) {
        if !self.query.is_empty() {
            self.query.clear();
            self.rebuild_groups();
        }
    }

    pub(super) fn select_preferred_release(&mut self) {
        self.selected_release = self
            .selected_group
            .and_then(|i| self.groups.get(i))
            .and_then(|group| {
                group.preferred_release().and_then(|preferred| {
                    group
                        .releases
                        .iter()
                        .position(|release| release == preferred)
                })
            })
            .unwrap_or(0);
    }
}
