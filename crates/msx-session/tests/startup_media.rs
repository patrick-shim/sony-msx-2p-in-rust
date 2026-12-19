//! Initial optional FM-PAC composition uses ordinary ROM reads and battery
//! files. Synthetic assets are owned fixtures, never copies of user saves.
use msx_session::{Command, SessionConfig, SessionHandle, Snapshot};
use sony_msx::{devices::cartridge::MapperKind, machine::BiosImages};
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

fn fixture(program: &[u8]) -> TempWorkspace {
    let root = TempWorkspace::new("startup-media");
    fs::create_dir_all(root.join("local/bios")).unwrap();
    for (index, (name, length)) in BiosImages::FILES.into_iter().enumerate() {
        let mut bytes = vec![0; length];
        if index == 0 {
            bytes[..program.len()].copy_from_slice(program);
        }
        fs::write(root.join("local/bios").join(name), bytes).unwrap();
    }
    root
}
fn fmpac(root: &Path) -> PathBuf {
    let path = root.join("roms/fmpac/fmpac.rom");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut rom = vec![0; 65536];
    rom[..2].copy_from_slice(b"AB");
    rom[0x18..0x20].copy_from_slice(b"PAC2OPLL");
    fs::write(&path, rom).unwrap();
    path
}
struct Worker(SessionHandle);
impl Worker {
    fn new(root: &Path, startup: Option<PathBuf>) -> Self {
        let mut config = SessionConfig::for_workspace(root.to_owned());
        config.start_paused = true;
        config.startup_fmpac_rom = startup;
        let worker = Self(SessionHandle::spawn(config).unwrap());
        worker.wait(|s| s.running || s.bios_error.is_some());
        worker
    }
    fn wait(&self, test: impl Fn(&Snapshot) -> bool) -> Arc<Snapshot> {
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            let snapshot = self.0.snapshot();
            if test(&snapshot) {
                return snapshot;
            }
            assert!(
                Instant::now() < deadline && !self.0.is_finished(),
                "{} {:?}",
                snapshot.status,
                snapshot.error
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    fn command(&self, command: Command) -> Arc<Snapshot> {
        let id = self.0.send_tracked(command).unwrap();
        self.wait(|s| s.command_results.iter().any(|r| r.id == id))
    }
    fn frame(&self) -> Arc<Snapshot> {
        let frame = self.0.snapshot().frames;
        self.command(Command::StepFrame);
        self.wait(|s| s.frames > frame && s.paused)
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !self.0.is_finished() && Instant::now() < deadline {
            let _ = self.0.send(Command::Shutdown { discard: true });
            std::thread::sleep(Duration::from_millis(2));
        }
        let _ = self.0.join_finished();
    }
}

#[test]
fn startup_fmpac_precedes_the_first_guest_instruction_and_battery_survives_reopen() {
    // Slot2 page1; check its PAC identifier, write a battery byte through the
    // real unlock protocol, then drive CAPS on. HALT keeps the result stable.
    let mut program = vec![
        0x3e, 0x82, 0xd3, 0xab, 0x3e, 8, 0xd3, 0xa8, 0x3a, 0x18, 0x40, 0xfe, b'P', 0x20, 0xfe,
    ];
    for (address, value) in [
        (0x5ffeu16, 0x4d),
        (0x5fff, 0x69),
        (0x4000, 0x5a),
        (0x5ffe, 0),
    ] {
        program.extend([0x3e, value, 0x32]);
        program.extend(address.to_le_bytes());
    }
    program.extend([0x3e, 0, 0xd3, 0xaa, 0x76, 0x18, 0xfd]);
    let root = fixture(&program);
    let rom = fmpac(root.path());
    let original = fs::read(&rom).unwrap();
    let save;
    {
        let worker = Worker::new(root.path(), Some(rom.clone()));
        let initial = worker.0.snapshot();
        assert_eq!((initial.cycles, initial.frames, initial.pc), (0, 0, 0));
        assert_eq!(
            initial.cartridges[1].as_ref().unwrap().kind,
            MapperKind::FmPac
        );
        assert!(initial.startup_warning.is_none());
        let played = worker.frame();
        assert!(played.devices.caps_led && played.cartridges[1].as_ref().unwrap().dirty);
        save = played.cartridges[1]
            .as_ref()
            .unwrap()
            .save_path
            .clone()
            .unwrap();
        assert!(worker.command(Command::Save).error.is_none());
        assert_eq!(fs::read(&save).unwrap()[16], 0x5a);
        let reset = worker.command(Command::PowerReset);
        assert_eq!((reset.cycles, reset.frames, reset.pc), (0, 0, 0));
        assert!(!worker.frame().cartridges[1].as_ref().unwrap().dirty);
    }
    {
        let worker = Worker::new(root.path(), Some(rom.clone()));
        // Rewriting the same byte stays clean only if the saved byte loaded.
        assert!(!worker.frame().cartridges[1].as_ref().unwrap().dirty);
        let replacement = root.join("user.rom");
        fs::write(&replacement, vec![0; 32768]).unwrap();
        worker.command(Command::MountCartridge {
            slot: 2,
            path: replacement,
            kind: MapperKind::Normal,
        });
        assert_eq!(
            worker.command(Command::PowerReset).cartridges[1]
                .as_ref()
                .unwrap()
                .kind,
            MapperKind::Normal
        );
        worker.command(Command::EjectCartridge {
            slot: 2,
            discard: false,
        });
        assert!(worker.command(Command::PowerReset).cartridges[1].is_none());
    }
    assert_eq!(fs::read(&rom).unwrap(), original);
    assert_eq!(fs::read(save).unwrap()[16], 0x5a);
}

#[test]
fn missing_or_invalid_optional_fmpac_warns_without_blocking_bios_or_fabricating_a_cart() {
    let root = fixture(&[0x76]);
    let missing = root.join("roms/fmpac/fmpac.rom");
    {
        let worker = Worker::new(root.path(), Some(missing.clone()));
        let state = worker.0.snapshot();
        assert!(state.running && state.bios_error.is_none() && state.error.is_none());
        assert!(state.startup_warning.is_some());
        assert!(state.cartridges[1].is_none());
    }
    fs::create_dir_all(missing.parent().unwrap()).unwrap();
    fs::write(&missing, vec![0; 65536]).unwrap();
    let worker = Worker::new(root.path(), Some(missing));
    let state = worker.0.snapshot();
    assert!(state.running && state.startup_warning.is_some() && state.cartridges[1].is_none());
}

#[test]
fn genuine_startup_fmpac_and_sony_bios_reach_basic_and_execute_keyboard_arithmetic() {
    use sony_msx::devices::cartridge::detection::{DetectionDecision, detect_rom};
    use sony_msx::diagnostics::digest::sha256_hex;
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let rom = repository.join("roms/fmpac/fmpac.rom");
    let bytes =
        fs::read(&rom).expect("import the genuine startup FM-PAC into roms/fmpac/fmpac.rom");
    let hash = sha256_hex(&bytes);
    assert_eq!(
        hash,
        "3cfe44646b69a622656b96305f1b975f48ca018839f7946895f7a1352d9720aa"
    );
    assert_eq!(
        detect_rom(&bytes).decision,
        DetectionDecision::Automatic(MapperKind::FmPac)
    );
    let root = TempWorkspace::new("startup-real-fmpac");
    let mut config = SessionConfig::for_workspace(root.path().to_owned());
    config.bios_directory = repository.join("local/bios");
    config.startup_fmpac_rom = Some(rom.clone());
    config.start_paused = true;
    config.speed_percent = 1600;
    let worker = Worker(SessionHandle::spawn(config).unwrap());
    let initial = worker.wait(|s| s.running || s.bios_error.is_some());
    assert!(
        initial.bios_error.is_none(),
        "local Sony BIOS assets are required: {:?}",
        initial.bios_error
    );
    assert_eq!((initial.cycles, initial.frames, initial.pc), (0, 0, 0));
    assert_eq!(
        initial.cartridges[1].as_ref().unwrap().kind,
        MapperKind::FmPac
    );
    assert_eq!(
        initial.cartridges[1]
            .as_ref()
            .unwrap()
            .detection
            .as_ref()
            .unwrap()
            .decision,
        DetectionDecision::Automatic(MapperKind::FmPac)
    );
    worker.command(Command::SetPaused(false));
    worker.wait(|s| {
        assert!(
            s.frames < 2000,
            "Sony/FM-PAC startup exceeded guest frame budget"
        );
        s.screen_text.contains("BASIC") && s.screen_text.lines().any(|line| line.trim() == "Ok")
    });
    worker.command(Command::TypeText("PRINT 2+2".into()));
    worker.wait(|s| !s.typing && s.screen_text.lines().any(|line| line.trim() == "4"));
    assert_eq!(sha256_hex(&fs::read(rom).unwrap()), hash);
}

fn supplied_rom(variable: &str, expected: &str, length: u64) -> PathBuf {
    if let Some(path) = std::env::var_os(variable) {
        return path.into();
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../roms");
    let mut pending = vec![root];
    let mut inspected = 0;
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).expect("installed ROM library is required") {
            let entry = entry.unwrap();
            let kind = entry.file_type().unwrap();
            inspected += 1;
            assert!(
                inspected <= 512,
                "bounded opt-in ROM search exceeded512entries; set {variable}"
            );
            if kind.is_dir() {
                pending.push(entry.path());
            } else if kind.is_file()
                && entry.metadata().unwrap().len() == length
                && entry
                    .path()
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("rom"))
            {
                let bytes = fs::read(entry.path()).unwrap();
                if sony_msx::diagnostics::digest::sha256_hex(&bytes) == expected {
                    return entry.path();
                }
            }
        }
    }
    panic!("supplied ROM hash {expected} is missing; set {variable}");
}

