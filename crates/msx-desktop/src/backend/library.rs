//! Cancellable host work. No HTTP, archive or filesystem work runs on egui's
//! thread, and a completed installation never borrows the emulated machine.
use msx_media_library::{
    CancellationToken, CatalogLoadMode, CatalogRelease, CatalogSnapshot, ErrorKind, InstallContext,
    InstalledScan, InstalledSet, LibraryClient, LibraryError, NetworkProgress, Result,
    install_project, load_catalog, prepare_install, scan_installed_with_cancel, verify_installed,
};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, mpsc},
    thread::{self, JoinHandle},
    time::SystemTime,
};

const MAX_RELEASE_DOWNLOAD_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobKind {
    Scan,
    Verify,
    Catalog,
    Install,
}

pub enum LibraryTask {
    Scan,
    Verify(InstalledSet),
    Catalog,
    RefreshCatalog,
    Install(CatalogRelease),
}

pub enum LibraryOutput {
    InstalledList(InstalledScan),
    Verified(InstalledSet),
    Catalog(CatalogSnapshot),
    Installed(InstalledSet),
}

#[derive(Clone, Debug)]
pub struct LibraryProgress {
    pub message: String,
    pub fraction: Option<f32>,
}

struct RunningJob {
    kind: JobKind,
    cancel: CancellationToken,
    progress: mpsc::Receiver<LibraryProgress>,
    result: mpsc::Receiver<Result<LibraryOutput>>,
    handle: JoinHandle<()>,
}

/// One active operation. The client retains its request pacing between jobs;
/// its mutex is accessed only by host workers, never by rendering or audio.
pub struct LibraryJobs {
    workspace: PathBuf,
    client: Arc<Mutex<Option<LibraryClient>>>,
    running: Option<RunningJob>,
    progress: Option<LibraryProgress>,
}

impl LibraryJobs {
    pub fn new(workspace: PathBuf) -> Self {
        Self {
            workspace,
            client: Arc::new(Mutex::new(None)),
            running: None,
            progress: None,
        }
    }

    pub fn kind(&self) -> Option<JobKind> {
        self.running.as_ref().map(|job| job.kind)
    }

    pub fn progress(&self) -> Option<&LibraryProgress> {
        self.progress.as_ref()
    }

    pub fn is_busy(&self) -> bool {
        self.running.is_some()
    }

    pub fn start(&mut self, task: LibraryTask) -> Result<()> {
        if self.is_busy() {
            return Err(LibraryError::new(
                ErrorKind::Io,
                "A library operation is already running",
            ));
        }
        let kind = match &task {
            LibraryTask::Scan => JobKind::Scan,
            LibraryTask::Verify(_) => JobKind::Verify,
            LibraryTask::Catalog | LibraryTask::RefreshCatalog => JobKind::Catalog,
            LibraryTask::Install(_) => JobKind::Install,
        };
        let cancel = CancellationToken::new();
        let task_cancel = cancel.clone();
        let workspace = self.workspace.clone();
        let client = Arc::clone(&self.client);
        let (progress_tx, progress) = mpsc::sync_channel(8);
        let (result_tx, result) = mpsc::sync_channel(1);
        let handle = thread::Builder::new()
            .name("msx-media-library".into())
            .spawn(move || {
                let output = execute(task, workspace, client, task_cancel, progress_tx);
                let _ = result_tx.send(output);
            })
            .map_err(|error| LibraryError::io("Start library worker", error))?;
        self.progress = Some(LibraryProgress {
            message: match kind {
                JobKind::Scan => "Checking installed games…",
                JobKind::Verify => "Verifying your selected media…",
                JobKind::Catalog => "Checking the saved catalog…",
                JobKind::Install => "Preparing your selected release…",
            }
            .into(),
            fraction: None,
        });
        self.running = Some(RunningJob {
            kind,
            cancel,
            progress,
            result,
            handle,
        });
        Ok(())
    }

    pub fn cancel(&self) {
        if let Some(job) = &self.running {
            job.cancel.cancel();
        }
    }

