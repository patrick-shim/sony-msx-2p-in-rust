//! FDD timing is an explicit live worker setting, independent of CPU transport.
use msx_session::{Command, FddMode, SendError, SessionConfig, SessionHandle, Snapshot};
use sony_msx::machine::BiosImages;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

mod scratch {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/support/temp_workspace.rs"
    ));
}
use scratch::TempWorkspace;

struct Worker {
    handle: SessionHandle,
    root: PathBuf,
    _scratch: TempWorkspace,
}
impl Worker {
    fn new(program: &[u8], mode: FddMode) -> Self {
        let scratch = TempWorkspace::new("fdd-session");
        let root = scratch.path().to_path_buf();
        fs::create_dir_all(root.join("local/bios")).unwrap();
        for (index, (name, length)) in BiosImages::FILES.into_iter().enumerate() {
            let mut bytes = vec![0; length];
            if index == 0 {
                bytes[..program.len()].copy_from_slice(program);
            }
            create(&root.join("local/bios").join(name), &bytes);
        }
        let mut config = SessionConfig::for_workspace(root.clone());
        assert_eq!(config.fdd_mode, FddMode::Native);
        config.start_paused = true;
        config.fdd_mode = mode;
        let worker = Self {
            handle: SessionHandle::spawn(config).unwrap(),
            root,
            _scratch: scratch,
        };
        worker.wait(|state| state.running && state.paused);
        worker
    }
    fn wait(&self, test: impl Fn(&Snapshot) -> bool) -> Arc<Snapshot> {
        let until = Instant::now() + Duration::from_secs(6);
        loop {
            let state = self.handle.snapshot();
            if test(&state) {
                return state;
            }
            assert!(Instant::now() < until, "{} {:?}", state.status, state.error);
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    fn command(&self, command: Command) -> Arc<Snapshot> {
        let before = self.handle.snapshot().metrics.commands_processed;
        self.handle.send(command).unwrap();
        self.wait(|state| state.metrics.commands_processed > before && !state.busy)
    }
    fn frame(&self) -> Arc<Snapshot> {
        let before = self.handle.snapshot().frames;
        self.command(Command::StepFrame);
        self.wait(|state| state.frames > before && state.paused)
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let until = Instant::now() + Duration::from_secs(5);
        while !self.handle.is_finished() && Instant::now() < until {
            match self.handle.send(Command::Shutdown { discard: true }) {
                Ok(()) | Err(SendError::Full) => {}
                Err(SendError::Closed) => break,
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let _ = self.handle.join_finished();
    }
}
fn create(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .unwrap()
        .write_all(bytes)
        .unwrap();
}
fn store(program: &mut Vec<u8>, address: u16, value: u8) {
    program.extend([0x3e, value, 0x32]);
    program.extend(address.to_le_bytes());
}

#[test]
fn idle_setting_does_not_reset_cpu_transport_or_media_and_survives_reboots() {
    let worker = Worker::new(&[0x00, 0xc3, 0, 0], FddMode::Native);
    let path = worker.root.join("local/disks/readonly.dsk");
    let bytes = msx_disk_image::DiskImage::formatted_720k().bytes().to_vec();
    create(&path, &bytes);
    worker.command(Command::MountDisk {
        path: path.clone(),
        writable: false,
    });
    let before = worker.frame();
    let changed = worker.command(Command::SetFddMode(FddMode::Turbo));
    assert_eq!(changed.fdd_mode, FddMode::Turbo);
    assert_eq!(
        (changed.cycles, changed.frames, changed.pc),
        (before.cycles, before.frames, before.pc)
    );
    assert!(changed.paused && changed.error.is_none());
    assert_eq!(changed.disk.as_ref().unwrap().path, path);
    assert!(changed.disk.as_ref().unwrap().write_protected);
    assert_eq!(fs::read(&path).unwrap(), bytes);
    let reset = worker.command(Command::PowerReset);
    assert_eq!(reset.fdd_mode, FddMode::Turbo);
    assert_eq!(reset.cycles, 0);
    let ram = worker.command(Command::SetRamBytes(131072));
    assert_eq!(ram.fdd_mode, FddMode::Turbo);
    assert_eq!(ram.ram_bytes, 131072);
    assert_eq!(
        worker
            .command(Command::SetFddMode(FddMode::Native))
            .fdd_mode,
        FddMode::Native
    );
}

#[test]
fn busy_change_is_rejected_and_turbo_startup_actually_shortens_guest_seek() {
    let mut program = vec![0x3e, 0xcc, 0xd3, 0xa8];
    for (address, value) in [
        (0xffff, 8),
        (0x7ffd, 0x80),
        (0x7ff9, 0),
        (0x7ffb, 79),
        (0x7ff8, 0x13),
    ] {
        store(&mut program, address, value);
    }
    program.push(0x76);
    let native = Worker::new(&program, FddMode::Native);
    let before = native.frame();
    assert!(before.devices.disk_busy);
    let rejected = native.command(Command::SetFddMode(FddMode::Turbo));
    assert_eq!(rejected.fdd_mode, FddMode::Native);
    assert_eq!((rejected.cycles, rejected.pc), (before.cycles, before.pc));
    assert!(rejected.devices.disk_busy);
    assert!(
        rejected
            .error
            .as_ref()
            .unwrap()
            .contains("operation in progress")
    );
    let unchanged = native.command(Command::SetFddMode(FddMode::Native));
    assert!(unchanged.error.is_none() && unchanged.devices.disk_busy);
    let turbo = Worker::new(&program, FddMode::Turbo);
    for _ in 0..5 {
        turbo.frame();
        native.frame();
    }
    assert!(!turbo.handle.snapshot().devices.disk_busy);
    assert!(native.handle.snapshot().devices.disk_busy);
    assert_eq!(turbo.handle.snapshot().fdd_mode, FddMode::Turbo);
}
