//! Public worker save/resume transactions; only automatically cleaned fixtures.
use msx_session::{Command, SessionConfig, SessionHandle, Snapshot};
use sony_msx::{devices::cartridge::MapperKind, machine::BiosImages};
use std::{
    fs,
    path::Path,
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
struct Fixture {
    scratch: Arc<TempWorkspace>,
    config: SessionConfig,
}
impl Fixture {
    fn new() -> Self {
        let scratch = Arc::new(TempWorkspace::new("session-states"));
        let root = scratch.path();
        fs::create_dir_all(root.join("local/bios")).unwrap();
        // Slot 1 FM-PAC guest writes a real battery byte, locks it, then HALTs.
        let mut program = vec![0x3e, 0xc4, 0xd3, 0xa8];
        for (address, value) in [
            (0x5ffeu16, 0x4d),
            (0x5fff, 0x69),
            (0x4000, 0x5a),
            (0x5ffe, 0),
        ] {
            program.extend([0x3e, value, 0x32]);
            program.extend(address.to_le_bytes());
        }
        program.push(0x76);
        for (i, (name, len)) in BiosImages::FILES.into_iter().enumerate() {
            let mut bytes = vec![0; len];
            if i == 0 {
                bytes[..program.len()].copy_from_slice(&program);
            }
            fs::write(root.join("local/bios").join(name), bytes).unwrap();
        }
        fs::write(root.join("fm.rom"), vec![0xff; 65536]).unwrap();
        let mut config = SessionConfig::for_workspace(root.to_owned());
        config.start_paused = true;
        Self { scratch, config }
    }
    fn worker(&self, boot: bool) -> Worker {
        let mut config = self.config.clone();
        config.auto_boot = boot;
        let worker = Worker {
            handle: SessionHandle::spawn(config).unwrap(),
            guard: Some(Arc::clone(&self.scratch)),
        };
        worker.wait(|s| {
            if boot {
                s.running && s.paused
            } else {
                s.revision > 0
            }
        });
        worker
    }
}
struct Worker {
    handle: SessionHandle,
    guard: Option<Arc<TempWorkspace>>,
}
impl Worker {
    fn wait(&self, test: impl Fn(&Snapshot) -> bool) -> Arc<Snapshot> {
        let end = Instant::now() + Duration::from_secs(8);
        loop {
            let state = self.handle.snapshot();
            if test(&state) {
                return state;
            }
            assert!(Instant::now() < end, "{} {:?}", state.status, state.error);
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    fn command(&self, command: Command) -> Arc<Snapshot> {
        let id = self.handle.send_tracked(command).unwrap();
        self.wait(|s| s.command_results.iter().any(|r| r.id == id))
    }
    fn frame(&self) -> Arc<Snapshot> {
        let before = self.handle.snapshot().frames;
        self.command(Command::StepFrame);
        self.wait(|s| s.paused && s.frames > before)
    }
    fn mount(&self, root: &Path) {
        let state = self.command(Command::MountCartridge {
            slot: 1,
            path: root.join("fm.rom"),
            kind: MapperKind::FmPac,
        });
        assert!(state.error.is_none());
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let end = Instant::now() + Duration::from_secs(8);
        while !self.handle.is_finished() && Instant::now() < end {
            let _ = self.handle.send(Command::Shutdown { discard: true });
            std::thread::sleep(Duration::from_millis(2));
        }
        let joined = matches!(self.handle.join_finished(), Ok(true));
        if !joined {
            std::mem::forget(self.guard.take());
            if !std::thread::panicking() {
                panic!("state-test worker did not join; its owned scratch was retained");
            }
        }
    }
}

#[test]
fn quick_state_fresh_resume_branches_dirty_fmpac_and_readonly_disk_without_source_writes() {
    let fixture = Fixture::new();
    let root = fixture.scratch.path();
    let worker = fixture.worker(true);
    worker.mount(root);
    let dirty = worker.frame();
    assert!(dirty.cartridges[0].as_ref().unwrap().dirty);
    let ordinary = dirty.cartridges[0]
        .as_ref()
        .unwrap()
        .save_path
        .clone()
        .unwrap();
    assert!(!ordinary.exists());
    let source = root.join("source.dsk");
    let disk = msx_disk_image::DiskImage::formatted_720k().bytes().to_vec();
    fs::write(&source, &disk).unwrap();
    worker.command(Command::MountDisk {
        path: source.clone(),
        writable: false,
    });
    let saved = worker.command(Command::QuickSave { slot: 3 });
    assert!(saved.error.is_none(), "{:?}", saved.error);
    assert!(
        !ordinary.exists(),
        "snapshots must not flush/fork ordinary battery bindings"
    );
    let state_path = root.join("local/states/slot-3.msxstate");
    assert!(state_path.exists());
    worker.frame();
    let restored = worker.command(Command::QuickLoad { slot: 3 });
    assert!(restored.error.is_none(), "{:?}", restored.error);
    assert_eq!(
        (restored.cycles, restored.frames),
        (saved.cycles, saved.frames)
    );
    assert!(
        restored.paused && !restored.typing && !restored.boot_control && !restored.trace_enabled
    );
    let branch = restored.state_branch.as_ref().unwrap();
    let file = restored.cartridges[0]
        .as_ref()
        .unwrap()
        .save_path
        .as_ref()
        .unwrap();
    assert!(file.starts_with(&branch.saves_directory));
    let battery = fs::read(file).unwrap();
    assert_eq!(&battery[..16], b"PAC2 BACKUP DATA");
    assert_eq!(battery[16], 0x5a);
    assert!(restored.disk.as_ref().unwrap().write_protected);
    assert!(
        restored
            .disk
            .as_ref()
            .unwrap()
            .path
            .starts_with(&branch.disks_directory)
    );
    assert_eq!(fs::read(&source).unwrap(), disk);
    assert!(!ordinary.exists());
    assert!(worker.command(Command::Save).error.is_none());
    drop(worker);
    let fresh = fixture.worker(false);
    let resumed = fresh.command(Command::LoadState { path: state_path });
    assert!(resumed.error.is_none(), "{:?}", resumed.error);
    assert_eq!(
        (resumed.cycles, resumed.frames),
        (saved.cycles, saved.frames)
    );
    assert!(resumed.running && resumed.paused);
    assert!(resumed.disk.as_ref().unwrap().write_protected);
    assert!(!ordinary.exists());
    assert_eq!(fs::read(source).unwrap(), disk);
}

#[test]
fn corruption_resource_mismatch_and_failed_branch_keep_live_machine_then_retry_succeeds() {
    let fixture = Fixture::new();
    let root = fixture.scratch.path();
    let worker = fixture.worker(true);
    worker.mount(root);
    let before = worker.frame();
    worker.command(Command::QuickSave { slot: 0 });
    let state = root.join("local/states/slot-0.msxstate");
    let original = fs::read(&state).unwrap();
    let broken = root.join("local/states/broken.msxstate");
    let mut bytes = original.clone();
    let end = bytes.len() - 1;
    bytes[end] ^= 1;
    fs::write(&broken, bytes).unwrap();
    for path in [broken, state.clone()] {
        if path == state {
            fs::write(root.join("fm.rom"), vec![0; 65536]).unwrap();
        }
        let failed = worker.command(Command::LoadState { path });
        assert!(failed.error.is_some());
        assert_eq!(
            (failed.cycles, failed.pc, failed.frames),
            (before.cycles, before.pc, before.frames)
        );
        assert!(failed.cartridges[0].as_ref().unwrap().dirty);
        assert!(failed.state_branch.is_none());
    }
    fs::write(root.join("fm.rom"), vec![0xff; 65536]).unwrap();
    // Prevent all branch files from being created. Failure must not bind the
    // old dirty machine to a partially prepared new save directory.
    fs::write(root.join("local/saves"), b"owned directory blocker").unwrap();
    let failed = worker.command(Command::LoadState {
        path: state.clone(),
    });
    assert!(failed.error.is_some());
    assert_eq!(
        (failed.cycles, failed.frames),
        (before.cycles, before.frames)
    );
    assert!(failed.state_branch.is_none());
    assert!(failed.cartridges[0].as_ref().unwrap().dirty);
    fs::remove_file(root.join("local/saves")).unwrap();
    let retry = worker.command(Command::LoadState { path: state });
    assert!(retry.error.is_none(), "{:?}", retry.error);
    assert!(retry.state_branch.is_some() && retry.paused);
    assert!(
        worker
            .command(Command::QuickSave { slot: 10 })
            .error
            .is_some()
    );
    assert_eq!(
        fs::read(root.join("local/states/slot-0.msxstate")).unwrap(),
        original
    );
}

#[test]
fn an_existing_migrated_pac_remains_unchanged_through_restore_save_and_cold_boot() {
    let fixture = Fixture::new();
    let root = fixture.scratch.path();
    let identity = sony_msx::diagnostics::digest::sha256_hex(&vec![0xff; 65536]);
    let ordinary = root
        .join("local/saves")
        .join(format!("cart1-FMPAC-{identity}.sram"));
    fs::create_dir_all(ordinary.parent().unwrap()).unwrap();
    let mut payload = vec![0; 8190];
    payload[0] = 0x33;
    let baseline = msx_disk_storage::PersistentFormat::FmPac
        .encode(&payload)
        .unwrap();
    fs::write(&ordinary, &baseline).unwrap();
    let worker = fixture.worker(true);
    worker.mount(root);
    assert!(worker.frame().cartridges[0].as_ref().unwrap().dirty);
    assert!(
        worker
            .command(Command::QuickSave { slot: 1 })
            .error
            .is_none()
    );
    let restored = worker.command(Command::QuickLoad { slot: 1 });
    assert!(restored.error.is_none(), "{:?}", restored.error);
    let branch = restored.cartridges[0]
        .as_ref()
        .unwrap()
        .save_path
        .clone()
        .unwrap();
    assert_ne!(branch, ordinary);
    assert_eq!(fs::read(&branch).unwrap()[16], 0x5a);
    assert_eq!(fs::read(&ordinary).unwrap(), baseline);
    assert!(worker.command(Command::Save).error.is_none());
    assert!(worker.command(Command::PowerReset).error.is_none());
    let next = worker.frame();
    assert!(
        !next.cartridges[0].as_ref().unwrap().dirty,
        "cold boot must reload the branched battery, not the ordinary save"
    );
    assert_eq!(fs::read(&ordinary).unwrap(), baseline);
    let rom_before = fs::read(root.join("fm.rom")).unwrap();
    assert!(
        worker
            .command(Command::SaveState {
                path: root.join("fm.rom")
            })
            .error
            .is_some()
    );
    assert_eq!(fs::read(root.join("fm.rom")).unwrap(), rom_before);
}
