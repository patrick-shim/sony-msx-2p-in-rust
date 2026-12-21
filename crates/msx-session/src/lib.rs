//! Responsive desktop session hosting. Only the worker owns the machine and
//! touches user media. The UI sends bounded commands and clones a current Arc.
#![forbid(unsafe_code)]
mod cassette;
mod disk_queue;
pub use cassette::TapeSnapshot;
mod media;
pub mod pacer;
mod physical_input;
mod runtime;
mod saved_state;
mod software_database;
mod state_preparation;
mod telemetry;

pub use disk_queue::{DiskQueueEntry, DiskQueueSnapshot, MAX_DISK_QUEUE};
pub use sony_msx::devices::fdc::FddMode;

use sony_msx::{
    audio::live::{PcmQueue, QueueMetrics},
    devices::cartridge::{MapperKind, detection::DetectionReport},
    peripherals::JoystickState,
};
use std::{
    io,
    path::PathBuf,
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, SyncSender, TrySendError},
    },
    thread::JoinHandle,
};

#[derive(Clone)]
pub struct SessionConfig {
    pub workspace: PathBuf,
    pub bios_directory: PathBuf,
    pub save_directory: PathBuf,
    /// Optional FM-PAC loaded into slot 2 before the first guest boot only.
    /// Desktop defaults this to workspace/roms/fmpac/fmpac.rom. Library callers
    /// opt in explicitly; later user replacement/ejection is never overridden.
    pub startup_fmpac_rom: Option<PathBuf>,
    /// Optional local exact-content mapper metadata, loaded once by the worker.
    /// Missing files use the built-in catalog; malformed files report a warning.
    pub software_database: Option<PathBuf>,
    pub ram_bytes: usize,
    pub fdd_mode: FddMode,
    pub sample_rate: u32,
    pub speed_percent: u16,
    pub auto_boot: bool,
    pub start_paused: bool,
    pub command_capacity: usize,
    pub live_queue: Option<PcmQueue>,
    /// V9988 per-line tile/sprite capture for HD presentation. Changes no
    /// guest-visible behavior; off by default because it costs host time.
    pub enhanced_capture: bool,
}
impl SessionConfig {
    pub fn for_workspace(workspace: PathBuf) -> Self {
        Self {
            bios_directory: workspace.join("local/bios"),
            save_directory: workspace.join("local/saves"),
            startup_fmpac_rom: None,
            software_database: Some(workspace.join("local/catalogs/softwaredb.xml")),
            workspace,
            ram_bytes: 65536,
            fdd_mode: FddMode::Native,
            sample_rate: 48000,
            speed_percent: 100,
            auto_boot: true,
            start_paused: false,
            command_capacity: 64,
            live_queue: None,
            enhanced_capture: false,
        }
    }
}
impl Default for SessionConfig {
    fn default() -> Self {
        Self::for_workspace(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."))
    }
}

#[derive(Debug)]
pub enum Command {
    Boot,
    /// Save mounted writable media and batteries, then stop the emulated clock.
    /// The worker/media remain available. BUSY or save failure leaves power on.
    PowerOff,
    PowerReset,
    /// Cold boot with CTRL held for the first 900 emulated frames. This boot
    /// source survives ordinary input release and transport pause/resume.
    PowerResetWithControl,
    /// Release only the explicit boot modifier; physical/script keys still own
    /// their own switches. Pair with ReleaseInput for a complete input release.
    CancelBootControl,
    LoadBios {
        directory: PathBuf,
    },
    SetPaused(bool),
    /// Turn V9988 HD capture on or off. Presentation only.
    SetEnhancedCapture(bool),
    StepFrame,
    SetSpeed(u16),
    /// Explicit memory expansion; saves mounted stores and reboots on success.
    /// A failed validation/save leaves the previous machine/configuration live.
    SetRamBytes(usize),
    /// Change idle mechanical FDD waits live; BUSY rejects without resetting.
    SetFddMode(FddMode),
    MountCassette {
        path: PathBuf,
        baud: u16,
    },
    EjectCassette,
    RewindCassette,
    StartCassetteRecording,
    StopCassetteRecording,
    SaveCassetteRecording {
        path: PathBuf,
    },
    Key {
        row: u8,
        column: u8,
        pressed: bool,
    },
    PulseKey {
        row: u8,
        column: u8,
        frames: u8,
    },
    TypeText(String),
    ReleaseInput,
    /// Joystick connectors are numbered 1 and 2, matching cartridge slots.
    Joystick {
        port: u8,
        state: JoystickState,
    },
    MountDisk {
        path: PathBuf,
        writable: bool,
    },
    /// Validate all candidates, then mount the first protected. Empty clears
    /// only the list. Failure retains the previous mount/list/index.
    SetDiskQueue {
        paths: Vec<PathBuf>,
    },
    /// Picker load: validate all disks/BIOS first, save outgoing media, remove
    /// slot 1, retain slot 2, and cold boot the first protected disk once.
    /// Ordinary disk mounting/cycling keeps its no-reboot behavior.
    BootDiskQueue {
        paths: Vec<PathBuf>,
    },
    /// Validate/reorder/remove entries without exchanging the mounted disk.
    EditDiskQueue {
        paths: Vec<PathBuf>,
    },
    /// +1 is next, -1 previous; wraps without reboot. Dirty media must save.
    CycleDisk {
        delta: i8,
    },
    ImportDisk {
        source: PathBuf,
        writable: bool,
    },
    NewDisk720K {
        path: Option<PathBuf>,
    },
    SetDiskWriteProtected(bool),
    EjectDisk {
        discard: bool,
    },
    MountCartridge {
        slot: u8,
        path: PathBuf,
        kind: MapperKind,
    },
    MountCartridgeAuto {
        slot: u8,
        path: PathBuf,
    },
    /// Library Play: install slot 1 through normal auto detection, then resume
    /// only after a successful commit. An ambiguous choice retains this intent
    /// until its matching explicit profile is accepted or the choice is canceled.
    PlayCartridgeAuto {
        path: PathBuf,
    },
    DismissCartridgeChoice,
    EjectCartridge {
        slot: u8,
        discard: bool,
    },
    Save,
    SaveState {
        path: PathBuf,
    },
    LoadState {
        path: PathBuf,
    },
    QuickSave {
        slot: u8,
    },
    QuickLoad {
        slot: u8,
    },
    SetTrace(bool),
    Capture {
        directory: PathBuf,
    },
    Shutdown {
        discard: bool,
    },
    SetAudioOutput {
        queue: Option<PcmQueue>,
        sample_rate: u32,
    },
}

#[derive(Debug, Clone)]
pub struct VideoFrame {
    pub number: u64,
    pub width: usize,
    pub height: usize,
    pub pixels: Arc<[u8]>,
}
#[derive(Debug, Clone)]
pub struct DiskSnapshot {
    pub path: PathBuf,
    pub dirty: bool,
    pub write_protected: bool,
    pub busy: bool,
}
#[derive(Debug, Clone)]
pub struct CartridgeSnapshot {
    pub path: PathBuf,
    pub kind: MapperKind,
    pub dirty: bool,
    pub save_path: Option<PathBuf>,
    /// Present for an automatically selected profile; explicit choices stay explicit.
    pub detection: Option<DetectionReport>,
}
#[derive(Debug, Clone)]
pub struct PendingCartridgeChoice {
    pub slot: u8,
    pub path: PathBuf,
    pub report: DetectionReport,
}
/// Worker-local identifier for a successfully enqueued tracked command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandId(pub u64);
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandResult {
    pub id: CommandId,
    pub result: Result<(), String>,
}
pub const MAX_COMMAND_RESULTS: usize = 32;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityLevel {
    Info,
    Warning,
    Error,
}
#[derive(Debug, Clone)]
pub struct Activity {
    pub sequence: u64,
    pub cycle: u64,
    pub level: ActivityLevel,
    pub message: String,
}
#[derive(Debug, Clone, Default)]
pub struct Metrics {
    pub emulated_hz: f64,
    pub presentation_fps: f64,
    pub commands_processed: u64,
    pub instructions: u64,
    pub pacing_resets: u64,
    pub pcm: Option<QueueMetrics>,
}
/// Pure device state for status indicators. No display timers or host activity
/// guesses are included. Transfer counters reset with the emulated controller.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DeviceIndicators {
    pub caps_led: bool,
    pub kana_led: bool,
    pub cpu_halted: bool,
    pub cpu_wait: bool,
    pub disk_present: bool,
    pub disk_selected: bool,
    pub disk_motor: bool,
    pub disk_busy: bool,
    /// Data bytes acknowledged by the CPU during real read transfers.
    pub disk_read_bytes: u64,
    /// Bytes physically written, including controller lost-data fill bytes.
    pub disk_written_bytes: u64,
    pub disk_commands: u64,
    pub cassette_motor: bool,
    pub printer_busy: bool,
    /// Accepted Centronics bytes, including capture overflow. Capture clearing
    /// resets this count; it is independent of a printer-ready polling loop.
    pub printer_bytes: u64,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateBranch {
    pub id: String,
    pub saves_directory: PathBuf,
    pub disks_directory: PathBuf,
}
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub revision: u64,
    /// Emulated power, independent of transport pause and worker lifetime.
    pub powered: bool,
    pub running: bool,
    pub paused: bool,
    pub busy: bool,
    pub status: String,
    pub error: Option<String>,
    pub bios_error: Option<String>,
    /// Optional startup-device failure. BIOS boot can still succeed, and users
    /// may repair the file or explicitly mount a replacement cartridge.
    pub startup_warning: Option<String>,
    pub software_database_entries: usize,
    pub software_database_warning: Option<String>,
    pub bios_directory: PathBuf,
    pub ram_bytes: usize,
    pub fdd_mode: FddMode,
    pub cycles: u64,
    pub frames: u64,
    pub pc: u16,
    pub mode: String,
    /// Read-only text-layer view for accessibility and native acceptance tests.
    pub screen_text: String,
    pub video: Option<Arc<VideoFrame>>,
    /// V9988 capture of the same field as `video`, when capture is on.
    pub enhanced: Option<Arc<sony_msx::devices::vdp::capture::EnhancedFrame>>,
    pub disk: Option<DiskSnapshot>,
    pub disk_queue: DiskQueueSnapshot,
    pub cassette: Option<TapeSnapshot>,
    pub state_branch: Option<StateBranch>,
    pub last_state_path: Option<PathBuf>,
    pub cartridges: [Option<CartridgeSnapshot>; 2],
    pub pending_cartridge_choice: Option<PendingCartridgeChoice>,
    pub activity: Vec<Activity>,
    pub metrics: Metrics,
    /// Oldest to newest tracked outcomes. Ordinary input and transport sends
    /// never overwrite these receipts. Only the latest 32 are retained.
    pub command_results: Vec<CommandResult>,
    pub devices: DeviceIndicators,
    pub trace_enabled: bool,
    pub typing: bool,
    pub boot_control: bool,
    /// Counts shutdown commands actually started by the worker, not publications.
    pub shutdown_attempt: u64,
    /// Failure of that shutdown attempt; transport/input commands cannot clear it.
    pub shutdown_error: Option<String>,
    pub shutdown_complete: bool,
}
impl Snapshot {
    fn initial(config: &SessionConfig) -> Self {
        Self {
            revision: 0,
            powered: false,
            running: false,
            paused: config.start_paused,
            busy: false,
            status: "Starting session".into(),
            error: None,
            bios_error: None,
            startup_warning: None,
            software_database_entries: 0,
            software_database_warning: None,
            bios_directory: config.bios_directory.clone(),
            ram_bytes: config.ram_bytes,
            fdd_mode: config.fdd_mode,
            cycles: 0,
            frames: 0,
            pc: 0,
            mode: "No video".into(),
            screen_text: String::new(),
            video: None,
            enhanced: None,
            disk: None,
            disk_queue: DiskQueueSnapshot::default(),
            cassette: None,
            state_branch: None,
            last_state_path: None,
            cartridges: [None, None],
            pending_cartridge_choice: None,
            activity: Vec::new(),
            metrics: Metrics::default(),
            command_results: Vec::new(),
            devices: DeviceIndicators::default(),
            trace_enabled: false,
            typing: false,
            boot_control: false,
            shutdown_attempt: 0,
            shutdown_error: None,
            shutdown_complete: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendError {
    Full,
    Closed,
}
impl std::fmt::Display for SendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Full => "session command queue is full; retry after the next update",
            Self::Closed => "session worker has stopped",
        })
    }
}
impl std::error::Error for SendError {}
struct Envelope {
    epoch: u64,
    id: Option<CommandId>,
    command: Command,
}
struct Shared {
    snapshot: RwLock<Arc<Snapshot>>,
    input_epoch: AtomicU64,
    finished: AtomicBool,
    next_command_id: AtomicU64,
}

