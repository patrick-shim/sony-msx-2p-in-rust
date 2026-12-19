//! Opt-in operator ROM conversions and a genuine external-database route.
//! Exact source identities were
//! independently booted with Sony BIOS and FM-PAC before fixing detection.
//! MSX_OPERATOR_ROM_DIR selects a read-only installed collection. Saves use
//! guarded OS temp; no downloads, native UI, screenshots or original saves.
use msx_session::{Command, SessionConfig, SessionHandle, Snapshot, VideoFrame};
use sony_msx::{
    devices::cartridge::{
        MapperKind,
        detection::{DetectionDecision, detect_rom},
    },
    diagnostics::{digest::sha256_hex, image::write_png},
    machine::BiosImages,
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

// The worker owns its save guard so unwinding cannot delete files underneath
// an unjoined worker. A pathological shutdown retains only its marked scratch.
struct Worker(SessionHandle, Option<scratch::TempWorkspace>);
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
            assert!(state.frames < 10_000);
            if test(&state) {
                return state;
            }
            assert!(
                !self.0.is_finished() && Instant::now() < deadline,
                "worker timeout at frame{} pc{:04x}",
                state.frames,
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
    fn key(&self, row: u8, column: u8) -> Arc<Snapshot> {
        self.command(Command::SetPaused(false));
        self.command(Command::PulseKey {
            row,
            column,
            frames: 30,
        });
        self.run(38)
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(8);
        while !self.0.is_finished() && Instant::now() < deadline {
            let _ = self.0.send(Command::Shutdown { discard: true });
            thread::sleep(Duration::from_millis(2));
        }
        let joined = self.0.join_finished();
        if matches!(joined, Ok(false))
            && let Some(fixture) = self.1.take()
        {
            eprintln!(
                "retained scratch for unjoined worker: {}",
                fixture.path().display()
            );
            std::mem::forget(fixture);
        }
        if thread::panicking() {
            if !matches!(joined, Ok(true)) {
                eprintln!("worker shutdown during test unwind: {joined:?}");
            }
        } else {
            assert!(
                matches!(joined, Ok(true)),
                "worker did not join: {joined:?}"
            );
        }
    }
}

fn supplied_rom(repository: &Path, hash: &str, length: u64) -> PathBuf {
    let directory = std::env::var_os("MSX_OPERATOR_ROM_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| repository.join("roms"));
    let mut pending = vec![directory];
    let mut inspected = 0;
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(directory).unwrap() {
            let entry = entry.unwrap();
            inspected += 1;
            assert!(
                inspected <= 2048,
                "set MSX_OPERATOR_ROM_DIR to a bounded fixture collection"
            );
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                pending.push(entry.path());
            } else if kind.is_file()
                && entry.metadata().unwrap().len() == length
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
    panic!("operator ROM hash {hash} is required");
}

fn valid_frame<'a>(state: &'a Snapshot, fmpac: &Path) -> &'a VideoFrame {
    assert_eq!(state.mode, "Graphic4");
    assert!(!state.screen_text.contains("MSX BASIC"));
    let cartridge = state.cartridges[1].as_ref().unwrap();
    assert_eq!(cartridge.kind, MapperKind::FmPac);
    assert_eq!(
        cartridge.path.canonicalize().unwrap(),
        fmpac.canonicalize().unwrap()
    );
    let frame = state.video.as_deref().unwrap();
    assert_eq!(frame.width, 256);
    assert!((192..=212).contains(&frame.height));
    assert!(
        frame
            .pixels
            .as_chunks::<3>()
            .0
            .iter()
            .copied()
            .collect::<BTreeSet<_>>()
            .len()
            >= 5
    );
    frame
}
fn changed_region(before: &VideoFrame, after: &VideoFrame, rect: [usize; 4]) -> usize {
    assert_eq!((before.width, before.height), (after.width, after.height));
    let [left, top, right, bottom] = rect;
    (top..bottom)
        .flat_map(|y| (left..right).map(move |x| (y * before.width + x) * 3))
        .filter(|&at| before.pixels[at..at + 3] != after.pixels[at..at + 3])
        .count()
}