    pub fn poll(&mut self) -> Option<Result<LibraryOutput>> {
        let job = self.running.as_ref()?;
        while let Ok(progress) = job.progress.try_recv() {
            self.progress = Some(progress);
        }
        if !job.handle.is_finished() {
            return None;
        }
        let job = self.running.take()?;
        self.progress = None;
        if job.handle.join().is_err() {
            return Some(Err(LibraryError::new(
                ErrorKind::Io,
                "The library worker stopped unexpectedly. Your running media were kept.",
            )));
        }
        Some(job.result.try_recv().unwrap_or_else(|_| {
            Err(LibraryError::new(
                ErrorKind::Io,
                "The library worker stopped without a result",
            ))
        }))
    }
}

impl Drop for LibraryJobs {
    fn drop(&mut self) {
        if let Some(job) = self.running.take() {
            job.cancel.cancel();
            // Normal window closure waits through poll(). A process teardown
            // also joins so staged files cannot outlive their owned workspace.
            let _ = job.handle.join();
        }
    }
}

fn execute(
    task: LibraryTask,
    workspace: PathBuf,
    client: Arc<Mutex<Option<LibraryClient>>>,
    cancel: CancellationToken,
    progress: mpsc::SyncSender<LibraryProgress>,
) -> Result<LibraryOutput> {
    cancel.check()?;
    let release = match task {
        LibraryTask::Scan => {
            return scan_installed_with_cancel(&workspace, &cancel)
                .map(LibraryOutput::InstalledList);
        }
        LibraryTask::Verify(set) => {
            return verify_installed(&workspace, &set, &cancel).map(LibraryOutput::Verified);
        }
        LibraryTask::Catalog => {
            return catalog_job(
                &workspace,
                CatalogLoadMode::UseCache,
                &client,
                &cancel,
                &progress,
            );
        }
        LibraryTask::RefreshCatalog => {
            return catalog_job(
                &workspace,
                CatalogLoadMode::Refresh,
                &client,
                &cancel,
                &progress,
            );
        }
        LibraryTask::Install(release) => release,
    };
    let mut client = client.lock().map_err(|_| {
        LibraryError::new(
            ErrorKind::Io,
            "The network worker failed. Restart the application to retry.",
        )
    })?;
    if client.is_none() {
        *client = Some(LibraryClient::new()?);
    }
    let client = client.as_mut().ok_or_else(|| {
        LibraryError::new(ErrorKind::Network, "The library connection is unavailable")
    })?;
    if !release.complete
        || release.entries.is_empty()
        || release.entries.len() > msx_media_library::archive::MAX_RELEASE_DOWNLOADS
    {
        return Err(LibraryError::new(
            ErrorKind::InvalidMedia,
            "This release does not contain a complete supported disk set. Choose another version.",
        ));
    }
    let first = &release.entries[0];
    if release
        .entries
        .iter()
        .any(|entry| entry.source != first.source)
    {
        return Err(LibraryError::new(
            ErrorKind::InvalidSource,
            "A release mixes catalog sources",
        ));
    }
    let context = InstallContext {
        generation: first.source.machine,
        kind: first.source.kind,
        title: first.title.clone(),
        language: Some(release.language.to_string()),
        variant: Some(release.label.clone()),
    };
    let mut archives = Vec::with_capacity(release.entries.len());
    let mut total_bytes = 0usize;
    for (index, entry) in release.entries.iter().enumerate() {
        cancel.check()?;
        let archive = client.download(entry, &cancel, |update| {
            let _ = progress.try_send(network_progress(update, index, release.entries.len()));
        })?;
        total_bytes = total_bytes.saturating_add(archive.bytes.len());
        if total_bytes > MAX_RELEASE_DOWNLOAD_BYTES {
            return Err(LibraryError::new(
                ErrorKind::LimitExceeded,
                "The selected release exceeds the 64 MiB download budget",
            ));
        }
        archives.push(archive);
    }
    let _ = progress.try_send(LibraryProgress {
        message: "Validating and extracting media…".into(),
        fraction: None,
    });
    let prepared = prepare_install(context, &archives, &cancel)?;
    drop(archives);
    let _ = progress.try_send(LibraryProgress {
        message: "Organizing your local library…".into(),
        fraction: None,
    });
    install_project(&workspace, &prepared, &cancel).map(LibraryOutput::Installed)
}