const RTYPE_SHA256: &str = "51475af0f566c37ede30981ade8ac638dca1d30b30690250f9c03ac37699d9e3";

fn rtype_white_pixels(
    state: &Snapshot,
    xs: std::ops::Range<usize>,
    ys: std::ops::Range<usize>,
) -> usize {
    let Some(video) = &state.video else {
        return 0;
    };
    if (video.width, video.height) != (256, 192) {
        return 0;
    }
    ys.flat_map(|y| xs.clone().map(move |x| (y * 256 + x) * 3))
        .filter(|&offset| video.pixels[offset..offset + 3] == [255, 255, 255])
        .count()
}
fn rtype_ship_x(state: &Snapshot) -> Option<f64> {
    let video = state.video.as_ref()?;
    if (video.width, video.height) != (256, 192) {
        return None;
    }
    let mut count = 0;
    let mut sum = 0;
    // In the opening stage the compact white R-9 hull is the only white actor
    // in this strip; terrain and the score panel are below it, enemies to its right.
    for y in 80..112 {
        for x in 0..160 {
            let offset = (y * 256 + x) * 3;
            if video.pixels[offset..offset + 3] == [255, 255, 255] {
                count += 1;
                sum += x;
            }
        }
    }
    (30..=100)
        .contains(&count)
        .then(|| sum as f64 / count as f64)
}
fn rtype_menu_ready(state: &Snapshot) -> bool {
    let Some(video) = &state.video else {
        return false;
    };
    if (video.width, video.height) != (256, 192) {
        return false;
    }
    let red_option = (40..64)
        .flat_map(|y| (176..248).map(move |x| (y * 256 + x) * 3))
        .filter(|&offset| video.pixels[offset..offset + 3] == [255, 33, 33])
        .count();
    // The choice appears before the opening sentence finishes drawing. Include
    // its last word and copyright line, not just the logo/choice's first frame.
    rtype_white_pixels(state, 0..256, 70..128) > 2000
        && red_option > 40
        && rtype_white_pixels(state, 184..240, 24..32) > 40
        && rtype_white_pixels(state, 24..240, 160..176) > 200
}
fn rtype_manual_stage(worker: &Worker) -> Arc<Snapshot> {
    worker.wait(|state| {
        assert!(
            state.frames < 2000 && state.error.is_none(),
            "R-Type must reach its start menu within the boot budget"
        );
        rtype_menu_ready(state)
    });
    let menu = worker.command(Command::SetPaused(true));
    worker.command(Command::SetPaused(false));
    worker.wait(|state| state.frames >= menu.frames + 120);
    let settled = worker.command(Command::SetPaused(true));
    assert!(
        rtype_menu_ready(&settled),
        "title must remain at the start menu during its guest-frame input settle"
    );
    worker.command(Command::PulseKey {
        row: 8,
        column: 0,
        frames: 30,
    });
    worker.command(Command::SetPaused(false));
    let released = worker.wait(|state| !state.typing);
    worker.wait(|state| {
        assert!(
            state.frames < 2400 && state.error.is_none(),
            "R-Type must enter its manual first stage"
        );
        state.frames >= released.frames + 300 && rtype_ship_x(state).is_some()
    });
    let start = worker.command(Command::SetPaused(true));
    let initial_x = rtype_ship_x(&start).expect("visible player hull after title start");
    let direction = |column| {
        worker.command(Command::PulseKey {
            row: 8,
            column,
            frames: 15,
        });
        worker.command(Command::SetPaused(false));
        worker.wait(|state| !state.typing);
        worker.command(Command::SetPaused(true))
    };
    let right = direction(7);
    let right_x = rtype_ship_x(&right).expect("visible player after Right");
    assert!(
        right_x >= initial_x + 8.0,
        "Right must move the manual player: {initial_x} -> {right_x}"
    );
    let left = direction(4);
    let left_x = rtype_ship_x(&left).expect("visible player after Left");
    assert!(
        left_x <= right_x - 8.0,
        "Left must reverse the manual player: {right_x} -> {left_x}"
    );
    left
}