pub struct SessionHandle {
    sender: SyncSender<Envelope>,
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}
impl SessionHandle {
    /// Spawning performs no BIOS or media I/O on the calling thread. Initial
    /// asset errors are delivered in the snapshot and can be repaired by LoadBios.
    pub fn spawn(config: SessionConfig) -> io::Result<Self> {
        if !(1..=256).contains(&config.command_capacity) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "command capacity must be 1..256",
            ));
        }
        if !(10..=1600).contains(&config.speed_percent) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "speed must be 10..1600 percent",
            ));
        }
        sony_msx::audio::clock::validate_rate(config.sample_rate).map_err(io::Error::other)?;
        if ![65536, 131072, 262144, 524288].contains(&config.ram_bytes) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "unsupported mapper RAM size",
            ));
        }
        let shared = Arc::new(Shared {
            snapshot: RwLock::new(Arc::new(Snapshot::initial(&config))),
            input_epoch: AtomicU64::new(0),
            finished: AtomicBool::new(false),
            next_command_id: AtomicU64::new(1),
        });
        let (sender, receiver) = mpsc::sync_channel(config.command_capacity);
        let owner = Arc::clone(&shared);
        let worker = std::thread::Builder::new()
            .name("msx-session".into())
            .spawn(move || runtime::run(config, receiver, owner))?;
        Ok(Self {
            sender,
            shared,
            worker: Some(worker),
        })
    }
    /// Nonblocking. ReleaseInput is an out-of-band epoch change, so a full
    /// queue cannot leave a key held, and stale queued presses are discarded.
    pub fn send(&self, command: Command) -> Result<(), SendError> {
        self.enqueue(command, None)
    }
    /// Nonblocking enqueue with an exact execution receipt. Success or failure
    /// is published in Snapshot.command_results, including rejected commands.
    /// Keep at most one pending UI operation; the history is bounded to 32.
    pub fn send_tracked(&self, command: Command) -> Result<CommandId, SendError> {
        let id = CommandId(self.shared.next_command_id.fetch_add(1, Ordering::Relaxed));
        self.enqueue(command, Some(id))?;
        Ok(id)
    }
    fn enqueue(&self, command: Command, id: Option<CommandId>) -> Result<(), SendError> {
        if self.is_finished() {
            return Err(SendError::Closed);
        }
        let releases = matches!(
            command,
            Command::ReleaseInput
                | Command::SetPaused(true)
                | Command::PowerReset
                | Command::PowerResetWithControl
                | Command::Boot
                | Command::LoadBios { .. }
                | Command::Shutdown { .. }
        );
        if releases {
            self.shared.input_epoch.fetch_add(1, Ordering::AcqRel);
        }
        if matches!(command, Command::ReleaseInput) && id.is_none() {
            return Ok(());
        }
        let envelope = Envelope {
            epoch: self.shared.input_epoch.load(Ordering::Acquire),
            id,
            command,
        };
        self.sender.try_send(envelope).map_err(|error| match error {
            TrySendError::Full(_) => SendError::Full,
            TrySendError::Disconnected(_) => SendError::Closed,
        })
    }
    pub fn snapshot(&self) -> Arc<Snapshot> {
        Arc::clone(
            &self
                .shared
                .snapshot
                .read()
                .unwrap_or_else(|error| error.into_inner()),
        )
    }
    pub fn is_finished(&self) -> bool {
        self.shared.finished.load(Ordering::Acquire)
            || self.worker.as_ref().is_some_and(JoinHandle::is_finished)
    }
    /// Join only after completion. Closing a window must first send Shutdown
    /// and observe shutdown_complete; failed saves deliberately keep it open.
    pub fn join_finished(&mut self) -> io::Result<bool> {
        if !self.is_finished() {
            return Ok(false);
        }
        if let Some(worker) = self.worker.take() {
            let result = worker.join();
            self.shared.finished.store(true, Ordering::Release);
            result.map_err(|_| io::Error::other("session worker panicked"))?;
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_unexpected_worker_panic_is_finished_and_join_error_does_not_deadlock() {
        let config = SessionConfig::default();
        let shared = Arc::new(Shared {
            snapshot: RwLock::new(Arc::new(Snapshot::initial(&config))),
            input_epoch: AtomicU64::new(0),
            finished: AtomicBool::new(false),
            next_command_id: AtomicU64::new(1),
        });
        let (sender, _receiver) = mpsc::sync_channel(1);
        let worker = std::thread::spawn(|| panic!("intentional worker panic for join regression"));
        let mut handle = SessionHandle {
            sender,
            shared,
            worker: Some(worker),
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while !handle.is_finished() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert!(
            handle
                .join_finished()
                .unwrap_err()
                .to_string()
                .contains("panicked")
        );
        assert!(handle.is_finished());
        assert!(handle.join_finished().unwrap());
        assert_eq!(handle.send(Command::Boot), Err(SendError::Closed));
    }
}
