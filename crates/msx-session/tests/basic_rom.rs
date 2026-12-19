//! Opt-in real BASIC-cartridge acceptance. No native window or OS input.
//! Sony BIOS, FM-PAC and the supplied game stay read only; all battery state
//! belongs to a guarded OS-temp workspace. Screenshots are written only when
//! both MSX_GOLF_RETAIN=1 and an OS-temp MSX_GOLF_BASE are explicitly supplied.
use msx_session::{Command, SessionConfig, SessionHandle, Snapshot, VideoFrame};
use sony_msx::{
    devices::cartridge::{MapperKind, detect_rom, detection::DetectionDecision},
    diagnostics::{digest::sha256_hex, image::write_png},
    machine::BiosImages,
};
use std::{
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

const GOLF_SHA256: &str = "95d4e9dd82e60c614a471520d4e22ede94a5440a48f62376df62a74f093a8514";

struct Fixture {
    guard: Option<scratch::TempWorkspace>,
    retain: bool,
}
impl Fixture {
    fn new() -> Self {
        let base = std::env::var_os("MSX_GOLF_BASE").map(PathBuf::from);
        let retain = base.is_some()
            && std::env::var_os("MSX_GOLF_RETAIN").as_deref() == Some(std::ffi::OsStr::new("1"));
        let guard = if let Some(base) = base {
            let base = base.canonicalize().expect("existing owned diagnostic base");
            assert!(base.starts_with(std::env::temp_dir().canonicalize().unwrap()));
            scratch::TempWorkspace::in_artifacts(&base, "golf-basic-rom")
        } else {
            scratch::TempWorkspace::new("golf-basic-rom")
        };
        Self {
            guard: Some(guard),
            retain,
        }
    }
    fn path(&self) -> &Path {
        self.guard.as_ref().unwrap().path()
    }
    fn capture(&self, name: &str, state: &Snapshot) {
        if !self.retain {
            return;
        }
        let frame = state.video.as_ref().unwrap();
        write_png(
            &mut fs::File::create(self.path().join(format!("{name}.png"))).unwrap(),
            frame.width,
            frame.height,
            &frame.pixels,
        )
        .unwrap();
        fs::write(
            self.path().join(format!("{name}.txt")),
            format!(
                "frames={} cycles={} pc={:04x} mode={}\ncartridges={:?}\ntext:\n{}",
                state.frames,
                state.cycles,
                state.pc,
                state.mode,
                state.cartridges,
                state.screen_text
            ),
        )
        .unwrap();
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if self.retain
            && let Some(guard) = self.guard.take()
        {
            eprintln!("RETAINED_GOLF_FIXTURE={}", guard.path().display());
            std::mem::forget(guard);
        }
    }
}

struct Worker(SessionHandle);
impl Worker {
    fn wait(&self, condition: impl Fn(&Snapshot) -> bool) -> Arc<Snapshot> {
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
            assert!(
                state.pending_cartridge_choice.is_none(),
                "automatic BASIC cartridge must not ask for a mapper"
            );
            if condition(&state) {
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
        assert!(result.is_ok(), "command failed: {result:?}");
        state
    }
    fn run(&self, frames: u64) -> Arc<Snapshot> {
        let start = self.0.snapshot().frames;
        self.command(Command::SetPaused(false));
        self.wait(|s| s.frames >= start + frames);
        self.command(Command::SetPaused(true))
    }
    fn space(&self) {
        self.command(Command::SetPaused(false));
        self.command(Command::PulseKey {
            row: 8,
            column: 0,
            frames: 30,
        });
        self.run(38);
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

fn golf_rom(repository: &Path) -> PathBuf {
    if let Some(path) = std::env::var_os("MSX_GOLF_ROM") {
        return path.into();
    }
    let mut pending = vec![repository.join("roms")];
    let mut inspected = 0;
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(directory).unwrap() {
            let entry = entry.unwrap();
            inspected += 1;
            assert!(inspected <= 512, "set MSX_GOLF_ROM for a larger collection");
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                pending.push(entry.path());
            } else if kind.is_file()
                && entry.metadata().unwrap().len() == 16384
                && entry
                    .path()
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("rom"))
                && sha256_hex(&fs::read(entry.path()).unwrap()) == GOLF_SHA256
            {
                return entry.path();
            }
        }
    }
    panic!("supplied read-only Golf ROM is required; set MSX_GOLF_ROM");
}

fn check_fmpac(state: &Snapshot, path: &Path) {
    let cartridge = state.cartridges[1].as_ref().unwrap();
    assert_eq!(cartridge.kind, MapperKind::FmPac);
    assert_eq!(
        cartridge.path.canonicalize().unwrap(),
        path.canonicalize().unwrap()
    );
}
fn pixel(frame: &VideoFrame, x: usize, y: usize) -> [u8; 3] {
    frame.pixels[(y * frame.width + x) * 3..(y * frame.width + x) * 3 + 3]
        .try_into()
        .unwrap()
}
fn course(state: &Snapshot) -> &VideoFrame {
    assert_eq!(state.mode, "Graphic2");
    let frame = state.video.as_deref().unwrap();
    assert_eq!((frame.width, frame.height), (256, 192));
    let sky = pixel(frame, 32, 24);
    let fairway = pixel(frame, 32, 100);
    assert!(sky[2] > sky[0] && sky[2] > sky[1]);
    assert!(fairway[1] > fairway[0] && fairway[1] > fairway[2]);
    assert!(
        frame
            .pixels
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|p| **p == [255; 3])
            .count()
            > 200
    );
    frame
}
fn shot_counter(frame: &VideoFrame) -> [u8; 8] {
    std::array::from_fn(|row| {
        (0..8).fold(0, |bits, column| {
            let white = pixel(frame, 56 + column, 152 + row)
                .iter()
                .all(|&c| c > 200);
            (bits << 1) | u8::from(white)
        })
    })
}