fn downloaded_rom_boot(
    variable: &str,
    hash: &str,
    mapper: MapperKind,
    length: u64,
    height: usize,
    checkpoint: u64,
) {
    use sony_msx::devices::cartridge::detection::{DetectionDecision, detect_rom};
    use sony_msx::diagnostics::digest::sha256_hex;
    let path = supplied_rom(variable, hash, length);
    assert_eq!(fs::metadata(&path).unwrap().len(), length);
    let original = fs::read(&path).unwrap();
    assert_eq!(sha256_hex(&original), hash);
    assert_eq!(
        detect_rom(&original).decision,
        DetectionDecision::Automatic(mapper)
    );
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let root = TempWorkspace::new("library-rom-boot");
    let mut config = SessionConfig::for_workspace(root.path().to_owned());
    config.bios_directory = repository.join("local/bios");
    config.startup_fmpac_rom = Some(repository.join("roms/fmpac/fmpac.rom"));
    config.start_paused = true;
    config.speed_percent = 1600;
    let worker = Worker(SessionHandle::spawn(config).unwrap());
    worker.wait(|s| s.running || s.error.is_some());
    let loaded = worker.command(Command::PlayCartridgeAuto { path: path.clone() });
    assert!(loaded.error.is_none() && loaded.pending_cartridge_choice.is_none());
    assert!(!loaded.paused && loaded.powered);
    assert_eq!(loaded.cartridges[0].as_ref().unwrap().kind, mapper);
    assert_eq!(
        loaded.cartridges[1].as_ref().unwrap().kind,
        MapperKind::FmPac
    );
    let frame = |target| {
        worker.wait(|s| {
            assert!(
                s.frames < 6000 && s.error.is_none(),
                "bounded game boot failed: {} {:?}",
                s.status,
                s.error
            );
            s.frames >= target
        })
    };
    let stage = if hash == RTYPE_SHA256 {
        rtype_manual_stage(&worker)
    } else {
        for target in [600, 1200, 3600]
            .into_iter()
            .filter(|target| *target < checkpoint)
        {
            frame(target);
            worker.command(Command::PulseKey {
                row: 8,
                column: 0,
                frames: 3,
            });
            worker.wait(|s| !s.typing);
            if target == 1200 {
                worker.command(Command::PulseKey {
                    row: 7,
                    column: 7,
                    frames: 3,
                });
                worker.wait(|s| !s.typing);
            }
            if target == 3600 {
                worker.command(Command::Joystick {
                    port: 1,
                    state: sony_msx::peripherals::JoystickState {
                        trigger_a: true,
                        ..Default::default()
                    },
                });
                let pressed = worker.0.snapshot().frames;
                frame(pressed + 6);
                worker.command(Command::Joystick {
                    port: 1,
                    state: Default::default(),
                });
            }
        }
        frame(checkpoint)
    };
    let video = stage.video.as_ref().unwrap();
    assert_eq!(video.width, 256);
    if mapper == MapperKind::Ascii8 && height == 212 {
        assert_eq!(
            &video.pixels[..3],
            &[0, 0, 0],
            "active stage, not Lode Runner's blue menu"
        );
    }
    assert_eq!(video.height, height);
    let pixels = video.pixels.as_chunks::<3>().0;
    let colors: std::collections::BTreeSet<_> = pixels.iter().copied().collect();
    let lit = pixels.iter().filter(|pixel| **pixel != [0, 0, 0]).count();
    if mapper == MapperKind::Normal {
        assert_eq!(stage.mode, "Graphic2");
        assert!(stage.screen_text.contains("AIM") && stage.screen_text.contains("FIRE"));
        assert!(
            !stage.screen_text.contains("PUSH SPACE KEY")
                && !stage.screen_text.contains("GAME  OVER")
        );
        assert!(
            colors.len() >= 3 && lit > 300,
            "active calculator digits and beam must be visible"
        );
    } else {
        assert!(
            colors.len() >= 6 && lit > 3500,
            "active terrain/sprites/HUD must replace the title, blank picture or stage announcement"
        );
    }
    worker.command(Command::SetPaused(true));
    // Explicit override stays available and retains ordinary pause semantics.
    let manual = worker.command(Command::MountCartridge {
        slot: 1,
        path: path.clone(),
        kind: mapper,
    });
    assert!(manual.error.is_none() && manual.paused);
    assert_eq!((manual.cycles, manual.frames, manual.pc), (0, 0, 0));
    assert_eq!(manual.cartridges[0].as_ref().unwrap().kind, mapper);
    assert_eq!(
        fs::read(path).unwrap(),
        original,
        "downloaded ROM stays read-only"
    );
}

