//! Asynchronous catalog, installation and launch transitions.
use super::{
    Arc, CatalogInfo, CommandId, InstalledSet, JobKind, LibraryOutput, LibraryPanel, LibraryTab,
    LibraryTask, MediaKind,
};
use msx_session::Snapshot;
impl LibraryPanel {
    pub(super) fn request_catalog(&mut self) {
        if self.jobs.kind() != Some(JobKind::Catalog) {
            self.scan_then_catalog = true;
            self.finish_catalog_request();
        }
    }
    pub(super) fn finish_catalog_request(&mut self) {
        if self.scan_then_catalog
            && !self.is_busy()
            && self.visible
            && !self.close_requested
            && self.tab == LibraryTab::Browse
        {
            self.scan_then_catalog = false;
            self.start(LibraryTask::Catalog);
        }
    }

    pub(super) fn play_cached(&mut self, set: InstalledSet) {
        if set.kind == MediaKind::Rom && set.paths.len() > 1 {
            self.tab = LibraryTab::Installed;
            self.selected_installed = Some(set.directory);
            self.clear_search();
            self.selected_image = 0;
            self.message = Some("Select the downloaded ROM image you want to play.".into());
        } else {
            self.verify_for_play(set);
        }
    }

    /// Called on the render thread, but only polls nonblocking channels/joins
    /// workers that have already finished. Returns one requested play action.
    pub(super) fn poll(&mut self) -> Option<InstalledSet> {
        let Some(result) = self.jobs.poll() else {
            self.finish_catalog_request();
            return None;
        };
        self.accept_result(result)
    }

    pub(super) fn accept_result(
        &mut self,
        result: msx_media_library::Result<LibraryOutput>,
    ) -> Option<InstalledSet> {
        match result {
            Ok(LibraryOutput::InstalledList(scan)) => {
                self.installed = scan.sets;
                self.sort_installed();
                self.warnings = scan.warnings;
            }
            Ok(LibraryOutput::Catalog(snapshot)) => {
                if snapshot.origin == msx_media_library::CatalogOrigin::Cache
                    && self.catalog.is_some()
                    && self
                        .catalog_info
                        .as_ref()
                        .is_some_and(|current| current.fetched_at > snapshot.fetched_at_unix_secs)
                {
                    self.message = Some(
                        "Keeping the newer catalog from this session. The saved catalog is older."
                            .into(),
                    );
                    self.finish_catalog_request();
                    return None;
                }
                let mut info = CatalogInfo::from(&snapshot);
                self.message = None;
                if snapshot.origin == msx_media_library::CatalogOrigin::StaleCache
                    && self.catalog.is_some()
                {
                    if let Some(current) = &self.catalog_info {
                        info.fetched_at = current.fetched_at;
                    }
                    info.retained_current = true;
                } else {
                    self.catalog = Some(Arc::new(snapshot.catalog));
                    self.rebuild_groups();
                }
                self.catalog_info = Some(info);
            }
            Ok(LibraryOutput::Installed(set)) => {
                self.selected_installed = Some(set.directory.clone());
                self.selected_image = 0;
                self.installed
                    .retain(|existing| existing.directory != set.directory);
                self.installed.push(set.clone());
                self.sort_installed();
                self.tab = LibraryTab::Installed;
                self.clear_search();
                self.message = Some(
                    if set.reused {
                        "Verified the existing download."
                    } else {
                        "Download complete. Your game is ready to play offline."
                    }
                    .into(),
                );
                let play = self.play_when_ready && !self.launch_cancelled && !self.close_requested;
                self.play_when_ready = false;
                if play && (set.kind == MediaKind::Disk || set.paths.len() == 1) {
                    self.start(LibraryTask::Verify(set));
                } else if play {
                    self.message = Some(
                        "Installed multiple ROM images. Select an image below, then Play.".into(),
                    );
                }
            }
            Ok(LibraryOutput::Verified(set)) => {
                if !self.launch_cancelled && !self.close_requested {
                    return Some(set);
                }
            }
            Err(error) => {
                self.scan_then_catalog = false;
                self.play_when_ready = false;
                if error.is_cancelled() {
                    self.message = Some(
                        "Cancelled. The running machine and installed media were kept.".into(),
                    );
                } else {
                    self.error = Some(error.to_string());
                }
            }
        }
        self.finish_catalog_request();
        None
    }

    pub(super) fn observe_play(&mut self, snapshot: Option<&Snapshot>, finished: bool) {
        let Some(id) = self.pending_play else {
            return;
        };
        if let Some(result) = snapshot.and_then(|snapshot| {
            snapshot
                .command_results
                .iter()
                .find(|result| result.id == id)
        }) {
            self.pending_play = None;
            match &result.result {
                Ok(()) => {
                    self.message = Some("Game media accepted by the emulator.".into());
                    self.visible = false;
                }
                Err(error) => {
                    self.error = Some(error.clone());
                    self.visible = true;
                }
            }
        } else if finished {
            self.pending_play = None;
            self.error = Some(
                "The emulator stopped before confirming the load. Your installed files are safe."
                    .into(),
            );
        }
    }

    pub(super) fn begin_play(&mut self, result: Result<CommandId, String>) {
        self.scan_then_catalog = false;
        match result {
            Ok(id) => {
                self.pending_play = Some(id);
                self.message = Some("Starting the selected game…".into());
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    pub(super) fn install_selected(&mut self, play: bool) {
        if self.is_busy() {
            return;
        }
        let release = self
            .selected_group
            .and_then(|i| self.groups.get(i))
            .and_then(|group| group.releases.get(self.selected_release))
            .cloned();
        if let Some(release) = release.filter(|release| release.complete) {
            self.play_when_ready = play;
            self.launch_cancelled = false;
            self.start(LibraryTask::Install(release));
        }
    }

    pub(super) fn verify_for_play(&mut self, set: InstalledSet) {
        if !self.is_busy() && !self.close_requested {
            self.scan_then_catalog = false;
            self.launch_cancelled = false;
            self.start(LibraryTask::Verify(set));
        }
    }
}
