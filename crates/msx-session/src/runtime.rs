use crate::{
    Activity, ActivityLevel, Command, CommandId, CommandResult, Envelope, MAX_COMMAND_RESULTS,
    PendingCartridgeChoice, SessionConfig, Shared, Snapshot, VideoFrame,
    media::{Media, PreparedCartridge, Result},
    pacer::{MAX_CATCH_UP, Pacer},
    physical_input::PhysicalInput,
    software_database::LocalSoftwareDatabase,
};
use sony_msx::{
    audio::{capture::CaptureConfig, mixer::MixConfig, trace::AudioTraceConfig},
    devices::{
        cartridge::{detection::DetectionDecision, trace::CartridgeTraceConfig},
        fdc::trace::DiskTraceConfig,
        vdp::trace::GraphicsTraceConfig,
    },
    diagnostics::{TraceConfig, TraceWriter},
    input,
    machine::{BiosImages, Machine},
    peripherals::{JoystickState, PeripheralTraceConfig},
};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::Ordering,
        mpsc::{Receiver, RecvTimeoutError, TryRecvError},
    },
    time::{Duration, Instant},
};
mod state;

enum KeyAction {
    Text(input::Keystroke),
    Matrix { row: u8, column: u8 },
}
struct PendingKey {
    action: KeyAction,
    frames: u8,
}
impl PendingKey {
    fn apply(&self, vm: &mut Machine) {
        match &self.action {
            KeyAction::Text(key) => key.set(&mut vm.bus.keyboard, true),
            KeyAction::Matrix { row, column } => vm.bus.keyboard.set_key(*row, *column, true),
        }
    }
    fn enter(&self) -> bool {
        matches!(&self.action,KeyAction::Text(key) if key.is_enter())
    }
}
struct Script {
    queue: VecDeque<PendingKey>,
    active: Option<PendingKey>,
    next_frame: u64,
}
const BOOT_CONTROL_FRAMES: u64 = 900;
struct Runtime {
    config: SessionConfig,
    media: Media,
    cassette_host: crate::cassette::CassetteHost,
    software_database: LocalSoftwareDatabase,
    machine: Option<Machine>,
    powered: bool,
    shared: Arc<Shared>,
    paused: bool,
    step_frame: Option<u64>,
    epoch: u64,
    keys: [[bool; 8]; 16],
    physical: PhysicalInput,
    script: Option<Script>,
    boot_control_until: Option<u64>,
    pending_cartridge_play: bool,
    state: Snapshot,
    activity: VecDeque<Activity>,
    event_sequence: u64,
    pacer: Pacer,
    start: Instant,
    last_publish: Instant,
    stats_time: Instant,
    stats_cycles: u64,
    stats_frames: u64,
    presented_frames: u64,
    video: Option<Arc<VideoFrame>>,
    enhanced: Option<Arc<sony_msx::devices::vdp::capture::EnhancedFrame>>,
    cpu_trace: Option<TraceWriter<Vec<u8>>>,
    last_cpu_trace: Option<Vec<u8>>,
}