#[test]
#[ignore = "requires supplied read-only 3D Golf ROM, genuine Sony BIOS and FM-PAC"]
fn basic_cartridge_auto_page2_reaches_title_course_and_accepts_a_shot() {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let rom = golf_rom(&repository);
    let original = fs::read(&rom).unwrap();
    assert_eq!(sha256_hex(&original), GOLF_SHA256);
    assert_eq!(
        detect_rom(&original).decision,
        DetectionDecision::Automatic(MapperKind::Page2)
    );
    let fmpac = repository.join("roms/fmpac/fmpac.rom");
    let mut protected = vec![fmpac.clone()];
    protected.extend(BiosImages::FILES.map(|(name, _)| repository.join("local/bios").join(name)));
    let before: Vec<_> = protected
        .iter()
        .map(|path| sha256_hex(&fs::read(path).unwrap()))
        .collect();
    let fixture = Fixture::new();
    let mut config = SessionConfig::for_workspace(fixture.path().to_owned());
    config.bios_directory = repository.join("local/bios");
    config.startup_fmpac_rom = Some(fmpac.clone());
    config.start_paused = true;
    config.speed_percent = 1600;
    let worker = Worker(SessionHandle::spawn(config).unwrap());
    worker.wait(|s| s.running);
    let installed = worker.command(Command::PlayCartridgeAuto { path: rom.clone() });
    assert_eq!(
        installed.cartridges[0].as_ref().unwrap().kind,
        MapperKind::Page2
    );
    assert!(!installed.paused);
    check_fmpac(&installed, &fmpac);
    let title = worker.run(1800);
    assert!(title.screen_text.contains("3-D GOLF SIMULATION"));
    assert!(title.screen_text.contains("Copyright 1983 By T&E SOFT"));
    fixture.capture("01-title", &title);
    worker.space();
    let ready = worker.run(6000);
    check_fmpac(&ready, &fmpac);
    let first = course(&ready);
    let first_counter = shot_counter(first);
    // Independently observed rendered digit1 in this game's HUD, not BASIC RAM.
    assert_eq!(first_counter, [0x20, 0x60, 0xa0, 0x20, 0x20, 0x20, 0xf8, 0]);
    fixture.capture("02-course", &ready);
    for _ in 0..3 {
        worker.space();
        worker.run(120);
    }
    let played = worker.run(6000);
    check_fmpac(&played, &fmpac);
    let after = course(&played);
    let after_counter = shot_counter(after);
    assert!(after_counter.iter().filter(|&&row| row != 0).count() >= 5);
    assert_ne!(
        after_counter, first_counter,
        "guest Space must advance the shot counter"
    );
    let changed = (8..128)
        .flat_map(|y| (8..152).map(move |x| (x, y)))
        .filter(|&(x, y)| pixel(first, x, y) != pixel(after, x, y))
        .count();
    assert!(
        changed > 100,
        "the actual projected course must change after the shot"
    );
    fixture.capture("03-after-shot", &played);
    drop(worker);
    assert_eq!(fs::read(rom).unwrap(), original);
    for (path, hash) in protected.iter().zip(before) {
        assert_eq!(
            sha256_hex(&fs::read(path).unwrap()),
            hash,
            "source changed: {}",
            path.display()
        );
    }
}
