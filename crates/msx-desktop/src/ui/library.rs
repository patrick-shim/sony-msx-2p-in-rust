//! Searchable collection picker. Host jobs own all HTTP/archive/filesystem work;
//! this panel sends an explicit play intent only after a complete installation.
use super::{app::StudioApp, theme};
use crate::backend::library::{JobKind, LibraryJobs, LibraryOutput, LibraryTask};
use egui::Context;
use msx_media_library::{Catalog, GameGroup, InstalledSet, MachineGeneration, MediaKind};
use msx_session::{Command, CommandId};
use std::{path::PathBuf, sync::Arc};

pub(super) mod art;
mod browse;
mod details;
mod filters;
mod index;
mod installed;
mod jobs;
mod rows;
mod selection;
mod status;
#[cfg(test)]
mod tests;
mod window;

use index::LocalIndex;
use status::{CatalogInfo, DownloadState};

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum LibraryTab {
    #[default]
    Browse,
    Installed,
}

pub(super) struct LibraryPanel {
    pub visible: bool,
    pub close_requested: bool,
    jobs: LibraryJobs,
    tab: LibraryTab,
    query: String,
    generation: Option<MachineGeneration>,
    kind: Option<MediaKind>,
    catalog: Option<Arc<Catalog>>,
    catalog_info: Option<CatalogInfo>,
    local_index: LocalIndex,
    group_downloads: Vec<usize>,
    groups: Vec<GameGroup>,
    selected_group: Option<usize>,
    selected_release: usize,
    installed: Vec<InstalledSet>,
    selected_installed: Option<PathBuf>,
    selected_image: usize,
    scan_then_catalog: bool,
    play_when_ready: bool,
    launch_cancelled: bool,
    pending_play: Option<CommandId>,
    message: Option<String>,
    error: Option<String>,
    warnings: Vec<String>,
}

impl LibraryPanel {
    #[cfg(test)]
    pub(super) fn set_review_catalog(&mut self, catalog: Catalog) {
        self.catalog_info = Some(CatalogInfo {
            fetched_at: unix_now(),
            origin: msx_media_library::CatalogOrigin::Cache,
            warning: None,
            retained_current: false,
        });
        self.catalog = Some(Arc::new(catalog));
        self.visible = true;
        self.rebuild_groups();
    }
    #[cfg(test)]
    pub(super) fn set_review_catalog_snapshot(
        &mut self,
        snapshot: msx_media_library::CatalogSnapshot,
    ) {
        self.visible = true;
        self.accept_result(Ok(LibraryOutput::Catalog(snapshot)));
    }
    #[cfg(test)]
    pub(super) fn set_review_downloads(&mut self, sets: Vec<InstalledSet>) {
        self.installed = sets;
        self.sort_installed();
    }
    pub fn new(workspace: PathBuf) -> Self {
        Self {
            visible: false,
            close_requested: false,
            jobs: LibraryJobs::new(workspace),
            tab: LibraryTab::Browse,
            query: String::new(),
            generation: None,
            kind: None,
            catalog: None,
            catalog_info: None,
            local_index: LocalIndex::default(),
            group_downloads: Vec::new(),
            groups: Vec::new(),
            selected_group: None,
            selected_release: 0,
            installed: Vec::new(),
            selected_installed: None,
            selected_image: 0,
            scan_then_catalog: false,
            play_when_ready: false,
            launch_cancelled: false,
            pending_play: None,
            message: None,
            error: None,
            warnings: Vec::new(),
        }
    }

    /// Never infer a download from a filename. Personal media can use the same name.
    pub(super) fn downloaded_title(&self, path: &std::path::Path) -> Option<&str> {
        self.local_index
            .find_path(path)
            .and_then(|index| self.installed.get(index))
            .map(|set| set.title.as_str())
    }

    pub fn open(&mut self) {
        self.visible = true;
        if !self.is_busy() {
            self.scan_then_catalog = self.tab == LibraryTab::Browse;
            self.start(LibraryTask::Scan);
        } else if self.tab == LibraryTab::Browse && self.jobs.kind() != Some(JobKind::Catalog) {
            self.scan_then_catalog = true;
        }
    }

    pub fn is_busy(&self) -> bool {
        self.jobs.is_busy() || self.pending_play.is_some()
    }
    pub fn launch_pending(&self) -> bool {
        self.pending_play.is_some()
    }
    pub fn status(&self) -> &str {
        self.jobs
            .progress()
            .map(|p| p.message.as_str())
            .or(self.message.as_deref())
            .unwrap_or("Browse or play installed games")
    }

    pub fn cancel(&mut self) {
        self.launch_cancelled = true;
        self.scan_then_catalog = false;
        self.jobs.cancel();
    }

    fn start(&mut self, task: LibraryTask) {
        match self.jobs.start(task) {
            Ok(()) => {
                self.error = None;
                self.message = None;
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    #[cfg(test)]
    pub(super) fn set_review_installed(&mut self, sets: Vec<InstalledSet>) {
        self.installed = sets;
        self.sort_installed();
        self.visible = true;
        self.tab = LibraryTab::Installed;
    }
}

impl StudioApp {
    pub(super) fn open_library(&mut self) {
        self.prefs.keyboard_capture = false;
        self.release_input();
        self.library.open();
    }

    pub(super) fn poll_library(&mut self) {
        let terminal = self
            .session
            .as_ref()
            .filter(|session| session.is_finished())
            .map(|session| session.snapshot());
        let snapshot = terminal.as_deref().or(self.snapshot.as_deref());
        self.library
            .observe_play(snapshot, terminal.is_some() || self.session.is_none());
        if let Some(set) = self.library.poll() {
            self.play_library_set(set);
        }
        if self.library.close_requested && !self.library.is_busy() {
            self.library.close_requested = false;
            self.begin_close();
        }
    }

    pub(super) fn library_window(&mut self, ctx: &Context) {
        if let Some(set) = self.library.show(ctx) {
            self.library.verify_for_play(set);
        }
    }

    fn play_library_set(&mut self, set: InstalledSet) {
        if self.closing
            || self.confirmation.is_some()
            || self.disk_queue_editor.is_some()
            || self.dialog_operation_pending()
            || self
                .snapshot
                .as_ref()
                .is_some_and(|s| s.pending_cartridge_choice.is_some())
        {
            self.library.error =
                Some("Installed safely. Finish the current dialog, then choose Play.".into());
            self.library.visible = true;
            return;
        }
        let command = match set.kind {
            MediaKind::Rom if set.paths.len() == 1 => {
                self.mapper[0] = None;
                Command::PlayCartridgeAuto {
                    path: set.paths[0].clone(),
                }
            }
            MediaKind::Rom => {
                self.library.error = Some("Choose one ROM image to play.".into());
                return;
            }
            MediaKind::Disk if !set.paths.is_empty() => Command::BootDiskQueue { paths: set.paths },
            MediaKind::Disk => {
                self.library.error = Some("This installed disk set is empty.".into());
                return;
            }
        };
        self.prefs.keyboard_capture = false;
        self.release_input();
        let result = self.send_tracked(command);
        self.library.begin_play(result);
    }
}