#[test]
#[ignore = "requires the supplied read-only Lode Runner+ ROM, Sony BIOS and FM-PAC"]
fn downloaded_rom_lode_runner_ascii8_auto_reaches_active_stage() {
    downloaded_rom_boot(
        "MSX_LIBRARY_LODE_ROM",
        "02cb912e63dec81cccc4e416211077a5189da66fd4c73d94247735aee9a44aa0",
        MapperKind::Ascii8,
        131072,
        212,
        4200,
    );
}
#[test]
#[ignore = "requires the supplied read-only patched R-Type ROM, Sony BIOS and FM-PAC"]
fn downloaded_rom_patched_r_type_ascii16_auto_reaches_active_stage() {
    downloaded_rom_boot(
        "MSX_LIBRARY_RTYPE_ROM",
        RTYPE_SHA256,
        MapperKind::Ascii16,
        524288,
        192,
        4200,
    );
}

#[test]
#[ignore = "requires the supplied read-only Aleste English [3427] ROM, Sony BIOS and FM-PAC"]
fn downloaded_rom_aleste_english_konami_auto_reaches_active_stage() {
    downloaded_rom_boot(
        "MSX_LIBRARY_ALESTE_ROM",
        "f37f768926dd6800d6112505c16ba1244b8a0979d90b325860c1043fc2da476f",
        MapperKind::Konami,
        262144,
        212,
        4200,
    );
}