fn catalog_job(
    workspace: &std::path::Path,
    mode: CatalogLoadMode,
    client: &Mutex<Option<LibraryClient>>,
    cancel: &CancellationToken,
    progress: &mpsc::SyncSender<LibraryProgress>,
) -> Result<LibraryOutput> {
    load_catalog(workspace, mode, SystemTime::now(), cancel, || {
        // The cache decides whether a connection is necessary. A local hit
        // must not even construct the HTTP/TLS client.
        let mut client = client.lock().map_err(|_| {
            LibraryError::new(ErrorKind::Io, "The library connection is unavailable")
        })?;
        if client.is_none() {
            *client = Some(LibraryClient::new()?);
        }
        client
            .as_mut()
            .ok_or_else(|| {
                LibraryError::new(ErrorKind::Network, "The library connection is unavailable")
            })?
            .fetch_catalog(cancel, |update| {
                let _ = progress.try_send(network_progress(update, 0, 1));
            })
    })
    .map(LibraryOutput::Catalog)
}

fn network_progress(update: NetworkProgress, index: usize, count: usize) -> LibraryProgress {
    use msx_media_library::NetworkPhase;
    let bytes = update
        .total
        .filter(|total| *total > 0)
        .map(|total| (update.received as f32 / total as f32).clamp(0.0, 1.0));
    let (message, fraction) = match update.phase {
        NetworkPhase::Catalog => (
            format!(
                "Reading catalog {} / {}",
                (update.completed + 1).min(update.total_items),
                update.total_items
            ),
            Some(
                (update.completed as f32 + bytes.unwrap_or(0.0)) / update.total_items.max(1) as f32,
            ),
        ),
        NetworkPhase::Download => (
            format!(
                "{} / {} · {} · {:.0} KiB",
                index + 1,
                count,
                update.filename,
                update.received as f64 / 1024.0
            ),
            bytes.map(|part| (index as f32 + part) / count.max(1) as f32),
        ),
    };
    LibraryProgress { message, fraction }
}

#[cfg(test)]
mod tests {
    use super::*;
    use msx_media_library::{
        Catalog, CatalogEntry, CatalogOrigin, CatalogSource, DownloadedArchive, MachineGeneration,
        MediaKind,
    };
    use std::{
        fs,
        time::{Duration, Instant},
    };

