//! Exact external media acceptance for the offline CC0 catalog route.
//! No downloads, native window, OS input, or writes to supplied media/saves.
//! MSX_CATALOG_ROM_DIR can name an installed fixture collection. Default tests
//! remain ignored because these three copyrighted ROMs are not distributed.
use msx_session::{Command, SessionConfig, SessionHandle, Snapshot};
use sony_msx::{
    devices::cartridge::{
        MapperKind,
        catalog::{CatalogMapper, lookup_rom},
        detection::{DetectionDecision, detect_rom},
    },
    diagnostics::digest::sha256_hex,
};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
mod scratch {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/support/temp_workspace.rs"
    ));
}

struct Worker(SessionHandle);
impl Worker {
    fn wait(&self, test: impl Fn(&Snapshot) -> bool) -> Arc<Snapshot> {
        let deadline = Instant::now() + Duration::from_secs(90);
        loop {
            let state = self.0.snapshot();
            assert!(
                state.error.is_none() && state.bios_error.is_none(),
                "{} {:?} {:?}",
                state.status,
                state.error,
                state.bios_error
            );
            assert!(state.pending_cartridge_choice.is_none());
            assert!(
                state.frames < 20_000,
                "bounded real-game frame budget exceeded"
            );
            if test(&state) {
                return state;
            }
            assert!(
                !self.0.is_finished() && Instant::now() < deadline,
                "worker timeout: {} pc{:04x}",
                state.status,
                state.pc
            );
            thread::sleep(Duration::from_millis(2));
        }
    }
    fn command(&self, command: Command) -> Arc<Snapshot> {
        let id = self.0.send_tracked(command).unwrap();
        let state = self.wait(|s| s.command_results.iter().any(|r| r.id == id));
        let result = &state
            .command_results
            .iter()
            .find(|r| r.id == id)
            .unwrap()
            .result;
        assert!(result.is_ok(), "{result:?}");
        state
    }
    fn run(&self, frames: u64) -> Arc<Snapshot> {
        let start = self.0.snapshot().frames;
        self.command(Command::SetPaused(false));
        self.wait(|s| s.frames >= start + frames);
        self.command(Command::SetPaused(true))
    }
    fn key(&self, column: u8) {
        self.command(Command::SetPaused(false));
        self.command(Command::PulseKey {
            row: 8,
            column,
            frames: 30,
        });
        self.run(38);
    }
    fn space(&self) {
        self.key(0);
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(8);
        while !self.0.is_finished() && Instant::now() < deadline {
            let _ = self.0.send(Command::Shutdown { discard: true });
            thread::sleep(Duration::from_millis(2));
        }
        let _ = self.0.join_finished();
    }
}

fn supplied_rom(repository: &Path, hash: &str, bytes: u64) -> PathBuf {
    let root = std::env::var_os("MSX_CATALOG_ROM_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| repository.join("roms"));
    let mut pending = vec![root];
    let mut entries = 0;
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(directory).unwrap() {
            let entry = entry.unwrap();
            entries += 1;
            assert!(
                entries <= 2048,
                "set MSX_CATALOG_ROM_DIR to a bounded fixture collection"
            );
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                pending.push(entry.path());
            } else if kind.is_file()
                && entry.metadata().unwrap().len() == bytes
                && entry
                    .path()
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("rom"))
                && sha256_hex(&fs::read(entry.path()).unwrap()) == hash
            {
                return entry.path();
            }
        }
    }
    panic!("required supplied ROM hash {hash} not found");
}

fn knightmare_title(state: &Snapshot) -> bool {
    let Some(frame) = &state.video else {
        return false;
    };
    let pixels = frame.pixels.as_chunks::<3>().0;
    let red = pixels
        .iter()
        .filter(|p| p[0] > 150 && p[1] < 100 && p[2] < 100)
        .count();
    let white = pixels.iter().filter(|p| **p == [255; 3]).count();
    let green = pixels.iter().filter(|p| p[1] > p[0] && p[1] > p[2]).count();
    state.mode == "Graphic2" && red > 100 && white > 100 && green < 500
}