fn operator_game(hash: &str, length: u64, profile: MapperKind) {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let rom = supplied_rom(&repository, hash, length);
    let original = fs::read(&rom).unwrap();
    assert_eq!(
        detect_rom(&original).decision,
        DetectionDecision::Automatic(profile)
    );
    let fmpac = repository.join("roms/fmpac/fmpac.rom");
    let mut protected = vec![rom.clone(), fmpac.clone()];
    protected.extend(BiosImages::FILES.map(|(name, _)| repository.join("local/bios").join(name)));
    let hashes: Vec<_> = protected
        .iter()
        .map(|p| sha256_hex(&fs::read(p).unwrap()))
        .collect();
    let fixture = scratch::TempWorkspace::new("operator-real-rom");
    let mut config = SessionConfig::for_workspace(fixture.path().to_owned());
    config.bios_directory = repository.join("local/bios");
    config.startup_fmpac_rom = Some(fmpac.clone());
    // This verifies the independently proven offline fallback. Optional
    // external catalogs and their provenance have separate integration tests.
    config.software_database = None;
    config.start_paused = true;
    config.speed_percent = 1600;
    let worker = Worker(SessionHandle::spawn(config).unwrap(), Some(fixture));
    worker.wait(|s| s.running);
    let loaded = worker.command(Command::PlayCartridgeAuto { path: rom });
    assert!(!loaded.paused && loaded.powered);
    assert_eq!(loaded.cartridges[0].as_ref().unwrap().kind, profile);
    assert_eq!(
        loaded.cartridges[0]
            .as_ref()
            .unwrap()
            .detection
            .as_ref()
            .unwrap()
            .decision,
        DetectionDecision::Automatic(profile)
    );
    // Both games initially run an attract scene; interrupt it with a real
    // cursor key, then start from the actual title rather than testing a demo.
    worker.run(1800);
    worker.key(8, 7);
    let title = worker.run(180);
    let title_frame = valid_frame(&title, &fmpac);
    assert!(
        title_frame
            .pixels
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|p| **p == [255; 3])
            .count()
            > 80
    );
    worker.key(8, 0);
    if profile == MapperKind::Konami {
        worker.run(1200);
        // Read the required English opening call with ordinary Space presses.
        for _ in 0..8 {
            worker.key(8, 0);
            worker.run(180);
        }
    } else {
        worker.run(600);
    }
    let ready = worker.0.snapshot();
    let stage = valid_frame(&ready, &fmpac);
    assert!(
        stage
            .pixels
            .as_chunks::<3>()
            .0
            .iter()
            .copied()
            .collect::<BTreeSet<_>>()
            .len()
            >= 6
    );
    assert!(
        stage
            .pixels
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|p| **p != [0, 0, 0])
            .count()
            > 20_000
    );
    let rect = if profile == MapperKind::Konami {
        [112, 56, 176, 104]
    } else {
        [8, 120, 88, 176]
    };
    let moved_right = worker.key(8, 7);
    let right = valid_frame(&moved_right, &fmpac);
    assert!(
        changed_region(stage, right, rect) > 30,
        "right input must change the observed player region"
    );
    let moved_left = worker.key(8, 4);
    let left = valid_frame(&moved_left, &fmpac);
    assert!(
        changed_region(right, left, rect) > 30,
        "left input must change the observed player region"
    );
    drop(worker);
    for (path, hash) in protected.iter().zip(hashes) {
        assert_eq!(
            sha256_hex(&fs::read(path).unwrap()),
            hash,
            "source changed: {}",
            path.display()
        );
    }
}

#[test]
#[ignore = "requires operator's Metal Gear English v1.995c ROM, Sony BIOS and FM-PAC"]
fn translated_metal_gear_expanded_rom_auto_reaches_mission_and_moves() {
    operator_game(
        "89cfeee7d990a6bed050dcffa12ddff179e1632f13450247ee8860587adec6f4",
        163840,
        MapperKind::Konami,
    );
}
#[test]
#[ignore = "requires operator's Vampire Killer smooth-scroll hotfix2 ROM, Sony BIOS and FM-PAC"]
fn patched_vampire_killer_rom_auto_reaches_new_stage_and_moves() {
    operator_game(
        "84426787217ea263bb1908744ed96d9293e22ec6470eaa9d2f159595a1192979",
        524288,
        MapperKind::KonamiScc,
    );
}

fn knightmare_avatar_x(frame: &VideoFrame) -> usize {
    let mut sum = 0;
    let mut count = 0;
    // The observed player uses blue/cyan pixels on the green scrolling field.
    // Restrict to the player area; the score HUD and title are outside it.
    for y in 100..168 {
        for x in 40..216 {
            let at = (y * frame.width + x) * 3;
            let [red, green, blue]: [u8; 3] = frame.pixels[at..at + 3].try_into().unwrap();
            if u16::from(blue) > u16::from(red) + 30 && blue >= green {
                sum += x;
                count += 1;
            }
        }
    }
    assert!(count >= 5, "the player's blue/cyan body must be visible");
    sum / count
}