#[test]
#[ignore = "requires the supplied read-only Ghostly Manor2022 ROM, Sony BIOS and FM-PAC"]
fn downloaded_rom_ghostly_manor_ascii8_auto_reaches_active_room() {
    downloaded_rom_boot(
        "MSX_LIBRARY_GHOSTLY_ROM",
        "6f27eabc1cd7470ba84be93a27461c1d8b26113f6b317a425e2ce6d0cb8d6d7a",
        MapperKind::Ascii8,
        262144,
        192,
        5400,
    );
}

#[test]
#[ignore = "requires the supplied read-only Digital Invader ROM, Sony BIOS and FM-PAC"]
fn downloaded_rom_digital_invader_normal_auto_reaches_active_game() {
    downloaded_rom_boot(
        "MSX_LIBRARY_DIGITAL_ROM",
        "eff7c341f1181892fcda40c2d08838a7e4bdcdac838acf16de89825b736e39e0",
        MapperKind::Normal,
        16384,
        192,
        1800,
    );
}
#[test]
#[ignore = "requires the supplied read-only 1942 GoodMSX9 ROM, Sony BIOS and FM-PAC"]
fn downloaded_rom_1942_ascii8_auto_reaches_active_game() {
    downloaded_rom_boot(
        "MSX_LIBRARY_1942_ROM",
        "d8442d2c08958f0bc9be7d2078e3cf07224e1ec3493ddce3215ed8df2bd37b1f",
        MapperKind::Ascii8,
        131072,
        192,
        1800,
    );
}