fn actual_catalog_game(hash: &str, bytes: u64, expected: MapperKind) {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let rom = supplied_rom(&repository, hash, bytes);
    let original = fs::read(&rom).unwrap();
    let metadata = lookup_rom(&original).expect("exact media must resolve through offline catalog");
    assert_eq!(metadata.rom_bytes, bytes as u32);
    assert_eq!(metadata.mapper, CatalogMapper::Profile(expected));
    assert_eq!(
        detect_rom(&original).decision,
        DetectionDecision::Automatic(expected)
    );
    let fixture = scratch::TempWorkspace::new("catalog-real-rom");
    let fmpac = repository.join("roms/fmpac/fmpac.rom");
    let fmpac_hash = sha256_hex(&fs::read(&fmpac).unwrap());
    let mut config = SessionConfig::for_workspace(fixture.path().to_owned());
    config.bios_directory = repository.join("local/bios");
    config.startup_fmpac_rom = Some(fmpac.clone());
    config.start_paused = true;
    config.speed_percent = 1600;
    let worker = Worker(SessionHandle::spawn(config).unwrap());
    worker.wait(|s| s.running);
    let installed = worker.command(Command::PlayCartridgeAuto { path: rom.clone() });
    assert!(!installed.paused && installed.powered);
    assert_eq!(installed.cartridges[0].as_ref().unwrap().kind, expected);
    assert_eq!(
        installed.cartridges[0]
            .as_ref()
            .unwrap()
            .detection
            .as_ref()
            .unwrap()
            .decision,
        DetectionDecision::Automatic(expected)
    );
    if expected == MapperKind::KonamiScc {
        // This bounded oracle is the observed attract-mode ship/weapon HUD.
        // It exercises actual banks/rendering, not manual level entry.
        worker.run(11_000);
    } else if expected == MapperKind::Normal {
        worker.run(1800);
        worker.key(7); // Interrupt the attract scene, rather than firing in it.
        let mut title = worker.run(180);
        for _ in 0..4 {
            if knightmare_title(&title) {
                break;
            }
            worker.key(7);
            title = worker.run(120);
        }
        assert!(
            knightmare_title(&title),
            "the actual title must precede new-game input"
        );
        worker.space();
        worker.run(900); // Includes the game's STAGE01 announcement.
    } else {
        worker.run(600);
        worker.space();
        worker.run(600);
        worker.space();
        worker.run(2400);
        if expected == MapperKind::Ascii16 {
            worker.space();
            worker.run(1200);
        }
    }
    let stage = worker.0.snapshot();
    assert!(!stage.screen_text.contains("MSX BASIC"));
    assert_eq!(
        stage.cartridges[1].as_ref().unwrap().kind,
        MapperKind::FmPac
    );
    assert_eq!(
        stage.cartridges[1]
            .as_ref()
            .unwrap()
            .path
            .canonicalize()
            .unwrap(),
        fmpac.canonicalize().unwrap()
    );
    let frame = stage.video.as_deref().unwrap();
    assert_eq!(frame.width, 256);
    let pixels = frame.pixels.as_chunks::<3>().0;
    assert!(pixels.iter().copied().collect::<BTreeSet<_>>().len() >= 6);
    assert!(pixels.iter().filter(|p| **p != [0, 0, 0]).count() > 2500);
    match expected {
        MapperKind::Normal => {
            assert_eq!(stage.mode, "Graphic2");
            let green = (16..160)
                .flat_map(|y| (32..224).map(move |x| pixels[y * 256 + x]))
                .filter(|p| p[1] > p[0] && p[1] > p[2])
                .count();
            assert!(
                green > 6000,
                "Knightmare's scrolling green field must replace blank/title"
            );
        }
        MapperKind::Ascii16 => {
            assert_eq!(stage.mode, "Graphic4");
            assert!(
                pixels[..256 * 12]
                    .iter()
                    .filter(|p| **p == [255; 3])
                    .count()
                    > 40,
                "Aleste's top score/weapon HUD must replace the title menu"
            );
        }
        MapperKind::KonamiScc => {
            assert_eq!(stage.mode, "Graphic2");
            assert!(
                pixels[256 * 176..]
                    .iter()
                    .filter(|p| **p != [0, 0, 0])
                    .count()
                    > 250,
                "Nemesis2's bottom weapon/score HUD must be visible"
            );
        }
        _ => unreachable!("reviewed exact profiles only"),
    }
    drop(worker);
    assert_eq!(fs::read(rom).unwrap(), original);
    assert_eq!(sha256_hex(&fs::read(fmpac).unwrap()), fmpac_hash);
}

#[test]
#[ignore = "requires supplied Knightmare1405 ROM, genuine Sony BIOS and FM-PAC"]
fn catalog_knightmare_plain_rom_auto_reaches_scrolling_stage() {
    actual_catalog_game(
        "6e7a8a2d2fadc078ec9043deee804cfa5efcf2eb64f2fb6291a5161776220cf6",
        32768,
        MapperKind::Normal,
    );
}
#[test]
#[ignore = "requires supplied Nemesis2 GoodMSX888 ROM, genuine Sony BIOS and FM-PAC"]
fn catalog_nemesis_two_scc_rom_auto_reaches_attract_weapon_hud() {
    actual_catalog_game(
        "227113f94d9900cb48d2f9e88627224dd8cc3d9504614a01e94cf6b23ba508dc",
        131072,
        MapperKind::KonamiScc,
    );
}
#[test]
#[ignore = "requires supplied Aleste GoodMSX50 ROM, genuine Sony BIOS and FM-PAC"]
fn catalog_original_aleste_ascii16_rom_auto_reaches_active_stage() {
    actual_catalog_game(
        "42a0470e9ff22881039e4fdfdbed3b3348c07fb3a7a21591cca49a93d85d977e",
        262144,
        MapperKind::Ascii16,
    );
}
