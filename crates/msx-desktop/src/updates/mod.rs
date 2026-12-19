//! GitHub stable releases. Checking never interrupts play or exits the emulator.
//! Installers may launch only after an accepted, successfully saved shutdown.
mod endpoint;
mod installer;
mod network;
mod panel;
mod release;
mod settings;
#[cfg(test)]
mod tests;

use installer::{Installer, Transfer};
use release::{Platform, Release};
use settings::Store;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering},
    thread::{self, JoinHandle},
};

enum Completion {
    Checked(Option<Release>),
    Downloaded(Installer),
}

type Outcome = Result<Completion, &'static str>;

#[derive(PartialEq)]
enum Install {
    Idle,
    Requested,
    Saving { automatic: bool },
}

pub(crate) struct UpdateCenter {
    workspace: PathBuf,
    periodic_checks: bool,
    managed: bool,
    platform: Option<Platform>,
    store: Option<Store>,
    worker: Option<JoinHandle<Outcome>>,
    transfer: Arc<Transfer>,
    release: Option<Release>,
    installer: Option<Installer>,
    install: Install,
    status: &'static str,
}

impl UpdateCenter {
    pub fn new(workspace: &Path, startup_checks: bool) -> Self {
        let disabled = std::env::var_os("MSX_STUDIO_DISABLE_UPDATE_CHECK").is_some();
        let platform = (!disabled).then(Platform::current).flatten();
        let mut center = Self {
            workspace: workspace.to_owned(),
            periodic_checks: startup_checks && platform.is_some(),
            managed: installer::is_installed(),
            platform,
            store: Store::open(workspace).ok(),
            worker: None,
            transfer: Arc::default(),
            release: None,
            installer: None,
            install: Install::Idle,
            status: if disabled {
                "Update checks are disabled for this session."
            } else if platform.is_none() {
                "Automatic installers are unavailable for this system."
            } else {
                "Stable releases from GitHub"
            },
        };
        if center.periodic_checks && center.store.as_ref().is_some_and(|s| s.settings.automatic) {
            center.check(true);
        }
        center
    }

    fn check(&mut self, automatic: bool) {
        let Some(platform) = self.platform else {
            return;
        };
        let mut settings_saved = false;
        if let Some(store) = &mut self.store {
            let mut settings = store.settings;
            settings.last_attempt = settings::now();
            settings_saved = store.save(settings).is_ok();
            if !settings_saved {
                self.store = None;
            }
        }
        // A second running instance may have disabled checks. Don't overwrite
        // the newer settings or start an automatic request if the write lost.
        if !automatic || settings_saved {
            self.spawn("Checking GitHub…", move || {
                network::check(platform).map(Completion::Checked)
            });
        }
    }

    fn download(&mut self) {
        let Some(release) = self.release.clone() else {
            return;
        };
        self.transfer = Arc::default();
        let transfer = Arc::clone(&self.transfer);
        self.spawn("Downloading installer…", move || {
            network::download(release, &transfer).map(Completion::Downloaded)
        });
    }

    fn spawn(&mut self, status: &'static str, job: impl FnOnce() -> Outcome + Send + 'static) {
        match thread::Builder::new().name("msx-update".into()).spawn(job) {
            Ok(worker) => {
                self.status = status;
                self.worker = Some(worker);
            }
            Err(_) => self.status = "Cannot start the update worker.",
        }
    }

    pub fn poll(&mut self) {
        if let Some(worker) = self.worker.take_if(|worker| worker.is_finished()) {
            let outcome = worker.join().unwrap_or(Err("Update worker stopped."));
            let start_download = matches!(outcome, Ok(Completion::Checked(Some(_))))
                && self
                    .store
                    .as_ref()
                    .is_some_and(|s| s.settings.background_download());
            self.status = match outcome {
                Ok(Completion::Checked(release)) => {
                    self.release = release;
                    if self.available() {
                        "Update available"
                    } else {
                        "You're up to date."
                    }
                }
                Ok(Completion::Downloaded(_))
                    if self.transfer.cancelled.load(Ordering::Relaxed) =>
                {
                    "Download cancelled."
                }
                Ok(Completion::Downloaded(installer)) => {
                    self.installer = Some(installer);
                    "Ready to install. SHA-256 verified against the GitHub release."
                }
                Err(error) => error,
            };
            if start_download {
                self.download();
            }
        }
        if self.periodic_checks
            && self.worker.is_none()
            && self.release.is_none()
            && self
                .store
                .as_ref()
                .is_some_and(|s| s.settings.due(settings::now()))
        {
            self.check(true);
        }
    }

    pub fn available(&self) -> bool {
        self.release.is_some()
    }

    pub fn take_quit_request(&mut self) -> bool {
        if self.install == Install::Requested && self.installer.is_some() {
            self.install = Install::Saving { automatic: false };
            return true;
        }
        false
    }

    pub fn prepare_shutdown(&mut self, discard: bool) {
        if discard {
            self.cancel_install();
        } else if self.install == Install::Idle && self.installer.is_some() && self.auto_install() {
            self.install = Install::Saving { automatic: true };
        }
    }

    fn auto_install(&self) -> bool {
        self.managed
            && self
                .store
                .as_ref()
                .is_some_and(|s| s.settings.background_download() && s.settings.install_on_exit)
    }

    pub fn cancel_install(&mut self) {
        if self.install != Install::Idle {
            self.install = Install::Idle;
            self.status = "Update paused. Resolve save errors before installing.";
        }
    }

    fn settings_current(&self) -> bool {
        self.store.as_ref().is_some_and(|s| {
            Store::open(&self.workspace).is_ok_and(|saved| saved.settings == s.settings)
        })
    }

    pub fn launch_after_save(&mut self) {
        let Install::Saving { automatic } = self.install else {
            return;
        };
        self.install = Install::Idle;
        // Another instance may have opted out while this game was running.
        if automatic && (!self.auto_install() || !self.settings_current()) {
            return;
        }
        if let Some(installer) = self.installer.take()
            && let Err(error) = installer.launch(&self.workspace, automatic)
        {
            rfd::MessageDialog::new()
                .set_title("MSX Studio update")
                .set_level(rfd::MessageLevel::Error)
                .set_description(error)
                .show();
        }
    }
}

impl Drop for UpdateCenter {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            self.transfer.cancelled.store(true, Ordering::Relaxed);
            let _ = worker.join();
        }
    }
}
