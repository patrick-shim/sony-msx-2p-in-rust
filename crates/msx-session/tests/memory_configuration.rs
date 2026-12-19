//! RAM configuration is a save/reboot transaction, never a hidden game heuristic.
use msx_session::{Command, SendError, SessionConfig, SessionHandle, Snapshot};
use sony_msx::{devices::cartridge::MapperKind, machine::BiosImages};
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
    fn new(program: &[u8]) -> Self {
        let scratch = TempWorkspace::new("memory-configuration");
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
        config.start_paused = true;
        let worker = Self {
            handle: SessionHandle::spawn(config).unwrap(),
            root,
            _scratch: scratch,
        };
        worker.wait(|s| s.running && s.paused);
        worker
    }
    fn wait(&self, test: impl Fn(&Snapshot) -> bool) -> Arc<Snapshot> {
        let until = Instant::now() + Duration::from_secs(6);
        loop {
            let s = self.handle.snapshot();
            if test(&s) {
                return s;
            }
            assert!(
                Instant::now() < until,
                "status={} error={:?}",
                s.status,
                s.error
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    fn command(&self, command: Command) -> Arc<Snapshot> {
        let before = self.handle.snapshot().metrics.commands_processed;
        self.handle.send(command).unwrap();
        self.wait(|s| s.metrics.commands_processed > before && !s.busy)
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
        .write(true)
        .create_new(true)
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
fn explicit_presets_reboot_and_keep_media_while_invalid_or_same_size_does_not_reset() {
    let worker = Worker::new(&[0x00, 0xc3, 0x00, 0x00]);
    assert_eq!(worker.handle.snapshot().ram_bytes, 65536);
    let disk = worker.root.join("local/disks/retained.dsk");
    create(&disk, msx_disk_image::DiskImage::formatted_720k().bytes());
    worker.command(Command::MountDisk {
        path: disk.clone(),
        writable: false,
    });
    let cart = worker.root.join("normal.rom");
    create(&cart, &vec![0xff; 32768]);
    worker.command(Command::MountCartridge {
        slot: 2,
        path: cart,
        kind: MapperKind::Normal,
    });
    for bytes in [131072, 262144, 524288, 65536] {
        worker.command(Command::StepFrame);
        let before = worker.wait(|s| s.paused && s.cycles > 0);
        let changed = worker.command(Command::SetRamBytes(bytes));
        assert_eq!(changed.ram_bytes, bytes);
        assert_eq!(changed.cycles, 0);
        assert_eq!(changed.frames, 0);
        assert!(changed.paused && changed.error.is_none());
        assert_eq!(changed.disk.as_ref().unwrap().path, disk);
        assert!(changed.disk.as_ref().unwrap().write_protected);
        assert_eq!(
            changed.cartridges[1].as_ref().unwrap().kind,
            MapperKind::Normal
        );
        worker.command(Command::StepFrame);
        let same = worker.wait(|s| s.cycles > 0 && s.paused);
        let unchanged = worker.command(Command::SetRamBytes(bytes));
        assert_eq!(unchanged.cycles, same.cycles);
        for invalid in [0, 65535, 65537, 1048576] {
            let failed = worker.command(Command::SetRamBytes(invalid));
            assert!(failed.error.is_some());
            assert_eq!(failed.ram_bytes, bytes);
            assert_eq!(failed.cycles, same.cycles);
        }
        assert!(before.cycles > 0);
    }
}

#[test]
fn save_and_bios_failures_roll_back_ram_and_preserve_dirty_guest_sram_then_retry_succeeds() {
    let mut program = vec![0x3e, 0xc4, 0xd3, 0xa8];
    for (address, value) in [(0x5ffe, 0x4d), (0x5fff, 0x69), (0x4000, 0x5a), (0x5ffe, 0)] {
        store(&mut program, address, value);
    }
    program.push(0x76);
    let worker = Worker::new(&program);
    let rom = worker.root.join("fm.rom");
    create(&rom, &vec![0xff; 16384]);
    worker.command(Command::MountCartridge {
        slot: 1,
        path: rom,
        kind: MapperKind::FmPac,
    });
    worker.command(Command::StepFrame);
    let before = worker.wait(|s| s.paused && s.cartridges[0].as_ref().is_some_and(|c| c.dirty));
    let target = before.cartridges[0]
        .as_ref()
        .unwrap()
        .save_path
        .clone()
        .unwrap();
    let mut concurrent = b"PAC2 BACKUP DATA".to_vec();
    concurrent.resize(8206, 0);
    create(&target, &concurrent);
    let failed = worker.command(Command::SetRamBytes(524288));
    assert!(failed.error.is_some());
    assert_eq!(failed.ram_bytes, 65536);
    assert_eq!(failed.cycles, before.cycles);
    assert_eq!(failed.pc, before.pc);
    assert!(failed.cartridges[0].as_ref().unwrap().dirty);
    assert_eq!(fs::read(&target).unwrap(), concurrent);
    fs::remove_file(&target).unwrap(); // Precisely the concurrent file created above.
    let bios = worker.root.join("local/bios/f1xvext.rom");
    let held = worker.root.join("local/bios/f1xvext.hold");
    fs::rename(&bios, &held).unwrap();
    let bad_bios = worker.command(Command::SetRamBytes(131072));
    assert!(bad_bios.error.is_some());
    assert_eq!(bad_bios.ram_bytes, 65536);
    assert_eq!(bad_bios.cycles, before.cycles);
    assert!(bad_bios.cartridges[0].as_ref().unwrap().dirty);
    fs::rename(&held, &bios).unwrap();
    let retry = worker.command(Command::SetRamBytes(131072));
    assert!(retry.error.is_none());
    assert_eq!(retry.ram_bytes, 131072);
    assert_eq!(retry.cycles, 0);
    assert!(retry.paused);
    assert!(!retry.cartridges[0].as_ref().unwrap().dirty);
    let saved = fs::read(&target).unwrap();
    assert_eq!(saved.len(), 8206);
    assert_eq!(saved[16], 0x5a);
}

#[test]
fn changing_ram_rejects_an_active_seek_without_aborting_the_controller() {
    let mut program = vec![0x3e, 0xcc, 0xd3, 0xa8];
    for (address, value) in [(0xffff, 8), (0x7ffd, 0x80), (0x7ffb, 79), (0x7ff8, 0x10)] {
        store(&mut program, address, value);
    }
    program.push(0x76);
    let worker = Worker::new(&program);
    worker.command(Command::StepFrame);
    let before = worker.wait(|s| s.paused && s.devices.disk_busy);
    let rejected = worker.command(Command::SetRamBytes(131072));
    assert!(
        rejected
            .error
            .as_ref()
            .unwrap()
            .contains("operation in progress")
    );
    assert_eq!(rejected.ram_bytes, 65536);
    assert_eq!(rejected.cycles, before.cycles);
    assert_eq!(rejected.pc, before.pc);
    assert!(rejected.devices.disk_busy);
}