#[test]
#[ignore = "requires local external softwaredb.xml, Knightmare1405 ROM, Sony BIOS and FM-PAC"]
fn external_database_knightmare_mirrored4000_auto_reaches_stage_and_moves() {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let rom = supplied_rom(
        &repository,
        "6e7a8a2d2fadc078ec9043deee804cfa5efcf2eb64f2fb6291a5161776220cf6",
        32768,
    );
    let database = std::env::var_os("MSX_OPERATOR_SOFTWARE_DB")
        .map(PathBuf::from)
        .unwrap_or_else(|| repository.join("local/catalogs/softwaredb.xml"));
    let original = fs::read(&rom).unwrap();
    // This difference makes the host-data route observable without matching
    // a diagnostic sentence: an embedded-only fallback would choose Normal.
    assert_eq!(
        detect_rom(&original).decision,
        DetectionDecision::Automatic(MapperKind::Normal)
    );
    let fmpac = repository.join("roms/fmpac/fmpac.rom");
    let mut protected = vec![rom.clone(), database.clone(), fmpac.clone()];
    protected.extend(BiosImages::FILES.map(|(name, _)| repository.join("local/bios").join(name)));
    let hashes: Vec<_> = protected
        .iter()
        .map(|p| sha256_hex(&fs::read(p).unwrap()))
        .collect();
    let fixture = scratch::TempWorkspace::new("external-database-real-rom");
    let mut config = SessionConfig::for_workspace(fixture.path().to_owned());
    config.bios_directory = repository.join("local/bios");
    config.startup_fmpac_rom = Some(fmpac.clone());
    config.software_database = Some(database);
    config.start_paused = true;
    config.speed_percent = 1600;
    let worker = Worker(SessionHandle::spawn(config).unwrap(), Some(fixture));
    let initial = worker.wait(|s| s.running);
    assert!(initial.software_database_entries > 1000);
    assert!(
        initial.software_database_warning.is_none(),
        "{:?}",
        initial.software_database_warning
    );
    let loaded = worker.command(Command::PlayCartridgeAuto { path: rom });
    let cart = loaded.cartridges[0].as_ref().unwrap();
    assert_eq!(cart.kind, MapperKind::Mirrored4000);
    assert_eq!(
        cart.detection.as_ref().unwrap().decision,
        DetectionDecision::Automatic(MapperKind::Mirrored4000)
    );
    println!("Actual external database report: {:?}", cart.detection);
    worker.run(1800);
    worker.key(8, 7); // Interrupt the attract scene before starting a new game.
    let title = worker.run(180);
    assert_eq!(title.mode, "Graphic2");
    assert!(
        title
            .video
            .as_ref()
            .unwrap()
            .pixels
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|p| **p == [255; 3])
            .count()
            > 80
    );
    worker.key(8, 0);
    // The real game displays STAGE01 before drawing the scrolling field.
    let ready = worker.run(900);
    let stage = ready.video.as_deref().unwrap();
    assert_eq!((stage.width, stage.height), (256, 192));
    let green = stage
        .pixels
        .as_chunks::<3>()
        .0
        .iter()
        .filter(|p| p[1] > p[0] && p[1] > p[2])
        .count();
    if green <= 6000
        && let Some(output) = std::env::var_os("MSX_OPERATOR_FAILURE_DIR")
    {
        let output = PathBuf::from(output).canonicalize().unwrap();
        assert!(output.starts_with(std::env::temp_dir().canonicalize().unwrap()));
        let path = output.join(format!(
            "knightmare-failure-{}-{}.png",
            std::process::id(),
            ready.frames
        ));
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        write_png(&mut file, stage.width, stage.height, &stage.pixels).unwrap();
        eprintln!(
            "Failed checkpoint: frame{} green{green} {}",
            ready.frames,
            path.display()
        );
    }
    assert!(
        green > 6000,
        "the green scrolling stage must replace the title"
    );
    let before_x = knightmare_avatar_x(stage);
    let right = worker.key(8, 7);
    let right_x = knightmare_avatar_x(right.video.as_deref().unwrap());
    assert!(
        right_x >= before_x + 8,
        "right input must move the actual avatar: {before_x}->{right_x}"
    );
    let left = worker.key(8, 4);
    let left_x = knightmare_avatar_x(left.video.as_deref().unwrap());
    assert!(
        left_x + 8 <= right_x,
        "left input must move the actual avatar: {right_x}->{left_x}"
    );
    assert_eq!(left.cartridges[1].as_ref().unwrap().kind, MapperKind::FmPac);
    assert_eq!(
        left.cartridges[1]
            .as_ref()
            .unwrap()
            .path
            .canonicalize()
            .unwrap(),
        fmpac.canonicalize().unwrap()
    );
    drop(worker);
    for (path, hash) in protected.iter().zip(hashes) {
        assert_eq!(
            sha256_hex(&fs::read(path).unwrap()),
            hash,
            "source changed: {}",
            path.display()
        );
    }
}
