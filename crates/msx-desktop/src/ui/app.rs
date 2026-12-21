//! Host coordination only. Machine state stays on the session worker.
mod commands;
mod input;
mod media;
mod presentation;
mod shutdown;
mod snapshot;

use super::theme;
use crate::{
    backend::{AudioOutput, GamepadInput, KeyEdge, KeyboardMapper, merge_joysticks},
    preferences::{Preferences, PreferencesStore},
};
use egui::{Context, Key, TextureHandle};
use msx_session::{Command, FddMode, SessionConfig, SessionHandle, Snapshot};
use sony_msx::{devices::cartridge::MapperKind, peripherals::JoystickState};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

pub(super) enum Confirmation {
    Reset,
    ResetWithControl,
    PowerOff,
    EjectDisk,
    EjectCartridge(u8),
}

/// Owns host resources and presentation state. Only SessionHandle can communicate
/// with the machine; neither a widget nor an audio callback can borrow it.
pub(super) struct StudioApp {
    pub workspace: PathBuf,
    pub renderer_name: String,
    pub cpu_output: Option<([usize; 2], bool)>,
    pub gpu_format: Option<wgpu::TextureFormat>,
    pub updates: crate::updates::UpdateCenter,
    pub prefs: Preferences,
    pub store: Option<PreferencesStore>,
    pub session: Option<SessionHandle>,
    pub audio: Option<AudioOutput>,
    pub audio_error: Option<String>,
    pub keyboard: KeyboardMapper,
    pub gamepads: GamepadInput,
    pub sent_pads: [JoystickState; 2],
    pub snapshot: Option<Arc<Snapshot>>,
    pub texture: Option<TextureHandle>,
    pub completed_frame: Option<Arc<msx_session::VideoFrame>>,
    pub texture_frame: Option<Arc<msx_session::VideoFrame>>,
    pub texture_scale: [usize; 2],
    pub texture_linear: bool,
    pub notice: Option<String>,
    pub settings_error: Option<String>,
    pub seen_error: Option<String>,
    pub confirmation: Option<Confirmation>,
    pub confirmation_transaction: super::dialogs::DialogTransaction,
    pub closing: bool,
    pub close_failed: bool,
    pub close_sent_at: u64,
    pub allow_close: bool,
    pub focused: bool,
    pub auto_paused: bool,
    pub routed_keyboard: bool,
    pub typing_requested: bool,
    pub audio_paused: bool,
    pub fullscreen: bool,
    pub mapper: [Option<MapperKind>; 2],
    pub choice_profile: Option<MapperKind>,
    pub choice_transaction: super::dialogs::DialogTransaction,
    pub command_text: String,
    pub speed: u16,
    pub started: Instant,
    pub smoke_seconds: Option<u64>,
    pub tools_open: bool,
    pub tools_tab: super::controls::ToolTab,
    pub read_pulse: super::activity::ActivityPulse,
    pub write_pulse: super::activity::ActivityPulse,
    pub ram_selection: usize,
    pub disk_queue_editor: Option<Vec<PathBuf>>,
    pub disk_queue_transaction: super::dialogs::DialogTransaction,
    pub disk_shortcut_held: bool,
    pub library: super::library::LibraryPanel,
    pub session_tools: super::session_controls::SessionTools,
    pub hd: super::hd::HdPanel,
}