    mod scratch {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/support/temp_workspace.rs"
        ));
    }

    fn installed(workspace: &std::path::Path) -> InstalledSet {
        let source = CatalogSource::new(MachineGeneration::Msx2, MediaKind::Disk);
        let name = "Authored test disk (en).dsk";
        let bytes = vec![0; 737280];
        let context = InstallContext {
            generation: source.machine,
            kind: source.kind,
            title: "Authored test disk".into(),
            language: Some("English".into()),
            variant: None,
        };
        let token = CancellationToken::new();
        let prepared = prepare_install(
            context,
            &[DownloadedArchive {
                filename: name.into(),
                source_url: source.download_url(name).unwrap(),
                bytes,
            }],
            &token,
        )
        .unwrap();
        install_project(workspace, &prepared, &token).unwrap()
    }

    fn done(jobs: &mut LibraryJobs) -> Result<LibraryOutput> {
        done_with_timeout(jobs, Duration::from_secs(4))
    }

    fn done_with_timeout(jobs: &mut LibraryJobs, timeout: Duration) -> Result<LibraryOutput> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(result) = jobs.poll() {
                return result;
            }
            assert!(
                Instant::now() < deadline,
                "library host work did not finish"
            );
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn offline_scan_and_verify_use_host_jobs_without_initializing_a_network_client() {
        let scratch = scratch::TempWorkspace::new("library-jobs");
        let set = installed(scratch.path());
        let mut jobs = LibraryJobs::new(scratch.path().to_owned());
        jobs.start(LibraryTask::Scan).unwrap();
        let LibraryOutput::InstalledList(scan) = done(&mut jobs).unwrap() else {
            panic!("scan result expected")
        };
        assert_eq!(scan.sets.len(), 1);
        assert!(scan.warnings.is_empty());
        jobs.start(LibraryTask::Verify(set.clone())).unwrap();
        let LibraryOutput::Verified(verified) = done(&mut jobs).unwrap() else {
            panic!("verification result expected")
        };
        assert_eq!(verified.paths, set.paths);
        assert!(!jobs.is_busy());
        assert!(
            jobs.client.lock().unwrap().is_none(),
            "offline Play must not initialize HTTP/TLS"
        );
        assert_eq!(fs::read(&set.paths[0]).unwrap(), vec![0; 737280]);
    }

    #[test]
    fn saved_catalog_survives_worker_restarts_without_initializing_http() {
        let scratch = scratch::TempWorkspace::new("library-cached-jobs");
        let catalog = Catalog {
            entries: vec![
                CatalogEntry::from_filename(
                    CatalogSource::new(MachineGeneration::Msx2, MediaKind::Rom),
                    "Authored cache game (en).zip",
                )
                .unwrap(),
            ],
        };
        let seeded = load_catalog(
            scratch.path(),
            CatalogLoadMode::UseCache,
            SystemTime::now(),
            &CancellationToken::new(),
            || Ok(catalog.clone()),
        )
        .unwrap();
        assert_eq!(seeded.origin, CatalogOrigin::Network);
        for _ in 0..2 {
            let mut jobs = LibraryJobs::new(scratch.path().to_owned());
            jobs.start(LibraryTask::Catalog).unwrap();
            let LibraryOutput::Catalog(saved) = done(&mut jobs).unwrap() else {
                panic!("catalog result expected")
            };
            assert_eq!(saved.origin, CatalogOrigin::Cache);
            assert_eq!(saved.catalog, catalog);
            assert_eq!(saved.fetched_at_unix_secs, seeded.fetched_at_unix_secs);
            assert!(jobs.client.lock().unwrap().is_none());
        }
    }

    #[test]
    #[ignore = "opt-in six-source HTTPS catalog fetch, persistent cache and fresh-worker offline reuse"]
    fn live_catalog_is_saved_then_reused_by_a_new_worker_without_http() {
        let scratch = scratch::TempWorkspace::new("library-live-cache");
        let mut online = LibraryJobs::new(scratch.path().to_owned());
        online.start(LibraryTask::Catalog).unwrap();
        let LibraryOutput::Catalog(fetched) =
            done_with_timeout(&mut online, Duration::from_secs(180)).unwrap()
        else {
            panic!("catalog result expected")
        };
        assert_eq!(fetched.origin, CatalogOrigin::Network);
        assert!(fetched.warning.is_none(), "{:?}", fetched.warning);
        assert!(!fetched.catalog.entries.is_empty());
        let path = scratch.join(msx_media_library::catalog_cache::CATALOG_CACHE_RELATIVE_PATH);
        let saved = fs::read(&path).unwrap();
        drop(online);
        let mut restarted = LibraryJobs::new(scratch.path().to_owned());
        restarted.start(LibraryTask::Catalog).unwrap();
        let LibraryOutput::Catalog(cached) =
            done_with_timeout(&mut restarted, Duration::from_secs(30)).unwrap()
        else {
            panic!("catalog result expected")
        };
        assert_eq!(cached.origin, CatalogOrigin::Cache);
        assert_eq!(cached.catalog, fetched.catalog);
        assert_eq!(cached.fetched_at_unix_secs, fetched.fetched_at_unix_secs);
        assert!(restarted.client.lock().unwrap().is_none());
        assert_eq!(fs::read(path).unwrap(), saved);
        eprintln!(
            "Live catalog: {} entries persisted in {} bytes; fresh worker opened no HTTP client",
            cached.catalog.entries.len(),
            saved.len()
        );
    }

    #[test]
    fn stale_media_fails_in_the_worker_and_remains_available_for_repair() {
        let scratch = scratch::TempWorkspace::new("library-stale-media");
        let set = installed(scratch.path());
        let mut changed = vec![0; 737280];
        changed[123] = 0x5a;
        fs::write(&set.paths[0], &changed).unwrap();
        let mut jobs = LibraryJobs::new(scratch.path().to_owned());
        jobs.start(LibraryTask::Verify(set.clone())).unwrap();
        let result = done(&mut jobs);
        assert!(
            result.is_err(),
            "cached metadata must not authorize changed media"
        );
        assert_eq!(fs::read(&set.paths[0]).unwrap(), changed);
        assert!(set.manifest.is_file());
        assert!(!jobs.is_busy());
        assert!(jobs.client.lock().unwrap().is_none());
    }
}