pub(crate) fn run(config: SessionConfig, receiver: Receiver<Envelope>, shared: Arc<Shared>) {
    let mut runtime = match Runtime::new(config, Arc::clone(&shared)) {
        Ok(runtime) => runtime,
        Err(message) => {
            let mut snapshot =
                (**shared.snapshot.read().unwrap_or_else(|e| e.into_inner())).clone();
            snapshot.error = Some(message);
            snapshot.status = "Session startup failed".into();
            snapshot.shutdown_complete = true;
            *shared.snapshot.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(snapshot);
            shared.finished.store(true, Ordering::Release);
            return;
        }
    };
    if runtime.config.auto_boot {
        runtime.command(Command::Boot);
    }
    runtime.publish();
    loop {
        runtime.release_epoch();
        let mut disconnected = false;
        for _ in 0..64 {
            match receiver.try_recv() {
                Ok(envelope) => {
                    runtime.envelope(envelope);
                    if runtime.state.shutdown_complete {
                        break;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }
        if runtime.state.shutdown_complete {
            break;
        }
        if disconnected {
            runtime.command(Command::Shutdown { discard: false });
            // A disappearing UI has no retry surface. Recovery copies are
            // best effort; normal UI closure must use the handshake.
            if !runtime.state.shutdown_complete
                && let Some(machine) = &runtime.machine
            {
                let _ = runtime.media.recover(machine);
            }
            break;
        }
        let ran = runtime.advance();
        if runtime.publication_due(runtime.last_publish.elapsed()) {
            runtime.publish();
        }
        if !ran {
            match receiver.recv_timeout(Duration::from_millis(2)) {
                Ok(envelope) => runtime.envelope(envelope),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    runtime.command(Command::Shutdown { discard: false });
                    if !runtime.state.shutdown_complete
                        && let Some(machine) = &runtime.machine
                    {
                        let _ = runtime.media.recover(machine);
                    }
                    break;
                }
            }
        }
    }
    runtime.publish();
    shared.finished.store(true, Ordering::Release);
}

impl Runtime {
    fn new(mut config: SessionConfig, shared: Arc<Shared>) -> Result<Self> {
        let media = Media::new(&config.workspace, &config.save_directory)?;
        config.workspace = media.workspace.clone();
        config.bios_directory = media.path(&config.bios_directory);
        config.software_database = config
            .software_database
            .as_ref()
            .map(|path| media.path(path));
        let software_database = LocalSoftwareDatabase::load(config.software_database.as_deref());
        let mut state = Snapshot::initial(&config);
        state.software_database_entries = software_database.len();
        state.software_database_warning = software_database.warning.clone();
        let now = Instant::now();
        let mut runtime = Self {
            paused: config.start_paused,
            state,
            pacer: Pacer::new(Duration::ZERO, 0, config.speed_percent),
            config,
            media,
            cassette_host: crate::cassette::CassetteHost::default(),
            software_database,
            machine: None,
            powered: false,
            shared,
            step_frame: None,
            epoch: 0,
            keys: [[false; 8]; 16],
            physical: PhysicalInput::default(),
            script: None,
            boot_control_until: None,
            pending_cartridge_play: false,
            activity: VecDeque::new(),
            event_sequence: 0,
            start: now,
            last_publish: now,
            stats_time: now,
            stats_cycles: 0,
            stats_frames: 0,
            presented_frames: 0,
            video: None,
            enhanced: None,
            cpu_trace: None,
            last_cpu_trace: None,
        };
        if let Some(warning) = runtime.state.software_database_warning.clone() {
            runtime.activity(ActivityLevel::Warning, warning);
        } else if runtime.state.software_database_entries != 0 {
            runtime.activity(
                ActivityLevel::Info,
                format!(
                    "Loaded {} exact ROM identities from the local software database",
                    runtime.state.software_database_entries
                ),
            );
        }
        Ok(runtime)
    }
    fn cycles(&self) -> u64 {
        self.machine.as_ref().map_or(0, Machine::cycles)
    }
    fn activity(&mut self, level: ActivityLevel, message: impl Into<String>) {
        self.event_sequence = self.event_sequence.wrapping_add(1);
        self.activity.push_back(Activity {
            sequence: self.event_sequence,
            cycle: self.cycles(),
            level,
            message: message.into(),
        });
        if self.activity.len() > 128 {
            self.activity.pop_front();
        }
    }
    fn clear_pcm(&self) {
        if let Some(queue) = &self.config.live_queue {
            queue.clear();
        }
    }
    fn release_input(&mut self) {
        self.keys = [[false; 8]; 16];
        self.physical.clear();
        self.script = None;
        if let Some(vm) = &mut self.machine {
            let now = vm.cycles();
            for port in 0..2 {
                vm.bus
                    .peripherals
                    .set_joystick(port, JoystickState::default(), now);
            }
        }
        self.apply_keyboard();
    }
    fn release_epoch(&mut self) {
        let epoch = self.shared.input_epoch.load(Ordering::Acquire);
        if epoch != self.epoch {
            self.epoch = epoch;
            self.release_input();
            self.publish();
        }
    }
    fn apply_keyboard(&mut self) {
        if let Some(vm) = &mut self.machine {
            vm.bus.keyboard.release_all();
            for (row, columns) in self.keys.iter().enumerate() {
                for (column, &pressed) in columns.iter().enumerate() {
                    if pressed {
                        vm.bus.keyboard.set_key(row as u8, column as u8, true);
                    }
                }
            }
            if let Some(active) = self
                .script
                .as_ref()
                .and_then(|script| script.active.as_ref())
            {
                active.apply(vm);
            }
            if self.boot_control_until.is_some() {
                vm.bus.keyboard.set_key(6, 1, true);
            }
        }
    }
    fn tick_boot_control(&mut self) {
        if self.boot_control_until.is_some_and(|until| {
            self.machine
                .as_ref()
                .is_none_or(|machine| machine.frames() >= until)
        }) {
            self.boot_control_until = None;
            self.apply_keyboard();
            self.activity(
                ActivityLevel::Info,
                "Boot CTRL released after 900 guest frames",
            );
        }
    }
    fn tick_physical(&mut self) {
        let Some(frame) = self.machine.as_ref().map(Machine::frames) else {
            return;
        };
        if self.physical.advance(frame, &mut self.keys) {
            self.apply_keyboard();
        }
    }
    fn tick_script(&mut self) {
        let Some(frame) = self.machine.as_ref().map(Machine::frames) else {
            return;
        };
        let mut changed = false;
        let mut done = false;
        if let Some(script) = &mut self.script
            && frame >= script.next_frame
        {
            if let Some(key) = script.active.take() {
                script.next_frame = frame + if key.enter() { 30 } else { 3 };
                changed = true;
            } else if let Some(key) = script.queue.pop_front() {
                script.next_frame = frame + u64::from(key.frames);
                script.active = Some(key);
                changed = true;
            } else {
                done = true;
            }
        }
        if done {
            self.script = None;
            changed = true;
        }
        if changed {
            self.apply_keyboard();
        }
    }
    fn envelope(&mut self, envelope: Envelope) {
        self.release_epoch();
        let input = matches!(
            envelope.command,
            Command::Key { .. }
                | Command::PulseKey { .. }
                | Command::TypeText(_)
                | Command::Joystick { .. }
        );
        if input && envelope.epoch != self.epoch {
            if let Some(id) = envelope.id {
                self.command_result(id, Err("Input cancelled by a newer input release".into()));
                self.publish();
            }
            return;
        }
        self.state.metrics.commands_processed =
            self.state.metrics.commands_processed.saturating_add(1);
        let result = self.command_with_result(envelope.command);
        if let Some(id) = envelope.id {
            self.command_result(id, result);
            self.publish();
        }
    }
    fn command_result(&mut self, id: CommandId, result: Result<()>) {
        if self.state.command_results.len() == MAX_COMMAND_RESULTS {
            self.state.command_results.remove(0);
        }
        self.state
            .command_results
            .push(CommandResult { id, result });
    }
    fn command(&mut self, command: Command) {
        let _ = self.command_with_result(command);
    }
    fn command_with_result(&mut self, command: Command) -> Result<()> {
        // A focus auto-resume or key release must not erase a media failure
        // before the GUI has had a chance to observe the latest snapshot.
        if !matches!(
            &command,
            Command::Key { .. }
                | Command::Joystick { .. }
                | Command::SetPaused(_)
                | Command::StepFrame
                | Command::ReleaseInput
                | Command::CancelBootControl
        ) {
            self.state.error = None;
        }
        let shutdown = matches!(&command, Command::Shutdown { .. });
        if shutdown {
            self.state.shutdown_attempt = self.state.shutdown_attempt.saturating_add(1);
            self.state.shutdown_error = None;
        }
        let io_action = matches!(
            command,
            Command::Boot
                | Command::PowerOff
                | Command::PowerReset
                | Command::PowerResetWithControl
                | Command::LoadBios { .. }
                | Command::SetRamBytes(_)
                | Command::MountDisk { .. }
                | Command::SetDiskQueue { .. }
                | Command::BootDiskQueue { .. }
                | Command::EditDiskQueue { .. }
                | Command::CycleDisk { .. }
                | Command::ImportDisk { .. }
                | Command::NewDisk720K { .. }
                | Command::MountCartridge { .. }
                | Command::MountCartridgeAuto { .. }
                | Command::PlayCartridgeAuto { .. }
                | Command::EjectDisk { .. }
                | Command::EjectCartridge { .. }
                | Command::Save
                | Command::Shutdown { .. }
                | Command::Capture { .. }
                | Command::SaveState { .. }
                | Command::LoadState { .. }
                | Command::QuickSave { .. }
                | Command::QuickLoad { .. }
                | Command::MountCassette { .. }
                | Command::SaveCassetteRecording { .. }
        );
        if io_action {
            self.state.busy = true;
            self.publish();
        }
        let reset = matches!(
            command,
            Command::Boot
                | Command::PowerReset
                | Command::PowerResetWithControl
                | Command::LoadBios { .. }
                | Command::Shutdown { .. }
        );
        let result = self.execute(command);
        self.state.busy = false;
        if let Err(message) = &result {
            if reset {
                self.paused = true;
                self.release_input();
                self.clear_pcm();
            }
            self.state.error = Some(message.clone());
            if shutdown {
                self.state.shutdown_error = Some(message.clone());
            }
            self.state.status = "Action failed; current media retained".into();
            self.activity(ActivityLevel::Error, message.clone());
        }
        if io_action {
            self.pacer.rebase(self.start.elapsed(), self.cycles());
        }
        self.publish();
        result
    }
    fn require_machine(&mut self) -> Result<&mut Machine> {
        self.machine
            .as_mut()
            .ok_or_else(|| "Load the Sony BIOS and boot the machine first".into())
    }
    fn execute(&mut self, command: Command) -> Result<()> {
        match command {
            Command::SaveState { path } => self.save_state_file(&path)?,
            Command::LoadState { path } => self.load_state_file(&path)?,
            Command::QuickSave { slot } => {
                let path = self.quick_state_path(slot)?;
                self.save_state_file(&path)?;
            }
            Command::QuickLoad { slot } => {
                let path = self.quick_state_path(slot)?;
                self.load_state_file(&path)?;
            }
            Command::MountCassette { path, baud } => {
                let path = self.media.path(&path);
                self.cassette_host.mount(
                    self.machine.as_mut().ok_or("Boot the machine first")?,
                    &path,
                    baud,
                )?;
                self.state.status = "Cassette mounted; use the guest tape commands".into();
            }
            Command::EjectCassette => {
                self.cassette_host
                    .eject(self.machine.as_mut().ok_or("Boot the machine first")?);
                self.state.status = "Cassette ejected".into();
            }
            Command::RewindCassette => {
                self.cassette_host
                    .rewind(self.machine.as_mut().ok_or("Boot the machine first")?);
                self.state.status = "Cassette rewound".into();
            }
            Command::StartCassetteRecording => {
                self.cassette_host
                    .start_recording(self.machine.as_mut().ok_or("Boot the machine first")?)?;
                self.state.status = "Recording cassette output".into();
            }
            Command::StopCassetteRecording => {
                self.cassette_host
                    .stop_recording(self.machine.as_mut().ok_or("Boot the machine first")?);
                self.state.status = "Cassette recording stopped".into();
            }
            Command::SaveCassetteRecording { path } => {
                let path = self.media.path(&path);
                self.cassette_host.save_recording(
                    self.machine.as_ref().ok_or("Boot the machine first")?,
                    &path,
                    &self.config.workspace,
                )?;
                self.state.status = format!("Cassette recording saved to {}", path.display());
            }
            Command::Boot => {
                // An explicit POWER On after Off starts the cold boot running.
                // Initial auto-boot still respects SessionConfig.start_paused.
                let turn_on = self.machine.is_some() && !self.powered;
                self.boot(self.config.bios_directory.clone())?;
                if turn_on {
                    self.paused = false;
                    self.state.status = "Powered on; booting Sony firmware".into();
                }
            }
            Command::PowerOff => self.power_off()?,
            Command::PowerReset => self.boot(self.config.bios_directory.clone())?,
            Command::PowerResetWithControl => {
                self.boot(self.config.bios_directory.clone())?;
                self.boot_control_until = Some(BOOT_CONTROL_FRAMES);
                self.apply_keyboard();
                self.state.status = if self.paused {
                    "Rebooted with CTRL (paused)"
                } else {
                    "Rebooted with CTRL for 900 guest frames"
                }
                .into();
                self.activity(ActivityLevel::Info, self.state.status.clone());
            }
            Command::CancelBootControl => {
                self.boot_control_until = None;
                self.apply_keyboard();
                self.state.status = "Boot CTRL cancelled".into();
            }
            Command::LoadBios { directory } => self.boot(self.media.path(&directory))?,
            Command::SetRamBytes(bytes) => {
                if ![65536, 131072, 262144, 524288].contains(&bytes) {
                    return Err("RAM must be 64, 128, 256 or 512 KiB".into());
                }
                if bytes == self.config.ram_bytes {
                    self.state.status = format!("RAM already set to {} KiB", bytes / 1024);
                    return Ok(());
                }
                if self
                    .machine
                    .as_ref()
                    .is_some_and(|vm| vm.bus.fdc.snapshot().busy)
                {
                    return Err("Disk operation in progress; wait for the drive activity LED to stop, then change memory expansion again.".into());
                }
                let previous = self.config.ram_bytes;
                self.config.ram_bytes = bytes;
                if let Err(error) = self.boot(self.config.bios_directory.clone()) {
                    self.config.ram_bytes = previous;
                    return Err(error);
                }
                self.state.status = format!(
                    "RAM set to {} KiB; restarted{}",
                    bytes / 1024,
                    if self.paused { " (paused)" } else { "" }
                );
                self.activity(ActivityLevel::Info, self.state.status.clone());
            }
            Command::SetEnhancedCapture(enabled) => {
                self.config.enhanced_capture = enabled;
                if let Some(machine) = &mut self.machine {
                    machine.bus.vdp.set_enhanced_capture(enabled);
                }
                if !enabled {
                    self.enhanced = None;
                }
            }
            Command::SetFddMode(mode) => {
                if let Some(machine) = &mut self.machine {
                    machine
                        .bus
                        .fdc
                        .set_mode(mode, machine.cycles())
                        .map_err(|error| error.to_string())?;
                }
                self.config.fdd_mode = mode;
                self.state.status = format!("FDD mode set to {mode}");
                self.activity(ActivityLevel::Info, self.state.status.clone());
            }
            Command::SetPaused(paused) => {
                self.paused = paused;
                self.step_frame = None;
                if paused {
                    self.release_input();
                }
                self.clear_pcm();
                self.pacer.rebase(self.start.elapsed(), self.cycles());
                self.state.status = if !self.powered {
                    "Powered off"
                } else if paused {
                    "Paused"
                } else {
                    "Running"
                }
                .into();
            }
            Command::StepFrame => {
                self.require_power()?;
                let frame = self.require_machine()?.frames();
                self.paused = true;
                self.release_input();
                self.clear_pcm();
                self.step_frame = Some(frame + 1);
                self.state.status = "Stepping one frame".into();
            }
            Command::SetSpeed(speed) => {
                if !(10..=1600).contains(&speed) {
                    return Err("Speed must be 10..1600 percent".into());
                }
                self.config.speed_percent = speed;
                self.pacer
                    .set_speed(self.start.elapsed(), self.cycles(), speed);
                self.activity(ActivityLevel::Info, format!("Speed set to {speed}%"));
            }
            Command::Key {
                row,
                column,
                pressed,
            } => {
                if row >= 16 || column >= 8 {
                    return Err("Keyboard matrix key is outside its rows/columns".into());
                }
                if (self.powered && !self.paused) || !pressed {
                    if let Err(message) = self.physical.edge(row, column, pressed) {
                        self.release_input();
                        return Err(message.into());
                    }
                    self.tick_physical();
                }
            }
            Command::PulseKey {
                row,
                column,
                frames,
            } => {
                self.require_power()?;
                self.require_machine()?;
                if row >= 16 || column >= 8 || !(3..=30).contains(&frames) {
                    return Err("A key pulse requires a valid matrix key and 3..30 frames".into());
                }
                if self.script.is_some() {
                    return Err("Finish or cancel the current text/key sequence first".into());
                }
                self.script = Some(Script {
                    queue: VecDeque::from([PendingKey {
                        action: KeyAction::Matrix { row, column },
                        frames,
                    }]),
                    active: None,
                    next_frame: 0,
                });
            }
            Command::TypeText(text) => {
                self.require_power()?;
                self.require_machine()?;
                if self.script.is_some() {
                    return Err("Finish or cancel the current text/key sequence first".into());
                }
                if text.len() > 4096 || !text.is_ascii() {
                    return Err("Typed text must contain at most 4096 ASCII bytes".into());
                }
                let keys = input::encode(&text).map_err(|error| error.to_string())?;
                self.script = Some(Script {
                    queue: keys
                        .into_iter()
                        .map(|key| PendingKey {
                            action: KeyAction::Text(key),
                            frames: 3,
                        })
                        .collect(),
                    active: None,
                    next_frame: 0,
                });
                self.state.status = "Typing through the MSX keyboard".into();
            }
            Command::ReleaseInput => self.release_input(),
            Command::Joystick { port, state } => {
                if !(1..=2).contains(&port) {
                    return Err("Joystick connector must be 1 or 2".into());
                }
                let paused = self.paused || !self.powered;
                let vm = self.require_machine()?;
                let now = vm.cycles();
                vm.bus.peripherals.set_joystick(
                    usize::from(port - 1),
                    if paused {
                        JoystickState::default()
                    } else {
                        state
                    },
                    now,
                );
            }
            Command::MountDisk { path, writable } => {
                let vm = self
                    .machine
                    .as_mut()
                    .ok_or("Boot the machine before mounting media")?;
                self.media.mount_disk(vm, &path, writable)?;
                self.activity(ActivityLevel::Info, "Disk mounted");
                self.state.status = "Disk mounted".into();
            }
            Command::SetDiskQueue { paths } => {
                if paths.is_empty() {
                    self.media.clear_disk_queue();
                } else {
                    let vm = self
                        .machine
                        .as_mut()
                        .ok_or("Boot the machine before mounting a disk queue")?;
                    self.media.set_disk_queue(vm, &paths)?;
                }
                self.state.status = if paths.is_empty() {
                    "Disk queue cleared; mounted disk retained".into()
                } else {
                    format!("Disk queue loaded; mounted 1 of {}", paths.len())
                };
                self.activity(ActivityLevel::Info, self.state.status.clone());
            }
            Command::BootDiskQueue { paths } => {
                if paths.is_empty() {
                    return Err("Choose at least one disk to load and boot".into());
                }
                self.require_machine()?;
                let directory = self.config.bios_directory.clone();
                let mut candidate = self.boot_candidate(&directory)?;
                let prepared = self.media.prepare_disk_boot(
                    self.machine.as_ref().expect("checked current machine"),
                    &mut candidate,
                    &paths,
                )?;
                let trace = Self::create_traces(
                    self.state.trace_enabled,
                    self.config.sample_rate,
                    Some(&mut candidate),
                )?;
                self.media.commit_disk_boot(
                    self.machine.as_mut().expect("checked current machine"),
                    &mut candidate,
                    prepared,
                )?;
                self.paused = false;
                self.finish_boot(candidate, directory, trace);
                self.state.pending_cartridge_choice = None;
                self.pending_cartridge_play = false;
                self.state.status = format!(
                    "Loaded {} disks; booting disk 1 with cartridge slot 1 empty",
                    paths.len()
                );
                self.activity(ActivityLevel::Info, self.state.status.clone());
            }
            Command::EditDiskQueue { paths } => {
                self.media.edit_disk_queue(self.machine.as_ref(), &paths)?;
                self.state.status = format!(
                    "Disk queue updated: {} images; mounted disk retained",
                    paths.len()
                );
                self.activity(ActivityLevel::Info, self.state.status.clone());
            }
            Command::CycleDisk { delta } => {
                let vm = self
                    .machine
                    .as_mut()
                    .ok_or("Boot the machine before cycling disks")?;
                self.media.cycle_disk(vm, delta)?;
                let queue = self.media.disk_queue();
                self.state.status = queue.active_index.map_or_else(
                    || "Disk exchanged; mounted image is outside the queue".into(),
                    |index| {
                        format!(
                            "Disk queue: mounted {} of {}",
                            index + 1,
                            queue.entries.len()
                        )
                    },
                );
                self.activity(ActivityLevel::Info, self.state.status.clone());
            }
            Command::ImportDisk { source, writable } => {
                let vm = self
                    .machine
                    .as_mut()
                    .ok_or("Boot the machine before importing media")?;
                let path = self.media.import_disk(vm, &source, writable)?;
                self.activity(
                    ActivityLevel::Info,
                    format!("Imported disk copy: {}", path.display()),
                );
            }
            Command::NewDisk720K { path } => {
                let vm = self
                    .machine
                    .as_mut()
                    .ok_or("Boot the machine before creating a disk")?;
                let path = self.media.new_disk(vm, path.as_deref())?;
                self.activity(
                    ActivityLevel::Info,
                    format!("Created 720 KiB disk: {}", path.display()),
                );
            }
            Command::SetDiskWriteProtected(protected) => {
                let vm = self.machine.as_mut().ok_or("No running machine")?;
                self.media.set_disk_protected(vm, protected)?;
                self.activity(
                    ActivityLevel::Info,
                    if protected {
                        "Disk write protected"
                    } else {
                        "Disk writes enabled"
                    },
                );
            }
            Command::EjectDisk { discard } => {
                let vm = self.machine.as_mut().ok_or("No running machine")?;
                self.media.eject_disk(vm, discard)?;
                self.activity(
                    ActivityLevel::Info,
                    if discard {
                        "Disk ejected; unsaved changes discarded"
                    } else {
                        "Disk saved and ejected"
                    },
                );
            }
            Command::MountCartridge { slot, path, kind } => {
                self.require_machine()?;
                let play = self.pending_cartridge_play
                    && slot == 1
                    && self
                        .state
                        .pending_cartridge_choice
                        .as_ref()
                        .is_some_and(|choice| {
                            choice.slot == slot
                                && crate::disk_queue::same_path(
                                    &self.media.path(&path),
                                    &choice.path,
                                )
                        });
                let prepared = self.media.prepare_cart(slot, &path, kind)?;
                self.reboot_with_cartridge(prepared)?;
                if play {
                    self.paused = false;
                }
                if slot == 2 {
                    self.state.startup_warning = None;
                }
                self.state.pending_cartridge_choice = None;
                self.pending_cartridge_play = false;
                self.state.status = format!(
                    "Cartridge {slot}: {kind} inserted; rebooted{}",
                    if self.paused { " (paused)" } else { "" }
                );
                self.activity(ActivityLevel::Info, self.state.status.clone());
            }
            Command::MountCartridgeAuto { slot, path } => {
                self.mount_cartridge_auto(slot, path, false)?;
            }
            Command::PlayCartridgeAuto { path } => {
                self.mount_cartridge_auto(1, path, true)?;
            }
            Command::DismissCartridgeChoice => {
                self.state.pending_cartridge_choice = None;
                self.pending_cartridge_play = false;
                self.state.status = "Cartridge selection cancelled; mounted media retained".into();
            }
            Command::EjectCartridge { slot, discard } => {
                let vm = self.machine.as_mut().ok_or("No running machine")?;
                self.media.eject_cart(vm, slot, discard)?;
                if slot == 2 {
                    self.state.startup_warning = None;
                }
                if self
                    .state
                    .pending_cartridge_choice
                    .as_ref()
                    .is_some_and(|choice| choice.slot == slot)
                {
                    self.state.pending_cartridge_choice = None;
                    self.pending_cartridge_play = false;
                }
                self.activity(
                    ActivityLevel::Info,
                    format!(
                        "Cartridge {slot} ejected{}",
                        if discard {
                            "; unsaved SRAM discarded"
                        } else {
                            ""
                        }
                    ),
                );
            }
            Command::Save => {
                let vm = self.machine.as_mut().ok_or("No running machine")?;
                let count = self.media.flush(vm)?;
                self.state.status = format!("Saved {count} changed stores");
                self.activity(ActivityLevel::Info, self.state.status.clone());
            }
            Command::SetAudioOutput { queue, sample_rate } => {
                if sample_rate != self.config.sample_rate {
                    return Err(format!(
                        "Audio device must use {} Hz for this session; changing rate requires a new session",
                        self.config.sample_rate
                    ));
                }
                if let Some(old) = &self.config.live_queue {
                    old.clear();
                }
                if let Some(new) = &queue {
                    new.clear();
                }
                self.config.live_queue = queue;
                if let Some(vm) = &mut self.machine {
                    vm.bus.audio.set_live_queue(self.config.live_queue.clone());
                }
                self.activity(
                    ActivityLevel::Info,
                    "Audio output connection updated without resetting the machine",
                );
            }
            Command::SetTrace(enabled) => {
                self.state.trace_enabled = enabled;
                self.configure_traces()?;
                self.activity(
                    ActivityLevel::Info,
                    if enabled {
                        "Bounded diagnostic tracing enabled"
                    } else {
                        "Diagnostic tracing disabled"
                    },
                );
            }
            Command::Capture { directory } => self.capture(&directory)?,
            Command::Shutdown { discard } => {
                self.boot_control_until = None;
                self.paused = true;
                self.release_input();
                self.clear_pcm();
                if !discard && let Some(vm) = &mut self.machine {
                    if vm.bus.fdc.snapshot().busy {
                        vm.bus.fdc.write(0, 0xd0, vm.cycles());
                    }
                    self.media.flush(vm)?;
                }
                self.state.shutdown_complete = true;
                self.state.status = if discard {
                    "Stopped; unsaved changes discarded"
                } else {
                    "Saved and stopped"
                }
                .into();
                self.activity(ActivityLevel::Info, self.state.status.clone());
            }
        }
        Ok(())
    }
    fn mount_cartridge_auto(&mut self, slot: u8, path: PathBuf, play: bool) -> Result<()> {
        if !(1..=2).contains(&slot) {
            return Err("Cartridge slot must be 1 or 2".into());
        }
        self.require_machine()?;
        let (path, bytes) = self.media.read_auto_rom(&path)?;
        let report = self.software_database.detect(&bytes);
        if report.candidates.is_empty() {
            return Err(format!(
                "No supported cartridge profile accepts this ROM. {}",
                report.evidence.join("; ")
            ));
        }
        let confidence = report.confidence;
        let evidence = report.evidence.join("; ");
        match report.decision {
            DetectionDecision::Automatic(kind) => {
                let prepared =
                    self.media
                        .prepare_cart_bytes(slot, path, kind, bytes, Some(report))?;
                self.reboot_with_cartridge(prepared)?;
                if play {
                    self.paused = false;
                }
                if slot == 2 {
                    self.state.startup_warning = None;
                }
                self.state.pending_cartridge_choice = None;
                self.pending_cartridge_play = false;
                self.state.status = format!(
                    "Cartridge {slot}: auto-detected {kind} ({confidence:?}); rebooted{}",
                    if self.paused { " (paused)" } else { "" }
                );
                self.activity(
                    ActivityLevel::Info,
                    format!("{}: {evidence}", self.state.status),
                );
            }
            DetectionDecision::NeedsChoice => {
                self.state.pending_cartridge_choice =
                    Some(PendingCartridgeChoice { slot, path, report });
                self.pending_cartridge_play = play;
                self.state.status =
                    format!("Choose a mapper profile for cartridge {slot}; mounted media retained");
                self.activity(
                    ActivityLevel::Warning,
                    format!("{}: {evidence}", self.state.status),
                );
            }
        }
        Ok(())
    }
    fn require_power(&self) -> Result<()> {
        if self.powered {
            Ok(())
        } else {
            Err("The MSX is powered off; switch POWER On first".into())
        }
    }
    fn power_off(&mut self) -> Result<()> {
        if !self.powered {
            self.state.status = "Powered off".into();
            return Ok(());
        }
        let machine = self.machine.as_mut().expect("powered machine");
        if machine.bus.fdc.snapshot().busy {
            return Err("Disk operation in progress. If paused, choose Resume; wait for the drive activity LED to stop, then switch POWER Off again.".into());
        }
        // No clock/input/audio/power mutation may precede this fallible save.
        // Successful independent stores keep their normal clean acknowledgments.
        let saved = self.media.flush(machine)?;
        self.powered = false;
        self.boot_control_until = None;
        self.release_input();
        self.clear_pcm();
        self.step_frame = None;
        self.video = None;
        self.state.screen_text.clear();
        self.state.status = format!("Powered off; saved {saved} changed stores");
        self.activity(ActivityLevel::Info, self.state.status.clone());
        Ok(())
    }
    fn boot(&mut self, directory: std::path::PathBuf) -> Result<()> {
        let mut candidate = self.boot_candidate(&directory)?;
        let first_boot = self.machine.is_none();
        let mut startup = None;
        let mut startup_warning = None;
        if first_boot && let Some(path) = &self.config.startup_fmpac_rom {
            match self.media.prepare_startup_fmpac(&mut candidate, path) {
                Ok(prepared) => startup = Some(prepared),
                Err(error) => {
                    startup_warning = Some(format!(
                        "Optional startup FM-PAC was not loaded from {}: {error}. Load a valid FM-PAC into cartridge 2 or repair the file and restart the application.",
                        self.media.path(path).display()
                    ))
                }
            }
        }
        self.media
            .populate_reset(self.machine.as_mut(), &mut candidate)?;
        let trace = Self::create_traces(
            self.state.trace_enabled,
            self.config.sample_rate,
            Some(&mut candidate),
        )?;
        if let Some(startup) = startup {
            self.media.commit_startup_fmpac(startup);
        }
        self.finish_boot(candidate, directory, trace);
        if first_boot {
            self.state.startup_warning = startup_warning;
            if let Some(warning) = &self.state.startup_warning {
                self.activity(ActivityLevel::Warning, warning.clone());
            }
        }
        Ok(())
    }
    fn boot_candidate(&mut self, directory: &Path) -> Result<Machine> {
        let images = BiosImages::load(directory).map_err(|error| {
            self.state.bios_error = Some(error.to_string());
            error.to_string()
        })?;
        let mut candidate =
            Machine::with_ram(images, self.config.ram_bytes).map_err(|error| error.to_string())?;
        candidate
            .bus
            .fdc
            .set_mode(self.config.fdd_mode, 0)
            .map_err(|error| error.to_string())?;
        candidate
            .bus
            .audio
            .configure(self.config.sample_rate, MixConfig::default())
            .map_err(|error| error.to_string())?;
        Ok(candidate)
    }
    fn reboot_with_cartridge(&mut self, replacement: PreparedCartridge) -> Result<()> {
        let directory = self.config.bios_directory.clone();
        let mut candidate = self.boot_candidate(&directory)?;
        let replacement = self.media.prepare_cart_reboot(
            self.machine
                .as_ref()
                .expect("mount requires running machine"),
            &mut candidate,
            replacement,
        )?;
        let trace = Self::create_traces(
            self.state.trace_enabled,
            self.config.sample_rate,
            Some(&mut candidate),
        )?;
        self.media.commit_cart_reboot(
            self.machine
                .as_mut()
                .expect("mount requires running machine"),
            &mut candidate,
            replacement,
        )?;
        self.finish_boot(candidate, directory, trace);
        Ok(())
    }
    fn finish_boot(
        &mut self,
        mut candidate: Machine,
        directory: std::path::PathBuf,
        trace: Option<TraceWriter<Vec<u8>>>,
    ) {
        self.boot_control_until = None;
        self.release_input();
        self.clear_pcm();
        candidate
            .bus
            .audio
            .set_live_queue(self.config.live_queue.clone());
        candidate
            .bus
            .vdp
            .set_enhanced_capture(self.config.enhanced_capture);
        self.machine = Some(candidate);
        self.powered = true;
        self.config.bios_directory = directory;
        self.state.bios_error = None;
        self.video = None;
        self.state.screen_text.clear();
        self.step_frame = None;
        self.stats_cycles = 0;
        self.stats_frames = self.presented_frames;
        self.stats_time = Instant::now();
        self.pacer.rebase(self.start.elapsed(), 0);
        self.cpu_trace = trace;
        self.state.status = if self.paused {
            "Booted; paused"
        } else {
            "Booting Sony firmware"
        }
        .into();
        self.activity(
            ActivityLevel::Info,
            "Sony machine powered on; battery data and mounted media retained",
        );
    }
    fn configure_traces(&mut self) -> Result<()> {
        self.cpu_trace = Self::create_traces(
            self.state.trace_enabled,
            self.config.sample_rate,
            self.machine.as_mut(),
        )?;
        Ok(())
    }
    fn create_traces(
        enabled: bool,
        sample_rate: u32,
        machine: Option<&mut Machine>,
    ) -> Result<Option<TraceWriter<Vec<u8>>>> {
        let trace = if enabled {
            Some(
                TraceWriter::new(
                    Vec::new(),
                    TraceConfig {
                        max_records: 20000,
                        bus: true,
                        ..Default::default()
                    },
                )
                .map_err(|error| error.to_string())?,
            )
        } else {
            None
        };
        if let Some(vm) = machine {
            vm.bus
                .vdp
                .set_graphics_trace(enabled.then(GraphicsTraceConfig::default));
            vm.bus.fdc.set_trace(enabled.then(DiskTraceConfig::default));
            vm.bus
                .audio
                .set_trace(enabled.then(AudioTraceConfig::default))
                .map_err(|error| error.to_string())?;
            vm.bus
                .audio
                .configure_capture(enabled.then(|| CaptureConfig {
                    max_samples: sample_rate as usize * 10,
                    ..Default::default()
                }))
                .map_err(|error| error.to_string())?;
            vm.bus
                .peripherals
                .set_trace(enabled.then_some(PeripheralTraceConfig {
                    capacity: 10000,
                    io: true,
                }))
                .map_err(str::to_owned)?;
            for slot in 1..=2 {
                if let Some(cart) = vm.bus.cartridge_mut(slot) {
                    cart.set_trace(enabled.then(CartridgeTraceConfig::default))
                        .map_err(|error| error.to_string())?;
                }
            }
        }
        Ok(trace)
    }
    fn advance(&mut self) -> bool {
        if !self.powered || self.machine.is_none() || (self.paused && self.step_frame.is_none()) {
            return false;
        }
        let current = self.cycles();
        let target = if self.step_frame.is_some() {
            current + MAX_CATCH_UP
        } else {
            self.pacer.target(self.start.elapsed(), current)
        };
        if target <= current {
            return false;
        }
        let until = Instant::now() + Duration::from_millis(4);
        let mut instructions = 0;
        while self.cycles() < target {
            if !self.paused {
                self.tick_physical();
                self.tick_script();
            }
            let vm = self.machine.as_mut().expect("running machine");
            if let Some(trace) = &mut self.cpu_trace {
                let before = vm.cpu.regs;
                let cycles = vm.cpu.t_states;
                trace.begin_step(self.state.metrics.instructions, vm.cycles());
                vm.step_observed(trace);
                if vm.cpu_advanced_last_step() {
                    trace.cpu_step(
                        &before,
                        (vm.cpu.t_states - cycles) as u32,
                        !vm.cpu.instruction_pending(),
                    );
                } else {
                    trace.wait_step(&before);
                }
            } else {
                vm.step();
            }
            if vm.cpu_advanced_last_step() && !vm.cpu.instruction_pending() {
                self.state.metrics.instructions = self.state.metrics.instructions.saturating_add(1);
            }
            instructions += 1;
            let reached_frame = self.step_frame.is_some_and(|goal| vm.frames() >= goal);
            self.tick_boot_control();
            if reached_frame {
                self.step_frame = None;
                self.paused = true;
                self.clear_pcm();
                self.pacer.rebase(self.start.elapsed(), self.cycles());
                self.state.status = "Paused after one frame".into();
                break;
            }
            if instructions % 256 == 0
                && (Instant::now() >= until
                    || self.shared.input_epoch.load(Ordering::Acquire) != self.epoch)
            {
                break;
            }
        }
        true
    }
    fn update_video(&mut self) {
        if !self.powered {
            self.video = None;
            self.enhanced = None;
            self.state.screen_text.clear();
            return;
        }
        if let Some(frame) = self
            .machine
            .as_ref()
            .and_then(|vm| vm.bus.vdp.completed_frame())
            && self
                .video
                .as_ref()
                .is_none_or(|old| old.number != frame.number)
        {
            self.presented_frames = self.presented_frames.saturating_add(1);
            self.state.screen_text = self
                .machine
                .as_ref()
                .expect("completed frame owns machine")
                .bus
                .vdp
                .text_screen();
            self.enhanced = self
                .machine
                .as_ref()
                .and_then(|vm| vm.bus.vdp.enhanced_frame())
                .filter(|captured| captured.number == frame.number)
                .cloned();
            self.video = Some(Arc::new(VideoFrame {
                number: frame.number,
                width: frame.width,
                height: frame.height,
                pixels: Arc::from(frame.pixels.clone()),
            }));
        }
    }
    fn publication_due(&self, elapsed: Duration) -> bool {
        elapsed >= Duration::from_millis(16)
            || (self.powered
                && self.config.speed_percent <= 100
                && self.machine.as_ref().is_some_and(|machine| {
                    machine.bus.vdp.completed_frame().is_some_and(|frame| {
                        self.video
                            .as_ref()
                            .is_none_or(|published| published.number != frame.number)
                    })
                }))
    }
    fn publish(&mut self) {
        self.update_video();
        self.state.revision = self.state.revision.wrapping_add(1);
        self.state.powered = self.powered && !self.state.shutdown_complete;
        self.state.running = self.state.powered && self.machine.is_some();
        self.state.paused = self.paused;
        self.state.typing = self.script.is_some();
        self.state.boot_control = self.boot_control_until.is_some();
        self.state.bios_directory = self.config.bios_directory.clone();
        self.state.ram_bytes = self.config.ram_bytes;
        self.state.fdd_mode = self.config.fdd_mode;
        if let Some(vm) = &self.machine {
            self.state.cycles = vm.cycles();
            self.state.frames = vm.frames();
            self.state.pc = vm.cpu.regs.pc;
            self.state.mode = format!("{:?}", vm.bus.vdp.display_mode());
        }
        self.state.devices = self
            .machine
            .as_ref()
            .filter(|_| self.state.running)
            .map(crate::telemetry::device_indicators)
            .unwrap_or_default();
        self.state.video = self.video.clone();
        self.state.enhanced = self.enhanced.clone();
        let (disk, carts) = self.media.snapshots(self.machine.as_ref());
        self.state.disk = disk;
        self.state.disk_queue = self.media.disk_queue();
        self.state.cassette = self
            .machine
            .as_ref()
            .map(|vm| self.cassette_host.snapshot(vm));
        self.state.cartridges = carts;
        self.state.activity = self.activity.iter().cloned().collect();
        self.state.metrics.pacing_resets = self.pacer.resets();
        self.state.metrics.pcm = self.config.live_queue.as_ref().map(|queue| queue.metrics());
        let elapsed = self.stats_time.elapsed();
        if elapsed >= Duration::from_millis(250) {
            self.state.metrics.emulated_hz =
                self.state.cycles.saturating_sub(self.stats_cycles) as f64 / elapsed.as_secs_f64();
            self.state.metrics.presentation_fps =
                self.presented_frames.saturating_sub(self.stats_frames) as f64
                    / elapsed.as_secs_f64();
            self.stats_time = Instant::now();
            self.stats_cycles = self.state.cycles;
            self.stats_frames = self.presented_frames;
        }
        if !self.state.running {
            self.state.metrics.emulated_hz = 0.0;
            self.state.metrics.presentation_fps = 0.0;
            self.state.mode = "Powered off".into();
        }
        *self
            .shared
            .snapshot
            .write()
            .unwrap_or_else(|error| error.into_inner()) = Arc::new(self.state.clone());
        self.last_publish = Instant::now();
    }
    fn capture(&mut self, directory: &Path) -> Result<()> {
        self.update_video();
        let vm = self
            .machine
            .as_ref()
            .ok_or("No machine is available to capture")?;
        let stem = self.media.capture_stem();
        let mut text = format!(
            "cycles={}\nframes={}\npc={:04x}\ncpu={:?}\naudio={:?}\nvdp={:02x?}\nfdc={:?}\n",
            vm.cycles(),
            vm.frames(),
            vm.cpu.regs.pc,
            vm.cpu.regs,
            vm.bus.audio.snapshot(),
            vm.bus.vdp.registers(),
            vm.bus.fdc.snapshot()
        );
        for slot in 1..=2 {
            if let Some(cart) = vm.bus.cartridge(slot) {
                text.push_str(&format!("cart{slot}={:?}\n", cart.snapshot()));
            }
        }
        self.media
            .artifact(directory, &format!("{stem}-state.txt"), text.as_bytes())?;
        self.media
            .artifact(directory, &format!("{stem}-ram.bin"), vm.bus.ram.bytes())?;
        self.media
            .artifact(directory, &format!("{stem}-vram.bin"), vm.bus.vdp.vram())?;
        self.media.artifact(
            directory,
            &format!("{stem}-halnote.sram"),
            vm.bus.firmware.sram().bytes(),
        )?;
        self.media.artifact(
            directory,
            &format!("{stem}-chipset.sram"),
            vm.bus.chipset.sram().bytes(),
        )?;
        self.media.artifact(
            directory,
            &format!("{stem}-rtc.nvram"),
            &vm.bus.rtc.battery_bytes(),
        )?;
        if let Some(image) = vm.bus.fdc.image() {
            self.media.artifact(
                directory,
                &format!("{stem}-disk.{}", if image.is_dmk() { "dmk" } else { "dsk" }),
                image.bytes(),
            )?;
        }
        for slot in 1..=2 {
            if let Some(cart) = vm.bus.cartridge(slot)
                && let Some(sram) = cart.sram()
            {
                let bytes = if cart.kind() == sony_msx::devices::cartridge::MapperKind::FmPac {
                    msx_disk_storage::PersistentFormat::FmPac
                        .encode(sram.bytes())
                        .map_err(|error| error.to_string())?
                } else {
                    sram.bytes().to_vec()
                };
                self.media
                    .artifact(directory, &format!("{stem}-cart{slot}.sram"), &bytes)?;
            }
        }
        if let Some(video) = &self.video {
            let mut png = Vec::new();
            sony_msx::diagnostics::image::write_png(
                &mut png,
                video.width,
                video.height,
                &video.pixels,
            )
            .map_err(|error| error.to_string())?;
            self.media
                .artifact(directory, &format!("{stem}-screen.png"), &png)?;
        }
        let mut events = String::new();
        if let Some(trace) = vm.bus.vdp.graphics_trace() {
            events.push_str(&format!(
                "VDP dropped={}\n{:#?}\n",
                trace.dropped(),
                trace.events()
            ));
        }
        if let Some(trace) = vm.bus.fdc.trace() {
            events.push_str(&format!(
                "FDC dropped={}\n{:#?}\n",
                trace.dropped(),
                trace.events()
            ));
        }
        if let Some(trace) = vm.bus.audio.trace() {
            events.push_str(&format!(
                "Audio dropped={}\n{:#?}\n",
                trace.dropped(),
                trace.events()
            ));
        }
        if let Some(trace) = vm.bus.peripherals.trace() {
            events.push_str(&format!(
                "Peripheral dropped={}\n{:#?}\n",
                trace.dropped(),
                trace.events()
            ));
        }
        for slot in 1..=2 {
            if let Some(trace) = vm.bus.cartridge(slot).and_then(|cart| cart.trace()) {
                events.push_str(&format!(
                    "Cartridge{slot} dropped={}\n{:#?}\n",
                    trace.dropped(),
                    trace.events()
                ));
            }
        }
        self.media
            .artifact(directory, &format!("{stem}-events.txt"), events.as_bytes())?;
        if let Some(capture) = vm.bus.audio.capture() {
            let mut wav = Vec::new();
            sony_msx::diagnostics::audio::write_wav(
                &mut wav,
                vm.bus.audio.sample_rate(),
                capture.samples(),
            )
            .map_err(|error| error.to_string())?;
            self.media
                .artifact(directory, &format!("{stem}-audio.wav"), &wav)?;
        }
        if let Some(trace) = self.cpu_trace.take() {
            self.last_cpu_trace = Some(trace.finish().map_err(|error| error.to_string())?);
            self.cpu_trace = Some(
                TraceWriter::new(
                    Vec::new(),
                    TraceConfig {
                        max_records: 20000,
                        bus: true,
                        ..Default::default()
                    },
                )
                .map_err(|error| error.to_string())?,
            );
        }
        if let Some(bytes) = &self.last_cpu_trace {
            self.media
                .artifact(directory, &format!("{stem}-cpu.tsv"), bytes)?;
        }
        self.state.status = format!("Capture written: {stem}");
        self.activity(ActivityLevel::Info, self.state.status.clone());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    mod scratch {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/support/temp_workspace.rs"
        ));
    }
    use scratch::TempWorkspace;

    fn runtime() -> (TempWorkspace, Runtime) {
        let scratch = TempWorkspace::new("session-unit");
        let mut config = SessionConfig::for_workspace(scratch.path().to_path_buf());
        config.auto_boot = false;
        config.start_paused = true;
        config.save_directory = scratch.join("artifacts/session-unit");
        config.bios_directory = scratch.join("local/bios");
        std::fs::create_dir_all(&config.bios_directory).unwrap();
        for (name, size) in BiosImages::FILES {
            std::fs::write(config.bios_directory.join(name), vec![0; size]).unwrap();
        }
        config.live_queue = Some(sony_msx::audio::live::PcmQueue::new(32).unwrap());
        let shared = Arc::new(Shared {
            snapshot: std::sync::RwLock::new(Arc::new(Snapshot::initial(&config))),
            input_epoch: std::sync::atomic::AtomicU64::new(0),
            finished: std::sync::atomic::AtomicBool::new(false),
            next_command_id: std::sync::atomic::AtomicU64::new(1),
        });
        let mut runtime = Runtime::new(config, shared).unwrap();
        runtime.machine = Some(
            Machine::new(BiosImages {
                bios: vec![0; 32768],
                extension: vec![0; 16384],
                disk: vec![0; 16384],
                kanji_driver: vec![0; 32768],
                music: vec![0; 16384],
                kanji_font: vec![0; 262144],
                firmware: vec![0; 1048576],
            })
            .unwrap(),
        );
        runtime.powered = true;
        (scratch, runtime)
    }
    #[test]
    fn picker_disk_boot_saves_and_removes_slot1_retains_slot2_and_boots_latest_disk_bytes_once() {
        use sony_msx::devices::cartridge::MapperKind;
        let (_scratch, mut runtime) = runtime();
        let directory = runtime.config.save_directory.clone();
        let first = directory.join("boot-first.dsk");
        let second = directory.join("boot-second.dsk");
        runtime
            .execute(Command::NewDisk720K {
                path: Some(first.clone()),
            })
            .unwrap();
        runtime
            .media
            .artifact(
                &directory,
                "boot-second.dsk",
                msx_disk_image::DiskImage::formatted_720k().bytes(),
            )
            .unwrap();
        for slot in 1..=2 {
            let rom = runtime
                .media
                .artifact(
                    &directory,
                    &format!("boot-cart{slot}.rom"),
                    &vec![slot; 16384],
                )
                .unwrap();
            runtime
                .execute(Command::MountCartridge {
                    slot,
                    path: rom,
                    kind: MapperKind::FmPac,
                })
                .unwrap();
            runtime
                .machine
                .as_mut()
                .unwrap()
                .bus
                .cartridge_mut(slot)
                .unwrap()
                .sram_mut()
                .unwrap()
                .write(3, 0x60 + slot);
        }
        runtime
            .machine
            .as_mut()
            .unwrap()
            .bus
            .fdc
            .image_mut()
            .unwrap()
            .write_sector(0, 0, 2, &[0xa5; 512])
            .unwrap();
        for _ in 0..20 {
            runtime.machine.as_mut().unwrap().step();
        }
        let old_cycles = runtime.cycles();
        let (_, carts) = runtime.media.snapshots(runtime.machine.as_ref());
        let saves = [
            carts[0].as_ref().unwrap().save_path.clone().unwrap(),
            carts[1].as_ref().unwrap().save_path.clone().unwrap(),
        ];
        runtime.command(Command::BootDiskQueue {
            paths: vec![first.clone(), second],
        });
        assert!(runtime.state.error.is_none());
        let vm = runtime.machine.as_ref().unwrap();
        assert_eq!((vm.cycles(), vm.frames(), vm.cpu.regs.pc), (0, 0, 0));
        assert!(old_cycles > 0 && runtime.powered && !runtime.paused);
        assert!(vm.bus.cartridge(1).is_none());
        assert_eq!(vm.bus.cartridge(2).unwrap().sram().unwrap().read(3), 0x62);
        assert!(!vm.bus.cartridge(2).unwrap().sram().unwrap().dirty());
        assert_eq!(
            vm.bus.fdc.image().unwrap().read_sector(0, 0, 2).unwrap(),
            &[0xa5; 512]
        );
        assert!(vm.bus.fdc.drive().write_protected());
        assert_eq!(runtime.media.disk_queue().active_index, Some(0));
        assert_eq!(runtime.media.disk_queue().entries.len(), 2);
        assert!(
            runtime
                .media
                .disk_queue()
                .entries
                .iter()
                .all(|entry| !entry.writable)
        );
        assert_eq!(std::fs::read(&saves[0]).unwrap()[19], 0x61);
        assert_eq!(std::fs::read(&saves[1]).unwrap()[19], 0x62);
        let saved = msx_disk_image::DiskImage::from_bytes(std::fs::read(first).unwrap()).unwrap();
        assert_eq!(saved.read_sector(0, 0, 2).unwrap(), &[0xa5; 512]);
        for _ in 0..20 {
            runtime.machine.as_mut().unwrap().step();
        }
        let cycles = runtime.cycles();
        runtime.execute(Command::CycleDisk { delta: 1 }).unwrap();
        assert_eq!(
            runtime.cycles(),
            cycles,
            "ordinary disk cycling never reboots"
        );
    }
    #[test]
    fn rejected_picker_disk_boot_preserves_cpu_queue_and_cartridges_until_retry() {
        use sony_msx::devices::cartridge::MapperKind;
        let (_scratch, mut runtime) = runtime();
        let directory = runtime.config.save_directory.clone();
        let first = directory.join("keep.dsk");
        runtime
            .execute(Command::NewDisk720K {
                path: Some(first.clone()),
            })
            .unwrap();
        let rom = runtime
            .media
            .artifact(&directory, "keep.rom", &vec![0; 16384])
            .unwrap();
        runtime
            .execute(Command::MountCartridge {
                slot: 1,
                path: rom,
                kind: MapperKind::FmPac,
            })
            .unwrap();
        runtime
            .machine
            .as_mut()
            .unwrap()
            .bus
            .cartridge_mut(1)
            .unwrap()
            .sram_mut()
            .unwrap()
            .write(0, 0x5a);
        for _ in 0..20 {
            runtime.machine.as_mut().unwrap().step();
        }
        let before = runtime.machine.as_ref().unwrap().cpu.regs;
        let cycles = runtime.cycles();
        let queue = runtime.media.disk_queue();
        for paths in [Vec::new(), vec![directory.join("missing.dsk")]] {
            runtime.command(Command::BootDiskQueue { paths });
            assert!(runtime.state.error.is_some());
            assert_eq!(runtime.machine.as_ref().unwrap().cpu.regs, before);
            assert_eq!(runtime.cycles(), cycles);
            assert_eq!(runtime.media.disk_queue(), queue);
            assert!(
                runtime
                    .machine
                    .as_ref()
                    .unwrap()
                    .bus
                    .cartridge(1)
                    .unwrap()
                    .sram()
                    .unwrap()
                    .dirty()
            );
            assert!(runtime.paused && runtime.powered);
        }
        let (_, carts) = runtime.media.snapshots(runtime.machine.as_ref());
        let save = carts[0]
            .as_ref()
            .unwrap()
            .save_path
            .as_ref()
            .unwrap()
            .clone();
        std::fs::write(&save, b"concurrent creator").unwrap();
        runtime.command(Command::BootDiskQueue {
            paths: vec![first.clone()],
        });
        assert!(runtime.state.error.is_some());
        assert_eq!(runtime.machine.as_ref().unwrap().cpu.regs, before);
        assert_eq!(runtime.cycles(), cycles);
        assert_eq!(runtime.media.disk_queue(), queue);
        assert!(
            runtime
                .machine
                .as_ref()
                .unwrap()
                .bus
                .cartridge(1)
                .unwrap()
                .sram()
                .unwrap()
                .dirty()
        );
        std::fs::remove_file(&save).unwrap(); // Only this test's conflicting file.

        let vm = runtime.machine.as_mut().unwrap();
        vm.bus.fdc.write(5, 0x80, cycles);
        vm.bus.fdc.write(0, 0x80, cycles);
        assert!(vm.bus.fdc.snapshot().busy);
        runtime.command(Command::BootDiskQueue {
            paths: vec![first.clone()],
        });
        assert!(runtime.state.error.is_some());
        assert!(runtime.machine.as_ref().unwrap().bus.fdc.snapshot().busy);
        assert_eq!(runtime.cycles(), cycles);
        assert!(!save.exists(), "BUSY rejection precedes old battery save");
        runtime
            .machine
            .as_mut()
            .unwrap()
            .bus
            .fdc
            .write(0, 0xd0, cycles);
        let bios = runtime.config.bios_directory.join(BiosImages::FILES[0].0);
        let parked = bios.with_extension("held");
        std::fs::rename(&bios, &parked).unwrap();
        runtime.command(Command::BootDiskQueue {
            paths: vec![first.clone()],
        });
        assert!(runtime.state.error.is_some());
        assert_eq!(runtime.cycles(), cycles);
        assert_eq!(runtime.media.disk_queue(), queue);
        assert!(!save.exists());
        std::fs::rename(parked, bios).unwrap();
        runtime.command(Command::BootDiskQueue { paths: vec![first] });
        assert!(runtime.state.error.is_none());
        assert!(runtime.machine.as_ref().unwrap().bus.cartridge(1).is_none());
        assert_eq!(std::fs::read(save).unwrap()[16], 0x5a);
    }
    #[test]
    fn public_tracked_shutdown_publishes_its_receipt_before_the_worker_finishes() {
        struct Worker(crate::SessionHandle);
        impl Drop for Worker {
            fn drop(&mut self) {
                let until = Instant::now() + Duration::from_secs(5);
                while !self.0.is_finished() && Instant::now() < until {
                    let _ = self.0.send(Command::Shutdown { discard: true });
                    std::thread::sleep(Duration::from_millis(2));
                }
                let _ = self.0.join_finished();
            }
        }
        let (_scratch, runtime) = runtime();
        let worker = Worker(crate::SessionHandle::spawn(runtime.config.clone()).unwrap());
        let failure = worker.0.send_tracked(Command::SetSpeed(0)).unwrap();
        worker.0.send(Command::SetSpeed(100)).unwrap();
        let release = worker.0.send_tracked(Command::ReleaseInput).unwrap();
        let shutdown = worker
            .0
            .send_tracked(Command::Shutdown { discard: false })
            .unwrap();
        assert!(failure != release && release != shutdown && shutdown != failure);
        let until = Instant::now() + Duration::from_secs(5);
        while !worker.0.is_finished() {
            assert!(Instant::now() < until, "tracked shutdown must complete");
            std::thread::sleep(Duration::from_millis(2));
        }
        let snapshot = worker.0.snapshot();
        assert!(snapshot.shutdown_complete);
        assert!(
            snapshot.error.is_none(),
            "untracked successful command clears global error"
        );
        for (id, success) in [(failure, false), (release, true), (shutdown, true)] {
            let result = snapshot
                .command_results
                .iter()
                .find(|item| item.id == id)
                .expect("every accepted tracked operation has its own receipt");
            assert_eq!(result.result.is_ok(), success);
        }
    }
    #[test]
    fn tracked_results_are_exact_bounded_and_cancelled_input_is_acknowledged() {
        let (_scratch, mut runtime) = runtime();
        runtime.envelope(Envelope {
            epoch: 0,
            id: Some(CommandId(1)),
            command: Command::SetSpeed(0),
        });
        let failure = runtime.state.command_results[0].clone();
        assert!(failure.result.is_err());
        runtime.command(Command::SetPaused(true)); // Preserves sticky global error.
        runtime.envelope(Envelope {
            epoch: 0,
            id: Some(CommandId(2)),
            command: Command::SetPaused(false),
        });
        assert!(runtime.state.error.is_some());
        assert_eq!(runtime.state.command_results[1].result, Ok(()));
        runtime.command(Command::SetSpeed(100)); // Clears global error only.
        assert!(runtime.state.error.is_none());
        assert_eq!(runtime.state.command_results[0], failure);
        runtime.shared.input_epoch.fetch_add(1, Ordering::AcqRel);
        runtime.envelope(Envelope {
            epoch: 0,
            id: Some(CommandId(3)),
            command: Command::Key {
                row: 8,
                column: 0,
                pressed: true,
            },
        });
        assert!(runtime.state.command_results[2].result.is_err());
        assert_eq!(runtime.machine.as_ref().unwrap().bus.keyboard.row(8), 0xff);
        for id in 4..=40 {
            runtime.envelope(Envelope {
                epoch: 1,
                id: Some(CommandId(id)),
                command: Command::SetSpeed(100),
            });
        }
        assert_eq!(runtime.state.command_results.len(), MAX_COMMAND_RESULTS);
        assert_eq!(
            runtime.state.command_results.first().unwrap().id,
            CommandId(9)
        );
        assert_eq!(
            runtime.state.command_results.last().unwrap().id,
            CommandId(40)
        );
        assert!(
            runtime
                .state
                .command_results
                .iter()
                .all(|receipt| receipt.result.is_ok())
        );
    }
    #[test]
    fn rejected_new_disk_leaves_no_file_and_can_retry_after_outgoing_save_is_repaired() {
        let (_scratch, mut runtime) = runtime();
        let old = runtime.config.save_directory.join("outgoing.dsk");
        let new = runtime.config.save_directory.join("candidate.dsk");
        runtime
            .execute(Command::NewDisk720K {
                path: Some(old.clone()),
            })
            .unwrap();
        let baseline = std::fs::read(&old).unwrap();
        runtime
            .machine
            .as_mut()
            .unwrap()
            .bus
            .fdc
            .image_mut()
            .unwrap()
            .write_sector(0, 0, 2, &[0x5a; 512])
            .unwrap();
        std::fs::write(&old, vec![0xa5; baseline.len()]).unwrap();
        let cycles = runtime.cycles();
        runtime.command(Command::NewDisk720K {
            path: Some(new.clone()),
        });
        assert!(runtime.state.error.is_some());
        assert!(
            !new.exists(),
            "rejected replacement must not reserve the new filename"
        );
        assert_eq!(runtime.cycles(), cycles);
        assert!(
            runtime
                .machine
                .as_ref()
                .unwrap()
                .bus
                .fdc
                .image()
                .unwrap()
                .is_dirty()
        );
        assert_eq!(
            runtime
                .state
                .disk
                .as_ref()
                .unwrap()
                .path
                .canonicalize()
                .unwrap(),
            old.canonicalize().unwrap()
        );
        std::fs::write(&old, baseline).unwrap();
        runtime.command(Command::NewDisk720K {
            path: Some(new.clone()),
        });
        assert!(runtime.state.error.is_none());
        assert_eq!(
            runtime
                .state
                .disk
                .as_ref()
                .unwrap()
                .path
                .canonicalize()
                .unwrap(),
            new.canonicalize().unwrap()
        );
        let saved = msx_disk_image::DiskImage::from_bytes(std::fs::read(&old).unwrap()).unwrap();
        assert_eq!(saved.read_sector(0, 0, 2).unwrap(), &[0x5a; 512]);

        let busy_candidate = runtime.config.save_directory.join("busy-candidate.dsk");
        let vm = runtime.machine.as_mut().unwrap();
        let now = vm.cycles();
        vm.bus.fdc.write(5, 0x80, now);
        vm.bus.fdc.write(0, 0x80, now);
        assert!(vm.bus.fdc.snapshot().busy);
        runtime.command(Command::NewDisk720K {
            path: Some(busy_candidate.clone()),
        });
        assert!(runtime.state.error.is_some());
        assert!(!busy_candidate.exists());
        assert_eq!(
            runtime
                .state
                .disk
                .as_ref()
                .unwrap()
                .path
                .canonicalize()
                .unwrap(),
            new.canonicalize().unwrap()
        );
        assert!(runtime.state.disk.as_ref().unwrap().busy);
    }
    #[test]
    fn failed_power_off_preserves_all_input_sources_and_success_releases_them_after_save() {
        use sony_msx::devices::cartridge::MapperKind;
        let (_scratch, mut runtime) = runtime();
        let directory = runtime.config.save_directory.clone();
        let rom = runtime
            .media
            .artifact(&directory, "power.rom", &vec![0; 16384])
            .unwrap();
        runtime
            .execute(Command::MountCartridge {
                slot: 1,
                path: rom,
                kind: MapperKind::FmPac,
            })
            .unwrap();
        runtime
            .machine
            .as_mut()
            .unwrap()
            .bus
            .cartridge_mut(1)
            .unwrap()
            .sram_mut()
            .unwrap()
            .write(7, 0x12);
        let (_, carts) = runtime.media.snapshots(runtime.machine.as_ref());
        let save = carts[0]
            .as_ref()
            .unwrap()
            .save_path
            .as_ref()
            .unwrap()
            .clone();
        std::fs::write(&save, b"concurrent test file").unwrap();
        runtime.paused = false;
        runtime
            .execute(Command::Key {
                row: 6,
                column: 0,
                pressed: true,
            })
            .unwrap();
        runtime.execute(Command::TypeText("+".into())).unwrap();
        runtime.tick_script();
        runtime.boot_control_until = Some(900);
        runtime.apply_keyboard();
        runtime.step_frame = Some(7);
        runtime.config.live_queue.as_ref().unwrap().push(123);
        let before = runtime.machine.as_ref().unwrap().cpu.regs;
        let row = runtime.machine.as_ref().unwrap().bus.keyboard.row(6);
        let pcm = runtime.config.live_queue.as_ref().unwrap().metrics();
        runtime.command(Command::PowerOff);
        assert!(runtime.powered && !runtime.paused && runtime.script.is_some());
        assert_eq!(runtime.machine.as_ref().unwrap().cpu.regs, before);
        assert_eq!(runtime.machine.as_ref().unwrap().bus.keyboard.row(6), row);
        assert_eq!(runtime.boot_control_until, Some(900));
        assert_eq!(runtime.step_frame, Some(7));
        assert_eq!(
            runtime
                .config
                .live_queue
                .as_ref()
                .unwrap()
                .metrics()
                .flushes,
            pcm.flushes
        );
        assert!(runtime.state.error.is_some());
        std::fs::remove_file(save).unwrap(); // Exactly the concurrent test file.
        runtime.command(Command::PowerOff);
        assert!(!runtime.powered && runtime.script.is_none());
        assert!(runtime.boot_control_until.is_none() && runtime.step_frame.is_none());
        assert_eq!(runtime.machine.as_ref().unwrap().bus.keyboard.row(6), 0xff);
        assert_eq!(
            runtime.config.live_queue.as_ref().unwrap().metrics().queued,
            0
        );
        let cycles = runtime.cycles();
        assert!(!runtime.advance());
        assert_eq!(runtime.cycles(), cycles);
    }
    #[test]
    fn typed_chords_cannot_release_physical_shift_and_pause_releases_all_sources() {
        let (_scratch, mut runtime) = runtime();
        runtime.paused = false;
        runtime
            .execute(Command::Key {
                row: 6,
                column: 0,
                pressed: true,
            })
            .unwrap();
        runtime.execute(Command::TypeText("+".into())).unwrap();
        runtime.tick_script();
        assert_eq!(runtime.machine.as_ref().unwrap().bus.keyboard.row(6) & 1, 0);
        while runtime.machine.as_ref().unwrap().frames() < 3 {
            runtime.machine.as_mut().unwrap().step();
        }
        runtime.tick_script(); // The injected SHIFT releases; the physical hold remains.
        assert_eq!(runtime.machine.as_ref().unwrap().bus.keyboard.row(6) & 1, 0);
        runtime
            .execute(Command::Key {
                row: 6,
                column: 0,
                pressed: false,
            })
            .unwrap();
        assert_eq!(runtime.machine.as_ref().unwrap().bus.keyboard.row(6) & 1, 1);
        runtime
            .execute(Command::Joystick {
                port: 1,
                state: JoystickState {
                    up: true,
                    ..Default::default()
                },
            })
            .unwrap();
        runtime.config.live_queue.as_ref().unwrap().push(123);
        runtime.execute(Command::SetPaused(true)).unwrap();
        assert!(runtime.script.is_none());
        assert!(runtime.keys.iter().flatten().all(|pressed| !*pressed));
        assert_eq!(runtime.machine.as_ref().unwrap().bus.keyboard.row(6), 0xff);
        assert_eq!(
            runtime
                .machine
                .as_ref()
                .unwrap()
                .bus
                .peripherals
                .joystick()
                .port(0),
            Some(JoystickState::default())
        );
        assert_eq!(
            runtime.config.live_queue.as_ref().unwrap().metrics().queued,
            0
        );
    }
    #[test]
    fn queued_typing_waits_for_resume_and_input_epoch_cancels_stale_presses() {
        let (_scratch, mut runtime) = runtime();
        runtime.execute(Command::TypeText("+".into())).unwrap();
        assert!(!runtime.advance());
        assert_eq!(runtime.cycles(), 0);
        assert_eq!(runtime.machine.as_ref().unwrap().bus.keyboard.row(1), 0xff);
        runtime.execute(Command::SetPaused(false)).unwrap();
        runtime.tick_script();
        assert_eq!(
            runtime.machine.as_ref().unwrap().bus.keyboard.row(1) & 0x80,
            0
        );
        runtime.shared.input_epoch.fetch_add(1, Ordering::AcqRel);
        runtime.envelope(Envelope {
            epoch: 0,
            id: None,
            command: Command::Key {
                row: 8,
                column: 0,
                pressed: true,
            },
        });
        assert!(runtime.script.is_none());
        assert_eq!(runtime.machine.as_ref().unwrap().bus.keyboard.row(8), 0xff);
        assert_eq!(runtime.machine.as_ref().unwrap().bus.keyboard.row(6), 0xff);
    }

    #[test]
    fn urgent_release_cancels_visible_physical_taps_and_all_ordered_pending_edges() {
        let (_scratch, mut runtime) = runtime();
        runtime.paused = false;
        for (row, column, pressed) in [(2, 6, true), (2, 6, false), (6, 0, true), (6, 0, false)] {
            runtime
                .execute(Command::Key {
                    row,
                    column,
                    pressed,
                })
                .unwrap();
        }
        assert_eq!(
            runtime.machine.as_ref().unwrap().bus.keyboard.row(2) & 0x40,
            0
        );
        // This modifier is behind the letter's release barrier, so it has not
        // become visible yet. Urgent focus loss must cancel it too.
        assert_eq!(runtime.machine.as_ref().unwrap().bus.keyboard.row(6), 0xff);
        for _ in 0..100 {
            runtime.tick_physical();
        }
        assert_eq!(
            runtime.machine.as_ref().unwrap().bus.keyboard.row(2) & 0x40,
            0
        );
        runtime.shared.input_epoch.fetch_add(1, Ordering::AcqRel);
        runtime.release_epoch();
        assert!(runtime.keys.iter().flatten().all(|pressed| !pressed));
        while runtime.machine.as_ref().unwrap().frames() < 6 {
            runtime.machine.as_mut().unwrap().step();
        }
        runtime.tick_physical();
        assert_eq!(runtime.machine.as_ref().unwrap().bus.keyboard.row(2), 0xff);
        assert_eq!(runtime.machine.as_ref().unwrap().bus.keyboard.row(6), 0xff);
    }

    #[test]
    fn shutdown_acknowledges_attempts_instead_of_stale_errors_or_periodic_revisions() {
        use sony_msx::devices::cartridge::MapperKind;
        let (_scratch, mut runtime) = runtime();
        let directory = runtime.config.save_directory.clone();
        let path = runtime
            .media
            .artifact(&directory, "candidate.rom", &vec![0; 16384])
            .unwrap();
        runtime
            .execute(Command::MountCartridge {
                slot: 1,
                path,
                kind: MapperKind::FmPac,
            })
            .unwrap();
        runtime
            .machine
            .as_mut()
            .unwrap()
            .bus
            .cartridge_mut(1)
            .unwrap()
            .sram_mut()
            .unwrap()
            .write(7, 0x12);
        let (_, carts) = runtime.media.snapshots(runtime.machine.as_ref());
        let save = carts[0]
            .as_ref()
            .unwrap()
            .save_path
            .as_ref()
            .unwrap()
            .clone();
        std::fs::write(&save, b"outside modification").unwrap();
        runtime.state.error = Some("An old operation failed".into());
        let revision = runtime.state.revision;
        runtime.publish();
        assert!(runtime.state.revision > revision);
        assert_eq!(runtime.state.shutdown_attempt, 0);
        assert!(runtime.state.shutdown_error.is_none());

        runtime.command(Command::Shutdown { discard: false });
        assert_eq!(runtime.state.shutdown_attempt, 1);
        assert!(runtime.state.shutdown_error.is_some());
        assert!(!runtime.state.shutdown_complete);
        assert!(runtime.machine.is_some() && runtime.paused);
        assert!(
            runtime
                .machine
                .as_ref()
                .unwrap()
                .bus
                .cartridge(1)
                .unwrap()
                .sram()
                .unwrap()
                .dirty()
        );
        let failure = runtime.state.shutdown_error.clone();
        runtime.command(Command::SetPaused(false));
        runtime.command(Command::Key {
            row: 6,
            column: 0,
            pressed: false,
        });
        assert_eq!(runtime.state.error, failure);
        assert_eq!(runtime.state.shutdown_error, failure);
        assert_eq!(runtime.state.shutdown_attempt, 1);
        runtime.publish();
        assert_eq!(runtime.state.shutdown_attempt, 1);

        std::fs::remove_file(&save).unwrap(); // Repair only the known test fixture.
        runtime.command(Command::Shutdown { discard: false });
        assert_eq!(runtime.state.shutdown_attempt, 2);
        assert!(runtime.state.shutdown_error.is_none());
        assert!(runtime.state.shutdown_complete);
        let bytes = std::fs::read(save).unwrap();
        assert_eq!(&bytes[..16], b"PAC2 BACKUP DATA");
        assert_eq!(bytes[16 + 7], 0x12);
    }

    #[test]
    fn writable_copy_of_the_mounted_disk_includes_current_dirty_guest_bytes() {
        let (_scratch, mut runtime) = runtime();
        let source = runtime.config.save_directory.join("source.dsk");
        runtime
            .media
            .new_disk(runtime.machine.as_mut().unwrap(), Some(&source))
            .unwrap();
        runtime
            .machine
            .as_mut()
            .unwrap()
            .bus
            .fdc
            .image_mut()
            .unwrap()
            .write_sector(0, 0, 1, &[0x5a; 512])
            .unwrap();
        assert_ne!(&std::fs::read(&source).unwrap()[..512], &[0x5a; 512]);
        let copied = runtime
            .media
            .import_disk(runtime.machine.as_mut().unwrap(), &source, true)
            .unwrap();
        assert_ne!(copied, source);
        assert_eq!(&std::fs::read(&source).unwrap()[..512], &[0x5a; 512]);
        assert_eq!(&std::fs::read(&copied).unwrap()[..512], &[0x5a; 512]);
        let mounted = runtime.machine.as_ref().unwrap().bus.fdc.image().unwrap();
        assert_eq!(mounted.read_sector(0, 0, 1).unwrap(), &[0x5a; 512]);
        assert!(!mounted.is_dirty());
    }

    #[test]
    fn explicit_cartridge_play_resumes_after_commit_from_pause_or_off_but_ordinary_mount_does_not()
    {
        let (_scratch, mut runtime) = runtime();
        let path = playable_rom(&mut runtime, "play-fixed.rom");
        runtime.command(Command::MountCartridgeAuto {
            slot: 1,
            path: path.clone(),
        });
        assert!(runtime.state.error.is_none() && runtime.paused);
        runtime.command(Command::PlayCartridgeAuto { path: path.clone() });
        assert!(runtime.state.error.is_none() && runtime.powered && !runtime.paused);
        assert_eq!(
            (runtime.cycles(), runtime.machine.as_ref().unwrap().frames()),
            (0, 0)
        );
        runtime.execute(Command::SetPaused(true)).unwrap();
        runtime.execute(Command::PowerOff).unwrap();
        assert!(!runtime.powered);
        runtime.command(Command::PlayCartridgeAuto { path });
        assert!(runtime.state.error.is_none() && runtime.powered && !runtime.paused);
        assert_eq!(
            (
                runtime.cycles(),
                runtime.machine.as_ref().unwrap().cpu.regs.pc
            ),
            (0, 0)
        );
    }
    #[test]
    fn ambiguous_play_retains_pause_until_matching_choice_and_cancel_removes_play_intent() {
        use sony_msx::devices::cartridge::MapperKind;
        let (_scratch, mut runtime) = runtime();
        let directory = runtime.config.save_directory.clone();
        let ambiguous = runtime
            .media
            .artifact(&directory, "play-ambiguous.rom", &vec![0; 131072])
            .unwrap();
        let other = playable_rom(&mut runtime, "other-fixed.rom");
        for _ in 0..20 {
            runtime.machine.as_mut().unwrap().step();
        }
        let before = runtime.machine.as_ref().unwrap().cpu.regs;
        let cycles = runtime.cycles();
        runtime.command(Command::PlayCartridgeAuto {
            path: ambiguous.clone(),
        });
        assert!(runtime.state.error.is_none() && runtime.state.pending_cartridge_choice.is_some());
        assert!(runtime.paused);
        assert_eq!(runtime.cycles(), cycles);
        assert_eq!(runtime.machine.as_ref().unwrap().cpu.regs, before);
        runtime.command(Command::DismissCartridgeChoice);
        runtime.command(Command::MountCartridge {
            slot: 1,
            path: ambiguous.clone(),
            kind: MapperKind::Ascii16,
        });
        assert!(
            runtime.state.error.is_none() && runtime.paused,
            "cancelled Play must become an ordinary mount"
        );

        runtime.command(Command::PlayCartridgeAuto {
            path: ambiguous.clone(),
        });
        runtime.command(Command::MountCartridge {
            slot: 1,
            path: other,
            kind: MapperKind::Normal,
        });
        assert!(
            runtime.state.error.is_none() && runtime.paused,
            "another ROM does not inherit Play intent"
        );
        runtime.execute(Command::PowerOff).unwrap();
        runtime.command(Command::PlayCartridgeAuto {
            path: ambiguous.clone(),
        });
        assert!(!runtime.powered && runtime.paused);
        runtime.command(Command::MountCartridge {
            slot: 1,
            path: ambiguous.clone(),
            kind: MapperKind::Normal,
        });
        assert!(runtime.state.error.is_some() && !runtime.powered && runtime.paused);
        assert!(
            runtime.state.pending_cartridge_choice.is_some(),
            "invalid profile keeps the choice retryable"
        );
        runtime.command(Command::MountCartridge {
            slot: 1,
            path: ambiguous,
            kind: MapperKind::Ascii16,
        });
        assert!(runtime.state.error.is_none() && runtime.powered && !runtime.paused);
        assert!(runtime.state.pending_cartridge_choice.is_none());
    }
    #[test]
    fn failed_play_validation_or_save_keeps_the_paused_old_machine_and_retry_resumes() {
        use sony_msx::devices::cartridge::MapperKind;
        let (_scratch, mut runtime) = runtime();
        let directory = runtime.config.save_directory.clone();
        let old_path = runtime
            .media
            .artifact(&directory, "play-old.rom", &vec![0; 16384])
            .unwrap();
        runtime
            .execute(Command::MountCartridge {
                slot: 1,
                path: old_path,
                kind: MapperKind::FmPac,
            })
            .unwrap();
        runtime
            .machine
            .as_mut()
            .unwrap()
            .bus
            .cartridge_mut(1)
            .unwrap()
            .sram_mut()
            .unwrap()
            .write(0, 0x52);
        for _ in 0..20 {
            runtime.machine.as_mut().unwrap().step();
        }
        let before = runtime.machine.as_ref().unwrap().cpu.regs;
        let cycles = runtime.cycles();
        let (_, carts) = runtime.media.snapshots(runtime.machine.as_ref());
        let save = carts[0].as_ref().unwrap().save_path.clone().unwrap();
        let play = playable_rom(&mut runtime, "play-new.rom");
        std::fs::write(&save, b"concurrent creator").unwrap();
        for path in [directory.join("missing.rom"), play.clone()] {
            runtime.command(Command::PlayCartridgeAuto { path });
            assert!(runtime.state.error.is_some() && runtime.paused && runtime.powered);
            assert_eq!(runtime.cycles(), cycles);
            assert_eq!(runtime.machine.as_ref().unwrap().cpu.regs, before);
            let cart = runtime.machine.as_ref().unwrap().bus.cartridge(1).unwrap();
            assert_eq!(cart.kind(), MapperKind::FmPac);
            assert!(cart.sram().unwrap().dirty());
            assert_eq!(cart.sram().unwrap().read(0), 0x52);
        }
        std::fs::remove_file(&save).unwrap(); // Only this fixture's conflicting file.
        runtime.command(Command::PlayCartridgeAuto { path: play });
        assert!(runtime.state.error.is_none() && !runtime.paused && runtime.powered);
        assert_eq!(std::fs::read(save).unwrap()[16], 0x52);
    }
    fn playable_rom(runtime: &mut Runtime, name: &str) -> PathBuf {
        let mut bytes = vec![0; 32768];
        bytes[..4].copy_from_slice(&[b'A', b'B', 0x10, 0x40]);
        bytes[0x10] = 0xc9;
        runtime
            .media
            .artifact(&runtime.config.save_directory, name, &bytes)
            .unwrap()
    }
    #[test]
    fn automatic_cartridge_mount_records_the_actual_kind_and_evidence() {
        use sony_msx::devices::cartridge::MapperKind;
        let (_scratch, mut runtime) = runtime();
        let mut bytes = vec![0; 32768];
        bytes[..4].copy_from_slice(&[b'A', b'B', 0x10, 0x40]);
        bytes[0x10] = 0xc9;
        let path = runtime
            .media
            .artifact(&runtime.config.save_directory, "fixed.rom", &bytes)
            .unwrap();
        runtime.command(Command::MountCartridgeAuto {
            slot: 2,
            path: path.clone(),
        });
        assert!(runtime.state.error.is_none(), "{:?}", runtime.state.error);
        assert!(runtime.state.pending_cartridge_choice.is_none());
        let cart = runtime.state.cartridges[1].as_ref().unwrap();
        assert_eq!(cart.path, path);
        assert_eq!(cart.kind, MapperKind::Normal);
        let report = cart.detection.as_ref().unwrap();
        assert_eq!(report.decision, DetectionDecision::Automatic(cart.kind));
        assert!(!report.evidence.is_empty());
        assert!(
            runtime
                .state
                .activity
                .last()
                .unwrap()
                .message
                .contains("Normal")
        );
        assert_eq!(
            runtime
                .machine
                .as_ref()
                .unwrap()
                .bus
                .cartridge(2)
                .unwrap()
                .peek(0x4000),
            b'A'
        );
    }

    #[test]
    fn ambiguous_cartridge_choice_does_not_save_or_replace_the_live_dirty_cartridge() {
        use sony_msx::devices::cartridge::MapperKind;
        let (_scratch, mut runtime) = runtime();
        let directory = runtime.config.save_directory.clone();
        let old_path = runtime
            .media
            .artifact(&directory, "existing.rom", &vec![0; 16384])
            .unwrap();
        runtime
            .execute(Command::MountCartridge {
                slot: 1,
                path: old_path.clone(),
                kind: MapperKind::FmPac,
            })
            .unwrap();
        runtime
            .machine
            .as_mut()
            .unwrap()
            .bus
            .cartridge_mut(1)
            .unwrap()
            .sram_mut()
            .unwrap()
            .write(31, 0x5a);
        let (_, previous) = runtime.media.snapshots(runtime.machine.as_ref());
        let save = previous[0].as_ref().unwrap().save_path.clone().unwrap();
        assert!(!save.exists());
        let ambiguous = runtime
            .media
            .artifact(&directory, "ambiguous.rom", &vec![0; 131072])
            .unwrap();
        runtime.command(Command::MountCartridgeAuto {
            slot: 1,
            path: ambiguous.clone(),
        });
        assert!(runtime.state.error.is_none(), "{:?}", runtime.state.error);
        let choice = runtime.state.pending_cartridge_choice.as_ref().unwrap();
        assert_eq!(choice.slot, 1);
        assert_eq!(choice.path, ambiguous);
        assert_eq!(choice.report.decision, DetectionDecision::NeedsChoice);
        assert!(!choice.report.candidates.is_empty());
        assert_eq!(runtime.state.cartridges[0].as_ref().unwrap().path, old_path);
        assert!(runtime.state.cartridges[0].as_ref().unwrap().dirty);
        assert!(!save.exists(), "analysis must not flush mounted SRAM");

        // The file may change while the picker is open. Manual confirmation
        // must re-read and revalidate instead of trusting the old report.
        std::fs::write(&ambiguous, [0, 1, 2]).unwrap();
        runtime.command(Command::MountCartridge {
            slot: 1,
            path: ambiguous.clone(),
            kind: MapperKind::Generic8k,
        });
        assert!(runtime.state.error.is_some());
        assert!(runtime.state.pending_cartridge_choice.is_some());
        assert!(!save.exists());
        assert!(runtime.state.cartridges[0].as_ref().unwrap().dirty);
        runtime.command(Command::DismissCartridgeChoice);
        assert!(runtime.state.pending_cartridge_choice.is_none());
        assert_eq!(runtime.state.cartridges[0].as_ref().unwrap().path, old_path);
        assert!(!save.exists());

        std::fs::write(&ambiguous, vec![0; 131072]).unwrap();
        runtime.command(Command::MountCartridgeAuto {
            slot: 1,
            path: ambiguous.clone(),
        });
        runtime.command(Command::MountCartridge {
            slot: 1,
            path: ambiguous,
            kind: MapperKind::Generic8k,
        });
        assert!(runtime.state.error.is_none(), "{:?}", runtime.state.error);
        assert!(runtime.state.pending_cartridge_choice.is_none());
        assert_eq!(
            runtime.state.cartridges[0].as_ref().unwrap().kind,
            MapperKind::Generic8k
        );
        assert!(
            runtime.state.cartridges[0]
                .as_ref()
                .unwrap()
                .detection
                .is_none()
        );
        let saved = std::fs::read(save).unwrap();
        assert_eq!(&saved[..16], b"PAC2 BACKUP DATA");
        assert_eq!(saved[16 + 31], 0x5a);
    }

    #[test]
    fn malformed_and_oversized_auto_candidates_retain_current_media() {
        use sony_msx::devices::cartridge::MapperKind;
        let (_scratch, mut runtime) = runtime();
        let directory = runtime.config.save_directory.clone();
        let old = runtime
            .media
            .artifact(&directory, "mounted.rom", &vec![0x5a; 16384])
            .unwrap();
        runtime.command(Command::MountCartridge {
            slot: 1,
            path: old.clone(),
            kind: MapperKind::Normal,
        });
        let malformed = runtime
            .media
            .artifact(&directory, "malformed.rom", &[1, 2, 3])
            .unwrap();
        runtime.command(Command::MountCartridgeAuto {
            slot: 1,
            path: malformed,
        });
        assert!(runtime.state.error.is_some());
        assert!(runtime.state.pending_cartridge_choice.is_none());
        assert_eq!(runtime.state.cartridges[0].as_ref().unwrap().path, old);

        let large = directory.join("oversized.rom");
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&large)
            .unwrap();
        file.set_len(4194305).unwrap();
        drop(file);
        runtime.command(Command::MountCartridgeAuto {
            slot: 1,
            path: large,
        });
        assert!(runtime.state.error.as_ref().unwrap().contains("4194304"));
        assert_eq!(
            runtime
                .machine
                .as_ref()
                .unwrap()
                .bus
                .cartridge(1)
                .unwrap()
                .peek(0x4000),
            0x5a
        );
        assert_eq!(runtime.state.cartridges[0].as_ref().unwrap().path, old);
    }

    #[test]
    fn published_device_indicators_preserve_hardware_leds_across_transport_pause() {
        use sony_msx::bus::Bus;
        let (_scratch, mut runtime) = runtime();
        let vm = runtime.machine.as_mut().unwrap();
        vm.bus.output(0xab, 0x82);
        vm.bus.output(0xa0, 15);
        vm.bus.output(0xa1, 0x80);
        runtime.publish();
        assert!(runtime.state.paused && runtime.state.devices.caps_led);
        assert!(!runtime.state.devices.kana_led);
        let before = Arc::clone(&runtime.shared.snapshot.read().unwrap());
        runtime.execute(Command::SetPaused(false)).unwrap();
        runtime.publish();
        assert!(!runtime.state.paused);
        assert_eq!(runtime.state.devices, before.devices);

        let vm = runtime.machine.as_mut().unwrap();
        vm.bus.output(0xab, 0x0d); // BSR set C6 -> CAPS off.
        vm.bus.output(0xa1, 0x00); // PSG B7 low -> KANA on.
        runtime.publish();
        assert!(!runtime.state.devices.caps_led && runtime.state.devices.kana_led);
        assert!(before.devices.caps_led && !before.devices.kana_led);
        runtime.execute(Command::SetPaused(true)).unwrap();
        runtime.publish();
        assert!(!runtime.state.devices.caps_led && runtime.state.devices.kana_led);
    }

    fn init_rom(marker: u8) -> Vec<u8> {
        let mut rom = vec![0; 32768];
        rom[..4].copy_from_slice(&[b'A', b'B', 0x10, 0x40]);
        rom[0x10..0x16].copy_from_slice(&[0x3e, marker, 0x32, 0x23, 0xc1, 0xc9]);
        rom
    }
    fn run_to_halt(runtime: &mut Runtime) {
        let machine = runtime.machine.as_mut().unwrap();
        for _ in 0..1000 {
            machine.step();
            if machine.cpu.halted {
                return;
            }
        }
        panic!("fixture BIOS did not return from cartridge INIT");
    }

    #[test]
    fn successful_cartridge_insert_cold_boots_and_preserves_other_media_and_battery_bytes() {
        use sony_msx::devices::cartridge::MapperKind;
        let (_scratch, mut runtime) = runtime();
        let directory = runtime.config.save_directory.clone();
        let other = runtime
            .media
            .artifact(&directory, "other.rom", &vec![0; 16384])
            .unwrap();
        runtime
            .execute(Command::MountCartridge {
                slot: 2,
                path: other,
                kind: MapperKind::FmPac,
            })
            .unwrap();
        runtime
            .machine
            .as_mut()
            .unwrap()
            .bus
            .cartridge_mut(2)
            .unwrap()
            .sram_mut()
            .unwrap()
            .write(9, 0x66);
        let disk = directory.join("preserved.dsk");
        runtime
            .media
            .new_disk(runtime.machine.as_mut().unwrap(), Some(&disk))
            .unwrap();
        runtime
            .machine
            .as_mut()
            .unwrap()
            .bus
            .fdc
            .image_mut()
            .unwrap()
            .write_sector(0, 0, 2, &[0x7e; 512])
            .unwrap();

        // An authored BIOS fixture starts from reset, maps connector1 and RAM,
        // CALLs the cartridge INIT, and HALTs after its ordinary RET.
        let bios_path = runtime.config.bios_directory.join(BiosImages::FILES[0].0);
        let mut bios = std::fs::read(&bios_path).unwrap();
        bios[..11].copy_from_slice(&[
            0x31, 0, 0xf0, 0x3e, 0xc4, 0xd3, 0xa8, 0xcd, 0x10, 0x40, 0x76,
        ]);
        std::fs::write(bios_path, bios).unwrap();
        for _ in 0..50 {
            runtime.machine.as_mut().unwrap().step();
        }
        assert!(runtime.cycles() > 0);
        let manual = runtime
            .media
            .artifact(&directory, "manual.rom", &init_rom(0x5a))
            .unwrap();
        runtime
            .execute(Command::MountCartridge {
                slot: 1,
                path: manual,
                kind: MapperKind::Normal,
            })
            .unwrap();
        assert_eq!(runtime.cycles(), 0);
        assert_eq!(runtime.machine.as_ref().unwrap().cpu.regs.pc, 0);
        assert!(runtime.paused);
        assert!(runtime.state.status.contains("rebooted (paused)"));
        assert_eq!(
            runtime
                .machine
                .as_ref()
                .unwrap()
                .bus
                .fdc
                .image()
                .unwrap()
                .read_sector(0, 0, 2)
                .unwrap(),
            &[0x7e; 512]
        );
        assert!(
            !runtime
                .machine
                .as_ref()
                .unwrap()
                .bus
                .fdc
                .image()
                .unwrap()
                .is_dirty()
        );
        let other = runtime
            .machine
            .as_ref()
            .unwrap()
            .bus
            .cartridge(2)
            .unwrap()
            .sram()
            .unwrap();
        assert_eq!(other.read(9), 0x66);
        assert!(!other.dirty());
        run_to_halt(&mut runtime);
        assert_eq!(
            runtime.machine.as_mut().unwrap().bus.read_memory(0xc123),
            0x5a
        );
        let automatic = runtime
            .media
            .artifact(&directory, "automatic.rom", &init_rom(0x6b))
            .unwrap();
        runtime
            .execute(Command::MountCartridgeAuto {
                slot: 1,
                path: automatic,
            })
            .unwrap();
        assert_eq!(runtime.cycles(), 0);
        assert_eq!(runtime.machine.as_ref().unwrap().cpu.regs.pc, 0);
        run_to_halt(&mut runtime);
        assert_eq!(
            runtime.machine.as_mut().unwrap().bus.read_memory(0xc123),
            0x6b
        );
        let persisted =
            msx_disk_image::DiskImage::from_bytes(std::fs::read(disk).unwrap()).unwrap();
        assert_eq!(persisted.read_sector(0, 0, 2).unwrap(), &[0x7e; 512]);
    }

    #[test]
    fn failed_insert_validation_or_old_save_keeps_the_old_cpu_rom_and_unsaved_data() {
        use sony_msx::{devices::cartridge::MapperKind, diagnostics::digest::sha256_hex};
        let (_scratch, mut runtime) = runtime();
        let directory = runtime.config.save_directory.clone();
        let old = runtime
            .media
            .artifact(&directory, "old.rom", &vec![0; 16384])
            .unwrap();
        runtime
            .execute(Command::MountCartridge {
                slot: 1,
                path: old.clone(),
                kind: MapperKind::FmPac,
            })
            .unwrap();
        runtime
            .machine
            .as_mut()
            .unwrap()
            .bus
            .cartridge_mut(1)
            .unwrap()
            .sram_mut()
            .unwrap()
            .write(7, 0x12);
        let disk = directory.join("old.dsk");
        runtime
            .media
            .new_disk(runtime.machine.as_mut().unwrap(), Some(&disk))
            .unwrap();
        runtime
            .machine
            .as_mut()
            .unwrap()
            .bus
            .fdc
            .image_mut()
            .unwrap()
            .write_sector(0, 0, 2, &[0x77; 512])
            .unwrap();
        for _ in 0..60 {
            runtime.machine.as_mut().unwrap().step();
        }
        let cycles = runtime.cycles();
        let registers = runtime.machine.as_ref().unwrap().cpu.regs;
        let normal = runtime
            .media
            .artifact(&directory, "candidate.rom", &init_rom(0x44))
            .unwrap();
        let invalid = runtime
            .media
            .artifact(&directory, "invalid.rom", &[1, 2, 3])
            .unwrap();
        let assert_old = |runtime: &Runtime| {
            assert_eq!(runtime.cycles(), cycles);
            assert_eq!(runtime.machine.as_ref().unwrap().cpu.regs, registers);
            assert_eq!(
                runtime
                    .machine
                    .as_ref()
                    .unwrap()
                    .bus
                    .cartridge(1)
                    .unwrap()
                    .kind(),
                MapperKind::FmPac
            );
            assert_eq!(
                runtime
                    .machine
                    .as_ref()
                    .unwrap()
                    .bus
                    .cartridge(1)
                    .unwrap()
                    .sram()
                    .unwrap()
                    .read(7),
                0x12
            );
            let (_, carts) = runtime.media.snapshots(runtime.machine.as_ref());
            assert_eq!(carts[0].as_ref().unwrap().path, old);
        };
        assert!(
            runtime
                .execute(Command::MountCartridge {
                    slot: 1,
                    path: invalid,
                    kind: MapperKind::Normal
                })
                .is_err()
        );
        assert_old(&runtime);
        assert!(
            runtime
                .machine
                .as_ref()
                .unwrap()
                .bus
                .fdc
                .image()
                .unwrap()
                .is_dirty()
        );
        let bios = runtime.config.bios_directory.clone();
        runtime.config.bios_directory = directory.join("missing-bios");
        assert!(
            runtime
                .execute(Command::MountCartridge {
                    slot: 1,
                    path: normal.clone(),
                    kind: MapperKind::Normal
                })
                .is_err()
        );
        assert_old(&runtime);
        runtime.config.bios_directory = bios;
        let (_, carts) = runtime.media.snapshots(runtime.machine.as_ref());
        let save = carts[0].as_ref().unwrap().save_path.clone().unwrap();
        std::fs::write(&save, b"external save conflict").unwrap();
        assert!(
            runtime
                .execute(Command::MountCartridge {
                    slot: 1,
                    path: normal.clone(),
                    kind: MapperKind::Normal
                })
                .is_err()
        );
        assert_old(&runtime);
        assert!(
            runtime
                .machine
                .as_ref()
                .unwrap()
                .bus
                .cartridge(1)
                .unwrap()
                .sram()
                .unwrap()
                .dirty()
        );
        std::fs::remove_file(&save).unwrap(); // Repair the exact test-owned conflict.
        runtime
            .machine
            .as_mut()
            .unwrap()
            .bus
            .fdc
            .image_mut()
            .unwrap()
            .write_sector(0, 0, 2, &[0x88; 512])
            .unwrap();
        let mut external = std::fs::read(&disk).unwrap();
        external[0] ^= 1;
        std::fs::write(&disk, external).unwrap();
        assert!(
            runtime
                .execute(Command::MountCartridge {
                    slot: 1,
                    path: normal,
                    kind: MapperKind::Normal
                })
                .is_err()
        );
        assert_old(&runtime);
        assert!(
            runtime
                .machine
                .as_ref()
                .unwrap()
                .bus
                .fdc
                .image()
                .unwrap()
                .is_dirty()
        );
        let bytes = vec![0x11; 16384];
        let new = runtime
            .media
            .artifact(&directory, "bad-battery.rom", &bytes)
            .unwrap();
        std::fs::write(
            directory.join(format!("cart1-FMPAC-{}.sram", sha256_hex(&bytes))),
            b"malformed",
        )
        .unwrap();
        runtime
            .machine
            .as_mut()
            .unwrap()
            .bus
            .cartridge_mut(1)
            .unwrap()
            .sram_mut()
            .unwrap()
            .write(8, 0x34);
        let saved_before = std::fs::read(&save).unwrap();
        assert!(
            runtime
                .execute(Command::MountCartridge {
                    slot: 1,
                    path: new,
                    kind: MapperKind::FmPac
                })
                .is_err()
        );
        assert_old(&runtime);
        assert!(
            runtime
                .machine
                .as_ref()
                .unwrap()
                .bus
                .cartridge(1)
                .unwrap()
                .sram()
                .unwrap()
                .dirty()
        );
        assert_eq!(
            std::fs::read(save).unwrap(),
            saved_before,
            "candidate validation must precede any old save"
        );
    }

    #[test]
    fn ambiguous_choice_and_busy_disk_do_not_reset_until_manual_insertion_succeeds() {
        use sony_msx::devices::cartridge::MapperKind;
        let (_scratch, mut runtime) = runtime();
        let directory = runtime.config.save_directory.clone();
        let old = runtime
            .media
            .artifact(&directory, "old.rom", &init_rom(1))
            .unwrap();
        runtime
            .execute(Command::MountCartridge {
                slot: 1,
                path: old,
                kind: MapperKind::Normal,
            })
            .unwrap();
        for _ in 0..40 {
            runtime.machine.as_mut().unwrap().step();
        }
        let cycles = runtime.cycles();
        let ambiguous = runtime
            .media
            .artifact(&directory, "ambiguous.rom", &vec![0; 131072])
            .unwrap();
        runtime
            .execute(Command::MountCartridgeAuto {
                slot: 1,
                path: ambiguous.clone(),
            })
            .unwrap();
        assert_eq!(runtime.cycles(), cycles);
        assert!(runtime.state.pending_cartridge_choice.is_some());
        runtime.execute(Command::DismissCartridgeChoice).unwrap();
        assert_eq!(runtime.cycles(), cycles);
        runtime
            .execute(Command::MountCartridgeAuto {
                slot: 1,
                path: ambiguous.clone(),
            })
            .unwrap();
        runtime
            .media
            .new_disk(
                runtime.machine.as_mut().unwrap(),
                Some(&directory.join("busy.dsk")),
            )
            .unwrap();
        let vm = runtime.machine.as_mut().unwrap();
        let now = vm.cycles();
        vm.bus.fdc.write(5, 0x80, now);
        vm.bus.fdc.write(0, 0x80, now);
        let before = vm.bus.fdc.snapshot();
        assert!(before.busy);
        let error = runtime
            .execute(Command::MountCartridge {
                slot: 1,
                path: ambiguous.clone(),
                kind: MapperKind::Generic8k,
            })
            .unwrap_err();
        assert!(error.contains("wait for the drive activity LED"));
        assert_eq!(runtime.cycles(), cycles);
        assert_eq!(runtime.machine.as_ref().unwrap().bus.fdc.snapshot(), before);
        assert!(runtime.state.pending_cartridge_choice.is_some());
        runtime
            .machine
            .as_mut()
            .unwrap()
            .bus
            .fdc
            .write(0, 0xd0, now);
        runtime
            .execute(Command::MountCartridge {
                slot: 1,
                path: ambiguous,
                kind: MapperKind::Generic8k,
            })
            .unwrap();
        assert_eq!(runtime.cycles(), 0);
        assert_eq!(runtime.machine.as_ref().unwrap().cpu.regs.pc, 0);
        assert!(runtime.state.pending_cartridge_choice.is_none());
        assert_eq!(
            runtime
                .machine
                .as_ref()
                .unwrap()
                .bus
                .cartridge(1)
                .unwrap()
                .kind(),
            MapperKind::Generic8k
        );
    }

    #[test]
    fn normal_speed_publishes_each_completed_frame_without_waiting_for_status_cadence() {
        let (_scratch, mut runtime) = runtime();
        assert!(!runtime.publication_due(Duration::from_millis(15)));
        while runtime
            .machine
            .as_ref()
            .unwrap()
            .bus
            .vdp
            .completed_frame()
            .is_none()
        {
            runtime.machine.as_mut().unwrap().step();
        }
        assert!(runtime.publication_due(Duration::ZERO));
        runtime.publish();
        let first = runtime.video.as_ref().unwrap().number;
        assert!(!runtime.publication_due(Duration::from_millis(15)));
        assert!(runtime.publication_due(Duration::from_millis(16)));
        while runtime
            .machine
            .as_ref()
            .unwrap()
            .bus
            .vdp
            .completed_frame()
            .unwrap()
            .number
            == first
        {
            runtime.machine.as_mut().unwrap().step();
        }
        runtime.config.speed_percent = 1600;
        assert!(!runtime.publication_due(Duration::from_millis(15)));
        runtime.config.speed_percent = 100;
        assert!(runtime.publication_due(Duration::ZERO));
        let cycles = runtime.cycles();
        runtime.publish();
        assert_eq!(
            runtime.cycles(),
            cycles,
            "publication cannot advance emulated hardware"
        );
        assert!(runtime.video.as_ref().unwrap().number > first);
        assert!(!runtime.publication_due(Duration::ZERO));
    }

    #[test]
    fn boot_control_reaches_guest_ppi_survives_focus_and_pause_then_expires_at_frame900() {
        use sony_msx::devices::vdp::CYCLES_PER_FRAME;
        let (_scratch, mut runtime) = runtime();
        let path = runtime.config.bios_directory.join(BiosImages::FILES[0].0);
        let mut bios = std::fs::read(&path).unwrap();
        let program = [
            0x3e, 0xc0, 0xd3, 0xa8, 0x3e, 0x82, 0xd3, 0xab, 0x3e, 0x46, 0xd3, 0xaa, 0xdb, 0xa9,
            0x32, 0x01, 0xc0, 0x76,
        ];
        bios[..program.len()].copy_from_slice(&program);
        std::fs::write(path, bios).unwrap();
        runtime.command(Command::PowerResetWithControl);
        assert!(runtime.state.error.is_none());
        assert!(runtime.state.boot_control);
        assert_eq!(runtime.cycles(), 0);
        run_to_halt(&mut runtime);
        assert_eq!(
            runtime.machine.as_mut().unwrap().bus.read_memory(0xc001),
            0xfd,
            "guest IN A,(A9) must see CTRL low"
        );

        runtime.execute(Command::SetPaused(false)).unwrap();
        runtime
            .execute(Command::Key {
                row: 6,
                column: 0,
                pressed: true,
            })
            .unwrap();
        runtime.execute(Command::TypeText("+".into())).unwrap();
        runtime.tick_script();
        assert_eq!(runtime.machine.as_ref().unwrap().bus.keyboard.row(6) & 3, 0);
        runtime.shared.input_epoch.fetch_add(1, Ordering::AcqRel);
        runtime.release_epoch(); // Focus loss cancels physical and scripted input only.
        assert!(runtime.script.is_none());
        assert_eq!(runtime.machine.as_ref().unwrap().bus.keyboard.row(6), 0xfd);
        runtime.execute(Command::SetPaused(true)).unwrap();
        let cycles = runtime.cycles();
        let frames = runtime.machine.as_ref().unwrap().frames();
        for _ in 0..20 {
            assert!(!runtime.advance());
            runtime.tick_boot_control();
        }
        assert_eq!(runtime.cycles(), cycles);
        assert_eq!(runtime.machine.as_ref().unwrap().frames(), frames);
        assert_eq!(runtime.boot_control_until, Some(900));
        runtime.execute(Command::SetPaused(false)).unwrap();
        runtime
            .machine
            .as_mut()
            .unwrap()
            .bus
            .vdp
            .advance((899 * CYCLES_PER_FRAME) as u32);
        runtime.tick_boot_control();
        assert_eq!(runtime.boot_control_until, Some(900));
        assert_eq!(runtime.machine.as_ref().unwrap().bus.keyboard.row(6) & 2, 0);
        runtime
            .machine
            .as_mut()
            .unwrap()
            .bus
            .vdp
            .advance(CYCLES_PER_FRAME as u32);
        runtime.tick_boot_control();
        runtime.publish();
        assert_eq!(runtime.machine.as_ref().unwrap().frames(), 900);
        assert!(!runtime.state.boot_control);
        assert_eq!(runtime.machine.as_ref().unwrap().bus.keyboard.row(6) & 2, 2);
    }

    #[test]
    fn boot_control_cancel_is_source_specific_and_successful_resets_or_shutdown_clear_it() {
        use sony_msx::devices::cartridge::MapperKind;
        let (_scratch, mut runtime) = runtime();
        runtime.execute(Command::PowerResetWithControl).unwrap();
        runtime.execute(Command::SetPaused(false)).unwrap();
        runtime
            .execute(Command::Key {
                row: 6,
                column: 1,
                pressed: true,
            })
            .unwrap();
        runtime.execute(Command::CancelBootControl).unwrap();
        assert!(runtime.boot_control_until.is_none());
        assert_eq!(
            runtime.machine.as_ref().unwrap().bus.keyboard.row(6) & 2,
            0,
            "a physical CTRL hold owns its switch independently"
        );
        runtime.release_input();
        assert_eq!(runtime.machine.as_ref().unwrap().bus.keyboard.row(6) & 2, 2);
        runtime.execute(Command::PowerResetWithControl).unwrap();
        runtime.execute(Command::PowerReset).unwrap();
        assert!(runtime.boot_control_until.is_none());
        assert_eq!(runtime.machine.as_ref().unwrap().bus.keyboard.row(6), 0xff);
        runtime.execute(Command::PowerResetWithControl).unwrap();
        let path = runtime
            .media
            .artifact(&runtime.config.save_directory, "plain.rom", &init_rom(0x5a))
            .unwrap();
        runtime
            .execute(Command::MountCartridge {
                slot: 1,
                path,
                kind: MapperKind::Normal,
            })
            .unwrap();
        assert!(runtime.boot_control_until.is_none());
        runtime.execute(Command::PowerResetWithControl).unwrap();
        runtime
            .execute(Command::Shutdown { discard: true })
            .unwrap();
        runtime.publish();
        assert!(!runtime.state.boot_control);
        assert_eq!(runtime.machine.as_ref().unwrap().bus.keyboard.row(6), 0xff);
    }

    #[test]
    fn failed_control_boot_never_installs_or_overrides_a_boot_source_or_live_machine() {
        use sony_msx::devices::cartridge::MapperKind;
        let (_scratch, mut runtime) = runtime();
        for _ in 0..10 {
            runtime.machine.as_mut().unwrap().step();
        }
        let cycles = runtime.cycles();
        let regs = runtime.machine.as_ref().unwrap().cpu.regs;
        let bios = runtime.config.bios_directory.clone();
        runtime.config.bios_directory = bios.join("absent");
        runtime.command(Command::PowerResetWithControl);
        assert!(runtime.state.error.is_some());
        assert!(!runtime.state.boot_control);
        assert_eq!(runtime.cycles(), cycles);
        assert_eq!(runtime.machine.as_ref().unwrap().cpu.regs, regs);
        runtime.config.bios_directory = bios.clone();
        runtime.execute(Command::PowerResetWithControl).unwrap();
        for _ in 0..10 {
            runtime.machine.as_mut().unwrap().step();
        }
        let cycles = runtime.cycles();
        let regs = runtime.machine.as_ref().unwrap().cpu.regs;
        runtime.config.bios_directory = bios.join("absent");
        runtime.command(Command::PowerResetWithControl);
        assert!(runtime.state.boot_control);
        assert_eq!(runtime.boot_control_until, Some(900));
        assert_eq!(runtime.cycles(), cycles);
        assert_eq!(runtime.machine.as_ref().unwrap().cpu.regs, regs);
        assert_eq!(runtime.machine.as_ref().unwrap().bus.keyboard.row(6) & 2, 0);
        runtime.config.bios_directory = bios;
        let path = runtime
            .media
            .artifact(&runtime.config.save_directory, "old.rom", &vec![0; 16384])
            .unwrap();
        runtime
            .execute(Command::MountCartridge {
                slot: 1,
                path,
                kind: MapperKind::FmPac,
            })
            .unwrap();
        runtime
            .machine
            .as_mut()
            .unwrap()
            .bus
            .cartridge_mut(1)
            .unwrap()
            .sram_mut()
            .unwrap()
            .write(7, 0x42);
        let (_, carts) = runtime.media.snapshots(runtime.machine.as_ref());
        let save = carts[0].as_ref().unwrap().save_path.as_ref().unwrap();
        std::fs::write(save, b"save conflict").unwrap();
        let cycles = runtime.cycles();
        let regs = runtime.machine.as_ref().unwrap().cpu.regs;
        runtime.command(Command::PowerResetWithControl);
        assert!(runtime.state.error.is_some());
        assert!(!runtime.state.boot_control);
        assert_eq!(runtime.cycles(), cycles);
        assert_eq!(runtime.machine.as_ref().unwrap().cpu.regs, regs);
        assert!(
            runtime
                .machine
                .as_ref()
                .unwrap()
                .bus
                .cartridge(1)
                .unwrap()
                .sram()
                .unwrap()
                .dirty()
        );
        assert_eq!(
            runtime
                .machine
                .as_ref()
                .unwrap()
                .bus
                .cartridge(1)
                .unwrap()
                .sram()
                .unwrap()
                .read(7),
            0x42
        );
    }
}