impl StudioApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        workspace: PathBuf,
        smoke_seconds: Option<u64>,
    ) -> Self {
        crate::backend::fonts::install(&cc.egui_ctx);
        let mut app = Self::with_output(
            &cc.egui_ctx,
            workspace,
            smoke_seconds,
            AudioOutput::open(8192),
            true,
        );
        (app.gpu_format, app.renderer_name) = super::renderer::device(cc);
        app
    }
    pub(super) fn with_output(
        ctx: &Context,
        workspace: PathBuf,
        smoke_seconds: Option<u64>,
        output: Result<AudioOutput, String>,
        auto_boot: bool,
    ) -> Self {
        theme::install(ctx);
        let (store, prefs, mut notice) = match PreferencesStore::open(&workspace) {
            Ok((store, prefs)) => {
                let warning = store.warning().map(str::to_owned);
                (Some(store), prefs, warning)
            }
            Err(error) => (
                None,
                Preferences::default(),
                Some(format!("Preferences could not be opened: {error}")),
            ),
        };
        let (audio, audio_error) = match output {
            Ok(audio) => (Some(audio), None),
            Err(error) => (None, Some(error)),
        };
        let mut config = SessionConfig::for_workspace(workspace.clone());
        config.auto_boot = auto_boot;
        config.startup_fmpac_rom = auto_boot.then(|| workspace.join("roms/fmpac/fmpac.rom"));
        config.ram_bytes = prefs.ram_bytes;
        config.fdd_mode = if prefs.fdd_turbo {
            FddMode::Turbo
        } else {
            FddMode::Native
        };
        config.bios_directory = if prefs.bios_dir.is_absolute() {
            prefs.bios_dir.clone()
        } else {
            workspace.join(&prefs.bios_dir)
        };
        if let Some(audio) = &audio {
            config.sample_rate = audio.sample_rate();
            config.live_queue = Some(audio.queue());
            audio.set_volume(prefs.volume);
            audio.set_boost_db(prefs.boost_db);
            audio.set_muted(prefs.mute);
            audio.set_paused(true);
        }
        let session = match SessionHandle::spawn(config) {
            Ok(session) => Some(session),
            Err(error) => {
                notice = Some(format!("Could not start the emulator worker: {error}"));
                None
            }
        };
        let ram_selection = prefs.ram_bytes;
        let tools_open = prefs.show_inspector;
        let library = super::library::LibraryPanel::new(workspace.clone());
        Self {
            gpu_format: None,
            renderer_name: String::new(),
            cpu_output: None,
            updates: crate::updates::UpdateCenter::new(
                &workspace,
                auto_boot && smoke_seconds.is_none() && !cfg!(test),
            ),
            workspace,
            prefs,
            store,
            session,
            audio,
            audio_error,
            keyboard: KeyboardMapper::default(),
            gamepads: GamepadInput::new(),
            sent_pads: [JoystickState::default(); 2],
            snapshot: None,
            texture: None,
            completed_frame: None,
            texture_frame: None,
            texture_scale: [1, 1],
            texture_linear: false,
            notice,
            settings_error: None,
            seen_error: None,
            confirmation: None,
            confirmation_transaction: super::dialogs::DialogTransaction::default(),
            closing: false,
            close_failed: false,
            close_sent_at: 0,
            allow_close: false,
            focused: true,
            auto_paused: false,
            routed_keyboard: false,
            typing_requested: false,
            audio_paused: true,
            fullscreen: false,
            mapper: [None; 2],
            choice_profile: None,
            choice_transaction: super::dialogs::DialogTransaction::default(),
            command_text: String::new(),
            speed: 100,
            started: Instant::now(),
            smoke_seconds,
            tools_open,
            tools_tab: if tools_open {
                super::controls::ToolTab::Diagnostics
            } else {
                super::controls::ToolTab::Input
            },
            read_pulse: super::activity::ActivityPulse::default(),
            write_pulse: super::activity::ActivityPulse::default(),
            ram_selection,
            disk_queue_editor: None,
            disk_queue_transaction: super::dialogs::DialogTransaction::default(),
            disk_shortcut_held: false,
            library,
            session_tools: super::session_controls::SessionTools::default(),
            hd: super::hd::HdPanel::default(),
        }
    }
}
impl eframe::App for StudioApp {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.refresh(ctx);
        self.poll_library();
        if !self.closing {
            self.updates.poll();
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if !self.closing {
                self.begin_close();
            }
        }
        if self
            .smoke_seconds
            .is_some_and(|seconds| self.started.elapsed() >= Duration::from_secs(seconds))
            && !self.closing
            && !self.allow_close
        {
            self.begin_close();
        }
        self.draw(ctx);
        self.route_input(ctx);
        if self.updates.take_quit_request() {
            self.begin_close();
            if !self.closing {
                self.updates.cancel_install();
            }
        }
        if self.close_failed || self.settings_error.is_some() {
            self.updates.cancel_install();
        }
        if self.allow_close {
            if self.store.is_some()
                && self.snapshot.as_ref().is_some_and(|s| {
                    s.shutdown_complete
                        && s.shutdown_error.is_none()
                        && s.shutdown_attempt > self.close_sent_at
                })
            {
                self.updates.launch_after_save();
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint_after(Duration::from_millis(16));
    }
}
pub(super) fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
#[path = "app_queue_tests.rs"]
mod queue_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "app_transaction_tests.rs"]
mod transaction_tests;

#[cfg(test)]
#[path = "app_media_workflow_tests.rs"]
mod media_workflow_tests;

#[cfg(test)]
#[path = "app_offscreen_review.rs"]
pub(in crate::ui) mod offscreen_review;
