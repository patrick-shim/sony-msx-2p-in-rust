//! Runtime metadata is optional, read-only, loaded once, and participates in
//! candidate validation before outgoing media can be saved or replaced.
use msx_session::{Command, SessionConfig, SessionHandle, Snapshot};
use sony_msx::{
    devices::cartridge::{MapperKind, detection::rom_sha1},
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

struct Worker(SessionHandle, Option<TempWorkspace>);
impl Worker {
    fn wait(&self, predicate: impl Fn(&Snapshot) -> bool) -> Arc<Snapshot> {
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            let state = self.0.snapshot();
            if predicate(&state) {
                return state;
            }
            assert!(
                !self.0.is_finished() && Instant::now() < deadline,
                "{} {:?}",
                state.status,
                state.error
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    fn command(&self, command: Command) -> Arc<Snapshot> {
        let id = self.0.send_tracked(command).unwrap();
        self.wait(|state| state.command_results.iter().any(|result| result.id == id))
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let until = Instant::now() + Duration::from_secs(8);
        while !self.0.is_finished() && Instant::now() < until {
            let _ = self.0.send(Command::Shutdown { discard: true });
            std::thread::sleep(Duration::from_millis(2));
        }
        let joined = self.0.join_finished();
        if !matches!(joined, Ok(true)) {
            if let Some(scratch) = self.1.take() {
                eprintln!(
                    "Retaining scratch for an unjoined worker: {}",
                    scratch.path().display()
                );
                std::mem::forget(scratch);
            }
            if !std::thread::panicking() {
                panic!("session worker did not finish and join: {joined:?}");
            }
        }
    }
}

fn config(root: &Path) -> SessionConfig {
    let bios = root.join("bios");
    fs::create_dir_all(&bios).unwrap();
    // BIOS-side code programs only slot 1's FM-PAC SRAM, then loops. It runs
    // again on a cartridge cold boot, so the outgoing dirty data is real guest IO.
    let program = [
        0x3e, 4, 0xd3, 0xa8, 0x3e, 0x4d, 0x32, 0xfe, 0x5f, 0x3e, 0x69, 0x32, 0xff, 0x5f, 0x3e,
        0x5a, 0x32, 0, 0x40, 0xc3, 19, 0,
    ];
    for (index, (name, size)) in BiosImages::FILES.into_iter().enumerate() {
        let mut bytes = vec![0; size];
        if index == 0 {
            bytes[..program.len()].copy_from_slice(&program);
        }
        fs::write(bios.join(name), bytes).unwrap();
    }
    let mut config = SessionConfig::for_workspace(root.to_owned());
    config.bios_directory = bios;
    config.start_paused = true;
    config.speed_percent = 1600;
    config
}
fn database(root: &Path, rows: &[(&[u8], &str)]) -> PathBuf {
    let path = root.join("local/catalogs/softwaredb.xml");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut xml = String::from("<softwaredb>");
    for (bytes, kind) in rows {
        let hash: String = rom_sha1(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        xml.push_str(&format!("<software><title>Synthetic exact identity</title><dump><megarom><type>{kind}</type><hash algo=\"sha1\">{hash}</hash></megarom></dump></software>"));
    }
    xml.push_str("</softwaredb>");
    fs::write(&path, xml).unwrap();
    path
}

#[test]
fn startup_loaded_metadata_selects_unknown_rom_once_and_known_unsupported_retains_dirty_cart() {
    let root = TempWorkspace::new("session-software-db");
    let workspace = root.path().to_owned();
    let config = config(&workspace);
    let known = vec![0x55; 131072];
    let blocked = vec![0xaa; 131072];
    let db = database(
        &workspace,
        &[(&known, "ASCII8"), (&blocked, "UnsupportedController")],
    );
    let known_path = workspace.join("known.rom");
    let blocked_path = workspace.join("blocked.rom");
    fs::write(&known_path, &known).unwrap();
    fs::write(&blocked_path, &blocked).unwrap();
    let worker = Worker(SessionHandle::spawn(config).unwrap(), Some(root));
    worker.wait(|state| state.running);
    assert_eq!(worker.0.snapshot().software_database_entries, 2);
    // Replacing the source after startup must not alter the worker's immutable
    // database or introduce filesystem reads during cartridge classification.
    fs::write(db, b"not XML anymore").unwrap();
    let mounted = worker.command(Command::MountCartridgeAuto {
        slot: 1,
        path: known_path.clone(),
    });
    assert!(mounted.error.is_none() && mounted.pending_cartridge_choice.is_none());
    assert_eq!(
        mounted.cartridges[0].as_ref().unwrap().kind,
        MapperKind::Ascii8
    );
    assert_eq!((mounted.cycles, mounted.frames, mounted.pc), (0, 0, 0));
    assert!(
        mounted.cartridges[0]
            .as_ref()
            .unwrap()
            .detection
            .as_ref()
            .unwrap()
            .evidence
            .iter()
            .any(|line| line.contains("Local software database"))
    );

    let battery = workspace.join("battery.rom");
    fs::write(&battery, vec![0; 16384]).unwrap();
    let explicit = worker.command(Command::MountCartridge {
        slot: 1,
        path: battery,
        kind: MapperKind::FmPac,
    });
    assert!(explicit.error.is_none());
    worker.command(Command::SetPaused(false));
    worker.wait(|state| state.cartridges[0].as_ref().is_some_and(|cart| cart.dirty));
    let before = worker.command(Command::SetPaused(true));
    let old = before.cartridges[0].as_ref().unwrap();
    let save = old.save_path.as_ref().unwrap();
    let saved_before = fs::read(save).ok();
    let rejected = worker.command(Command::PlayCartridgeAuto {
        path: blocked_path.clone(),
    });
    assert!(
        rejected
            .error
            .as_ref()
            .is_some_and(|error| error.contains("UnsupportedController"))
    );
    assert!(rejected.pending_cartridge_choice.is_none() && rejected.paused && rejected.powered);
    assert_eq!(
        (rejected.cycles, rejected.frames, rejected.pc),
        (before.cycles, before.frames, before.pc)
    );
    let retained = rejected.cartridges[0].as_ref().unwrap();
    assert_eq!(retained.path, old.path);
    assert!(retained.dirty);
    assert_eq!(
        fs::read(save).ok(),
        saved_before,
        "known unsupported metadata must fail before flushing old SRAM"
    );
    // An explicit user profile remains available even for a known unsupported
    // automatic identity; it is not silently chosen by the worker.
    let explicit = worker.command(Command::MountCartridge {
        slot: 1,
        path: blocked_path,
        kind: MapperKind::Ascii8,
    });
    assert!(explicit.error.is_none() && explicit.pending_cartridge_choice.is_none());
    assert_eq!(
        explicit.cartridges[0].as_ref().unwrap().kind,
        MapperKind::Ascii8
    );
    assert_eq!(fs::read(known_path).unwrap(), known);
}

#[test]
fn missing_disabled_malformed_and_oversized_databases_are_recoverable() {
    for mode in ["missing", "disabled", "malformed", "oversized"] {
        let root = TempWorkspace::new("session-software-db-warning");
        let workspace = root.path().to_owned();
        let mut config = config(&workspace);
        let path = config.software_database.as_ref().unwrap().clone();
        if mode != "missing" {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            if mode == "oversized" {
                fs::File::create(&path)
                    .unwrap()
                    .set_len(16 * 1024 * 1024 + 1)
                    .unwrap();
            } else {
                fs::write(&path, b"<softwaredb><broken>").unwrap();
            }
        }
        if mode == "disabled" {
            config.software_database = None;
        }
        let worker = Worker(SessionHandle::spawn(config).unwrap(), Some(root));
        let ready = worker.wait(|state| state.running);
        assert_eq!(ready.software_database_entries, 0);
        assert_eq!(
            ready.software_database_warning.is_some(),
            matches!(mode, "malformed" | "oversized")
        );
        assert!(ready.bios_error.is_none() && ready.error.is_none());
        if let Some(warning) = &ready.software_database_warning {
            assert!(ready.activity.iter().any(|event| event.message == *warning));
        }
        let mut plain = vec![0; 32768];
        plain[..2].copy_from_slice(b"AB");
        plain[2..4].copy_from_slice(&0x4010u16.to_le_bytes());
        plain[16] = 0xc9;
        let rom = workspace.join("fallback.rom");
        fs::write(&rom, plain).unwrap();
        let mounted = worker.command(Command::MountCartridgeAuto { slot: 1, path: rom });
        assert!(mounted.error.is_none() && mounted.pending_cartridge_choice.is_none());
        assert_eq!(
            mounted.cartridges[0].as_ref().unwrap().kind,
            MapperKind::Normal
        );
    }
}
