//! Real Sony firmware, authored cartridges and isolated host persistence.
//! Only workspace BIOS copies are read; temporary outputs are automatically cleaned.
use msx_session::{Command, SendError, SessionConfig, SessionHandle, Snapshot};
use sony_msx::{
    devices::cartridge::{MapperKind, detection::DetectionDecision},
    machine::BiosImages,
};
use std::{
    fs,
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

struct Fixture {
    root: PathBuf,
    config: SessionConfig,
    _scratch: TempWorkspace,
}
impl Fixture {
    fn new(label: &str) -> Self {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        let source = workspace.join("local/bios");
        BiosImages::load(&source).expect("import the workspace Sony BIOS assets first");
        let scratch = TempWorkspace::new(&format!("native-worker-{label}"));
        let root = scratch.path().to_path_buf();
        fs::create_dir_all(root.join("local/bios")).unwrap();
        for (name, size) in BiosImages::FILES {
            let bytes = fs::read(source.join(name)).unwrap();
            assert_eq!(bytes.len(), size);
            create(&root.join("local/bios").join(name), &bytes);
        }
        let mut config = SessionConfig::for_workspace(root.clone());
        config.start_paused = true;
        config.speed_percent = 1600;
        Self {
            root,
            config,
            _scratch: scratch,
        }
    }
    fn spawn(&self) -> Worker {
        let worker = Worker(SessionHandle::spawn(self.config.clone()).unwrap());
        worker.wait("paused machine initialized", |s| s.running && s.paused);
        worker
    }
}
fn create(path: &Path, bytes: &[u8]) {
    use std::io::Write;
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .unwrap()
        .write_all(bytes)
        .unwrap();
}
struct Worker(SessionHandle);
impl Worker {
    fn send(&self, command: Command) {
        self.0.send(command).unwrap();
    }
    fn result(&self, label: &str, command: Command) -> Arc<Snapshot> {
        let processed = self.0.snapshot().metrics.commands_processed;
        self.send(command);
        self.wait(label, |s| {
            s.metrics.commands_processed > processed && !s.busy
        })
    }
    fn wait(&self, label: &str, condition: impl Fn(&Snapshot) -> bool) -> Arc<Snapshot> {
        let deadline = Instant::now() + Duration::from_secs(25);
        loop {
            let snapshot = self.0.snapshot();
            if condition(&snapshot) {
                return snapshot;
            }
            assert!(
                Instant::now() < deadline && !self.0.is_finished(),
                "{label}: status={}, error={:?}, frames={},pc={:04X},screen={}",
                snapshot.status,
                snapshot.error,
                snapshot.frames,
                snapshot.pc,
                snapshot.screen_text
            );
            std::thread::sleep(Duration::from_millis(3));
        }
    }
    fn basic(&self) -> Arc<Snapshot> {
        self.wait("real Disk BASIC ready", |s| {
            s.screen_text.contains("BASIC") && s.screen_text.lines().any(|line| line.trim() == "Ok")
        })
    }
    fn type_and_settle(&self, command: &str) -> Arc<Snapshot> {
        let processed = self.0.snapshot().metrics.commands_processed;
        self.send(Command::TypeText(command.into()));
        let typed = self.wait("keyboard sequencer completed", |s| {
            s.metrics.commands_processed > processed && !s.typing && s.error.is_none()
        });
        self.wait("firmware disk operation settled", |s| {
            s.frames >= typed.frames + 240 && !s.typing && s.disk.as_ref().is_none_or(|d| !d.busy)
        })
    }
    fn close(&self) {
        self.send(Command::Shutdown { discard: false });
        self.wait("successful close", |s| s.shutdown_complete);
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !self.0.is_finished() && Instant::now() < deadline {
            match self.0.send(Command::Shutdown { discard: true }) {
                Ok(()) | Err(SendError::Full) => {}
                Err(SendError::Closed) => break,
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = self.0.join_finished();
    }
}
fn cartridge(size: usize, addresses: &[u16]) -> Vec<u8> {
    let mut rom = vec![0xff; size];
    rom[..16].fill(0);
    rom[..2].copy_from_slice(b"AB");
    rom[2..4].copy_from_slice(&0x4020_u16.to_le_bytes());
    let mut program = Vec::new();
    for &address in addresses {
        program.extend([0x3e, 0, 0x32]);
        program.extend(address.to_le_bytes());
    }
    program.push(0xc9);
    rom[0x20..0x20 + program.len()].copy_from_slice(&program);
    rom
}

fn battery_cartridge() -> Vec<u8> {
    let mut rom = cartridge(16384, &[]);
    rom[2..4].copy_from_slice(&0x6020_u16.to_le_bytes());
    rom[0x18..0x20].copy_from_slice(b"PAC2OPLL");
    let mut code = Vec::new();
    for (address, value) in [
        (0x5ffe_u16, 0x4d),
        (0x5fff, 0x69),
        (0x4000, 0x5a),
        (0x5ffe, 0),
    ] {
        code.extend([0x3e, value, 0x32]);
        code.extend(address.to_le_bytes());
    }
    code.push(0xc9);
    let [lo, hi] = (code.len() as u16).to_le_bytes();
    let bootstrap = [
        0x21, 0x40, 0x60, 0x11, 0x00, 0xc1, 0x01, lo, hi, 0xed, 0xb0, 0xcd, 0x00, 0xc1, 0xc9,
    ];
    rom[0x2020..0x2020 + bootstrap.len()].copy_from_slice(&bootstrap);
    rom[0x2040..0x2040 + code.len()].copy_from_slice(&code);
    rom
}

#[test]
fn real_bios_cartridge_init_dirties_sram_then_host_save_reloads_without_fake_memory_writes() {
    let f = Fixture::new("battery");
    let rom = f.root.join("fm.rom");
    create(&rom, &battery_cartridge());
    let plain = f.root.join("plain.rom");
    create(&plain, &cartridge(32768, &[]));
    let ambiguous = f.root.join("ascii.rom");
    create(
        &ambiguous,
        &cartridge(131072, &[0x6000, 0x6800, 0x7000, 0x7800]),
    );
    let malformed = f.root.join("bad.rom");
    create(&malformed, b"bad size");
    let writer = f.spawn();
    writer.send(Command::SetPaused(false));
    writer.basic();
    writer.send(Command::SetPaused(true));
    let before_insert = writer.wait("pause the already running BASIC machine", |s| s.paused);
    assert!(before_insert.cycles > 1_000_000);
    writer.send(Command::MountCartridgeAuto {
        slot: 1,
        path: rom.clone(),
    });
    let mounted = writer.wait("auto FM-PAC mount", |s| s.cartridges[0].is_some());
    let cart = mounted.cartridges[0].as_ref().unwrap();
    assert!(mounted.paused);
    assert_eq!(
        mounted.cycles, 0,
        "successful insertion must cold boot without an extra reset command"
    );
    assert_eq!(mounted.frames, 0);
    assert_eq!(cart.kind, MapperKind::FmPac);
    let target = cart.save_path.clone().unwrap();
    assert!(!target.exists());
    writer.send(Command::SetTrace(true));
    writer.send(Command::SetPaused(false));
    writer.basic();
    writer.wait("real cartridge INIT wrote SRAM", |s| {
        s.cartridges[0].as_ref().is_some_and(|c| c.dirty)
    });
    writer.send(Command::Capture {
        directory: f.root.join("artifacts/battery-trace"),
    });
    writer.wait("battery trace captured", |s| {
        s.status.starts_with("Capture written:")
    });
    eprintln!("Battery diagnostic capture: {}", f.root.display());
    writer.send(Command::SetPaused(true));
    let preserved = writer.wait("pause with real guest SRAM changes", |s| s.paused);
    for path in [&ambiguous, &malformed] {
        let rejected = writer.result(
            "ambiguous or invalid ROM is transactional",
            Command::MountCartridgeAuto {
                slot: 1,
                path: path.clone(),
            },
        );
        assert_eq!(rejected.cycles, preserved.cycles);
        assert_eq!(rejected.frames, preserved.frames);
        assert_eq!(
            rejected.cartridges[0].as_ref().unwrap().kind,
            MapperKind::FmPac
        );
        assert!(rejected.cartridges[0].as_ref().unwrap().dirty);
    }
    writer.result("cancel does not reset", Command::DismissCartridgeChoice);
    // Simulate a concurrent creator of precisely this owned battery save.
    let mut external = b"PAC2 BACKUP DATA".to_vec();
    external.resize(8206, 0);
    create(&target, &external);
    let rejected = writer.result(
        "failed outgoing save does not reset",
        Command::MountCartridgeAuto {
            slot: 1,
            path: plain.clone(),
        },
    );
    assert!(rejected.error.is_some());
    assert_eq!(rejected.cycles, preserved.cycles);
    assert_eq!(rejected.frames, preserved.frames);
    assert_eq!(
        rejected.cartridges[0].as_ref().unwrap().kind,
        MapperKind::FmPac
    );
    assert!(rejected.cartridges[0].as_ref().unwrap().dirty);
    assert_eq!(fs::read(&target).unwrap(), external);
    fs::remove_file(&target).unwrap(); // Restore this fixture's original absent baseline.
    let accepted = writer.result(
        "retry saves old SRAM and reboots atomically",
        Command::MountCartridgeAuto {
            slot: 1,
            path: plain,
        },
    );
    assert!(accepted.error.is_none(), "{:?}", accepted.error);
    assert_eq!(
        accepted.cartridges[0].as_ref().unwrap().kind,
        MapperKind::Normal
    );
    assert_eq!(accepted.cycles, 0);
    assert_eq!(accepted.frames, 0);
    let encoded = fs::read(&target).unwrap();
    assert_eq!(encoded.len(), 8206);
    assert_eq!(&encoded[..16], b"PAC2 BACKUP DATA");
    assert_eq!(encoded[16], 0x5a);
    writer.close();
    drop(writer);

    let reader = f.spawn();
    reader.send(Command::MountCartridgeAuto { slot: 1, path: rom });
    reader.wait("fresh FM-PAC restored", |s| s.cartridges[0].is_some());
    reader.send(Command::SetPaused(false));
    let basic = reader.basic();
    // INIT writes the same value again. If host restoration failed, its write
    // would change the default zero byte and make the new cartridge dirty.
    assert!(!basic.cartridges[0].as_ref().unwrap().dirty);
    assert_eq!(fs::read(&target).unwrap(), encoded);
    create(&f.root.join("result.txt"), b"PASS: ROM insertion alone cold-booted real BIOS and called FM-PAC INIT; ambiguous/invalid/failed-save attempts retained exact paused cycles and dirty cartridge. Retried insertion saved PAC byte5A and rebooted atomically; fresh VM restored it and identical guest write stayed clean.\n");
    eprintln!("Native battery worker evidence: {}", f.root.display());
    reader.close();
}

#[test]
fn real_firmware_worker_auto_selects_supported_roms_but_keeps_ambiguous_media_pending() {
    let f = Fixture::new("rom");
    for (name, bytes) in [
        ("plain.rom", cartridge(32768, &[])),
        ("scc.rom", cartridge(131072, &[0x5000, 0x9000, 0xb000])),
        (
            "ascii.rom",
            cartridge(131072, &[0x6000, 0x6800, 0x7000, 0x7800]),
        ),
    ] {
        create(&f.root.join(name), &bytes);
    }
    let worker = f.spawn();
    for (slot, name, kind) in [
        (1, "plain.rom", MapperKind::Normal),
        (2, "scc.rom", MapperKind::KonamiScc),
    ] {
        worker.send(Command::MountCartridgeAuto {
            slot,
            path: f.root.join(name),
        });
        let mounted = worker.wait("automatic real-ROM slot mount", |s| {
            s.cartridges[(slot - 1) as usize]
                .as_ref()
                .is_some_and(|c| c.kind == kind)
        });
        let report = mounted.cartridges[(slot - 1) as usize]
            .as_ref()
            .unwrap()
            .detection
            .as_ref()
            .unwrap();
        assert_eq!(report.decision, DetectionDecision::Automatic(kind));
    }
    worker.send(Command::MountCartridgeAuto {
        slot: 1,
        path: f.root.join("ascii.rom"),
    });
    let pending = worker.wait("ambiguous family publishes choice", |s| {
        s.pending_cartridge_choice.is_some()
    });
    assert_eq!(
        pending.cartridges[0].as_ref().unwrap().kind,
        MapperKind::Normal
    );
    assert!(
        pending
            .pending_cartridge_choice
            .as_ref()
            .unwrap()
            .report
            .candidates
            .contains(&MapperKind::Ascii8Sram8)
    );
    worker.send(Command::DismissCartridgeChoice);
    worker.wait("dismiss retains mounted ROM", |s| {
        s.pending_cartridge_choice.is_none()
    });
    worker.send(Command::SetPaused(false));
    worker.basic(); // Both authored cartridge INIT routines return through the real BIOS.
    let printed = worker.type_and_settle("PRINT 6*7");
    assert!(printed.screen_text.lines().any(|line| line.trim() == "42"));
    create(
        &f.root.join("result.txt"),
        format!(
            "PASS: automatic Normal/SCC, ambiguous retained, real BIOS BASIC printed42.\n{}",
            printed.screen_text
        )
        .as_bytes(),
    );
    eprintln!("Native ROM worker evidence: {}", f.root.display());
    worker.close();
}

#[test]
fn real_disk_basic_save_conflict_is_recoverable_and_fresh_vm_loads_saved_program() {
    let f = Fixture::new("disk");
    let path = f.root.join("local/disks/save.dsk");
    let blank = msx_disk_image::DiskImage::formatted_720k().bytes().to_vec();
    create(&path, &blank);
    let writer = f.spawn();
    writer.send(Command::MountDisk {
        path: path.clone(),
        writable: true,
    });
    writer.wait("mounted blank writable disk", |s| s.disk.is_some());
    writer.send(Command::SetPaused(false));
    let boot = writer.basic();
    assert!(boot.screen_text.contains("Disk BASIC"));
    let saved = writer.type_and_settle("10 PRINT 42\nSAVE \"NATIVE.BAS\",A");
    assert!(saved.disk.as_ref().unwrap().dirty, "{}", saved.screen_text);
    assert!(!saved.screen_text.to_ascii_lowercase().contains("error"));
    writer.send(Command::SetPaused(true));
    writer.wait("pause before external edit", |s| s.paused);
    assert_eq!(
        fs::read(&path).unwrap(),
        blank,
        "guest writes stay dirty until host save"
    );
    let mut external = blank.clone();
    external[1024] = 0xc7;
    fs::write(&path, &external).unwrap(); // Deliberate optimistic conflict in owned fixture only.
    let attempt = writer.0.snapshot().shutdown_attempt;
    writer.send(Command::Shutdown { discard: false });
    let failed = writer.wait("failed close publishes its own result", |s| {
        s.shutdown_attempt > attempt && s.shutdown_error.is_some()
    });
    assert!(failed.paused && !failed.shutdown_complete);
    assert!(failed.disk.as_ref().unwrap().dirty);
    assert!(!writer.0.is_finished());
    assert_eq!(fs::read(&path).unwrap(), external);
    fs::write(&path, &blank).unwrap(); // Repair exactly this test's original host baseline.
    writer.send(Command::Save);
    writer.wait("repaired baseline flushes", |s| {
        s.disk.as_ref().is_some_and(|d| !d.dirty) && s.error.is_none()
    });
    let persisted = fs::read(&path).unwrap();
    assert!(persisted.windows(11).any(|bytes| bytes == b"NATIVE  BAS"));
    assert!(
        persisted
            .windows(b"10 PRINT 42\r\n\x1a".len())
            .any(|bytes| bytes == b"10 PRINT 42\r\n\x1a")
    );
    writer.close();
    drop(writer);

    let reader = f.spawn();
    reader.send(Command::MountDisk {
        path: path.clone(),
        writable: false,
    });
    reader.wait("fresh read-only mount", |s| s.disk.is_some());
    reader.send(Command::SetPaused(false));
    reader.basic();
    let ran = reader.type_and_settle("LOAD \"NATIVE.BAS\"\nRUN");
    assert!(
        ran.screen_text.lines().any(|line| line.trim() == "42"),
        "{}",
        ran.screen_text
    );
    let rejected = reader.type_and_settle("SAVE \"NO.BAS\",A");
    assert!(
        rejected
            .screen_text
            .to_ascii_lowercase()
            .contains("protect")
    );
    assert_eq!(fs::read(&path).unwrap(), persisted);
    assert!(!rejected.disk.as_ref().unwrap().dirty);
    create(&f.root.join("result.txt"),format!("PASS: real BASIC SAVE, close conflict retained dirty data, repair/retry, fresh LOAD/RUN42 and write protection.\nConflict: {:?}\n{}",failed.shutdown_error,ran.screen_text).as_bytes());
    eprintln!("Native disk worker evidence: {}", f.root.display());
    reader.close();
}
