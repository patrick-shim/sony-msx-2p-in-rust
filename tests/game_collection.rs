//! Opt-in, genuine-BIOS collection review. Files are opened read-only; guest
//! writes stay in owned memory. Captures are actual completed VDP frames.
//! Default output uses a cleanup guard; MSX_COLLECTION_RETAIN=1 explicitly
//! retains only that guard's OS-temp directory for human scene review.
use msx_disk_image::DiskImage;
use sony_msx::{
    devices::{
        cartridge::{DetectionDecision, MapperKind, detect_rom},
        vdp::mode,
    },
    diagnostics::{digest::sha256_hex, image::write_png},
    machine::{BiosImages, Machine},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};
#[path = "support/game_driver.rs"]
mod game_driver;
#[path = "support/temp_workspace.rs"]
mod scratch;

#[derive(Clone)]
struct Media {
    path: PathBuf,
    hash: String,
    bytes: usize,
}
fn repository() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}
fn source_root() -> PathBuf {
    std::env::var_os("MSX_ORIGINAL_GAMES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("D:/Projects/sony-msx-hbf1xv/games"))
}
fn inventory() -> Vec<Media> {
    let mut result = Vec::new();
    let mut pending = vec![
        repository().join("roms"),
        repository().join("disks"),
        repository().join("local/disks"),
        source_root().join("roms"),
        source_root().join("disks"),
    ];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory)
            .unwrap_or_else(|error| panic!("{}: {error}", directory.display()))
        {
            let entry = entry.unwrap();
            let ty = entry.file_type().unwrap();
            assert!(
                !ty.is_symlink(),
                "collection review does not follow directory links"
            );
            if ty.is_dir() {
                pending.push(entry.path());
            } else if ty.is_file()
                && entry.path().extension().is_some_and(|ext| {
                    ["rom", "dsk", "dmk"]
                        .iter()
                        .any(|allowed| ext.eq_ignore_ascii_case(allowed))
                })
            {
                let bytes = fs::read(entry.path()).unwrap();
                result.push(Media {
                    path: entry.path(),
                    hash: sha256_hex(&bytes),
                    bytes: bytes.len(),
                });
            }
        }
    }
    result.sort_by(|left, right| left.path.cmp(&right.path));
    result
}
struct Report {
    guard: Option<scratch::TempWorkspace>,
    lines: Vec<String>,
}
impl Report {
    fn new(media: &[Media]) -> Self {
        let guard = scratch::TempWorkspace::new("game-collection");
        eprintln!("Collection evidence: {}", guard.path().display());
        let mut manifest = String::from("sha256\tbytes\tread-only-source-path\n");
        for item in media {
            manifest.push_str(&format!("{}\t{}\t{:?}\n", item.hash, item.bytes, item.path));
        }
        fs::write(guard.join("sources-before.tsv"), manifest).unwrap();
        Self {
            guard: Some(guard),
            lines: vec![
                "case\tprofile\tframes\tPC\tVDP\tdisk-read-bytes\tdisk-write-bytes\tclassification"
                    .into(),
            ],
        }
    }
    fn capture(&mut self, vm: &Machine, name: &str, classification: &str) {
        let frame = vm.bus.vdp.completed_frame().expect("completed guest frame");
        let mut output = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(self.guard.as_ref().unwrap().join(format!("{name}.png")))
            .unwrap();
        write_png(&mut output, frame.width, frame.height, &frame.pixels).unwrap();
        let fdc = vm.bus.fdc.snapshot();
        let line = format!(
            "{name}\t{:?}\t{}\t{:04x}\t{:?}\t{}\t{}\t{classification}",
            vm.bus.cartridge(1).map(|cart| cart.kind()),
            vm.frames(),
            vm.cpu.regs.pc,
            mode::DisplayMode::decode(vm.bus.vdp.registers()),
            fdc.bytes_read,
            fdc.bytes_written
        );
        eprintln!("{line}");
        self.lines.push(line);
        let pc_bytes: Vec<_> = (0..32_u16)
            .map(|offset| {
                let address = vm.cpu.regs.pc.wrapping_add(offset);
                match vm.bus.slots.selected(address) {
                    (slot @ 1..=2, 0) => {
                        vm.bus.cartridge(slot as u8).map(|cart| cart.peek(address))
                    }
                    (3, 0) => Some(vm.bus.ram.read(address)),
                    _ => None,
                }
            })
            .collect();
        fs::write(
            self.guard.as_ref().unwrap().join(format!("{name}.txt")),
            format!(
                "{}\nVDP={:02x?}\nStatus0/1/2={:02x}/{:02x}/{:02x} IRQ={} Cycles={}\nFDC={fdc:?}\nCPU={:?} IFF1={} IFF2={} IM={}\nPrimary={:02x} Secondary={:02x?} PC-bytes={:02x?}\nCommand={:?}\n",
                vm.bus.vdp.text_screen(),
                vm.bus.vdp.registers(),vm.bus.vdp.status(0),vm.bus.vdp.status(1),vm.bus.vdp.status(2),vm.bus.vdp.irq(),vm.cycles(), vm.cpu.regs, vm.cpu.iff1,vm.cpu.iff2,vm.cpu.im, vm.bus.slots.primary,vm.bus.slots.secondary,pc_bytes,vm.bus.vdp.command_snapshot()
            ),
        )
        .unwrap();
    }
    fn finish(&self, media: &[Media]) {
        let mut after = String::from("sha256\tunchanged\tread-only-source-path\n");
        for item in media {
            let actual = sha256_hex(&fs::read(&item.path).unwrap());
            assert_eq!(actual, item.hash, "source changed: {}", item.path.display());
            after.push_str(&format!("{}\ttrue\t{:?}\n", actual, item.path));
        }
        fs::write(
            self.guard.as_ref().unwrap().join("sources-after.tsv"),
            after,
        )
        .unwrap();
        fs::write(
            self.guard.as_ref().unwrap().join("results.tsv"),
            self.lines.join("\n"),
        )
        .unwrap();
    }
}
impl Drop for Report {
    fn drop(&mut self) {
        if std::env::var_os("MSX_COLLECTION_RETAIN").as_deref() == Some(std::ffi::OsStr::new("1"))
            && let Some(guard) = self.guard.take()
        {
            // Explicit diagnostic ownership transfer; no app/worker survives.
            let _ = fs::write(guard.join("results.tsv"), self.lines.join("\n"));
            eprintln!("Retained collection evidence: {}", guard.path().display());
            std::mem::forget(guard);
        }
    }
}
fn frames(vm: &mut Machine, count: u64) {
    let target = vm.frames() + count;
    let deadline = Instant::now() + Duration::from_secs(120);
    while vm.frames() < target {
        vm.step();
        if vm.cycles() & 0xffff < 16 {
            assert!(Instant::now() < deadline, "bounded guest run timed out");
        }
    }
}
fn key(vm: &mut Machine, row: u8, col: u8, count: u64) {
    vm.bus.keyboard.set_key(row, col, true);
    frames(vm, count);
    vm.bus.keyboard.set_key(row, col, false);
    frames(vm, 8);
}
fn machine(ram: usize, fm: bool) -> Machine {
    let bios =
        BiosImages::load(&repository().join("local/bios")).expect("import the genuine Sony BIOS");
    let mut vm = Machine::with_ram(bios, ram).unwrap();
    if fm {
        vm.bus
            .load_cartridge(
                2,
                MapperKind::FmPac,
                fs::read(repository().join("roms/fmpac/fmpac.rom")).unwrap(),
            )
            .unwrap();
    }
    vm
}
fn graphic_scene(vm: &Machine) {
    assert!(
        !vm.bus.vdp.text_screen().contains("MSX BASIC"),
        "game returned to BASIC"
    );
    let frame = vm.bus.vdp.completed_frame().unwrap();
    assert!([256, 512].contains(&frame.width) && [192, 212, 384, 424].contains(&frame.height));
    let colors: BTreeSet<_> = frame.pixels.as_chunks::<3>().0.iter().copied().collect();
    assert!(
        colors.len() >= 3,
        "uniform/blank scene is not a game result"
    );
    let unique_rows: BTreeSet<_> = frame
        .pixels
        .chunks(frame.width * 3)
        .map(sha256_hex)
        .collect();
    assert!(unique_rows.len() > 30, "scene lacks actual image structure");
}
fn selected(hash: &str) -> bool {
    std::env::var("MSX_COLLECTION_FILTER").map_or(true, |filter| {
        filter
            .split(',')
            .any(|prefix| hash.starts_with(prefix.trim()))
    })
}

#[test]
#[ignore = "requires the supplied read-only 4Gravity ROM and genuine Sony firmware"]
fn four_gravity_plain_board_reaches_a_puzzle_through_real_input() {
    let media = inventory();
    let mut report = Report::new(&media);
    let game = media
        .iter()
        .find(|item| {
            item.hash == "cfcab1d748935f87f0fb5c2a17f5bbc7977449a505bf344cddac87e159392e32"
        })
        .expect("the exact supplied 4Gravity dump is required");
    assert_eq!(game.bytes, 32768);
    let rom = fs::read(&game.path).unwrap();
    assert_eq!(
        detect_rom(&rom).decision,
        DetectionDecision::Automatic(MapperKind::Normal)
    );
    let mut vm = machine(65536, true);
    vm.bus.load_cartridge(1, MapperKind::Normal, rom).unwrap();
    frames(&mut vm, 1800);
    report.capture(&vm, "four-gravity-title", "Auto Normal board; title review");
    key(&mut vm, 8, 0, 30);
    frames(&mut vm, 180);
    report.capture(
        &vm,
        "four-gravity-puzzle",
        "Space enters a puzzle; scene review",
    );
    graphic_scene(&vm);
    let token_pixels = |vm: &Machine, yellow: bool| {
        let frame = vm.bus.vdp.completed_frame().unwrap();
        (40..180)
            .flat_map(|y| (24..232).map(move |x| (y * frame.width + x) * 3))
            .filter(|&offset| {
                let pixel = &frame.pixels[offset..offset + 3];
                if yellow {
                    pixel[0] > 150
                        && pixel[1] > 150
                        && pixel[0].saturating_sub(pixel[2]) > 40
                        && pixel[1].saturating_sub(pixel[2]) > 40
                } else {
                    pixel[0] > 120 && pixel[1] < 100 && pixel[2] < 100
                }
            })
            .count()
    };
    let red_before = token_pixels(&vm, false);
    key(&mut vm, 0, 4, 20); // Author's controls: digits 1..7 drop a token.
    frames(&mut vm, 60);
    report.capture(
        &vm,
        "four-gravity-red",
        "Digit4 drops red in the center column",
    );
    assert!(
        token_pixels(&vm, false) > red_before + 15,
        "red must enter the board"
    );
    let yellow_before = token_pixels(&vm, true);
    key(&mut vm, 0, 4, 15);
    frames(&mut vm, 180);
    report.capture(
        &vm,
        "four-gravity-yellow",
        "Digit4 drops yellow above red; human turn changed",
    );
    assert!(
        token_pixels(&vm, true) > yellow_before + 15,
        "yellow must enter the board"
    );
    report.finish(&media);
}

#[test]
#[ignore = "boots every supplied ROM through the real Sony BIOS; needs the read-only local collection"]
fn all_supplied_roms_boot_with_automatic_boards_and_real_guest_input() {
    let media = inventory();
    let mut report = Report::new(&media);
    let mut unique = BTreeMap::new();
    for item in &media {
        if item.path.extension().unwrap().eq_ignore_ascii_case("rom") {
            unique.entry(item.hash.clone()).or_insert(item);
        }
    }
    assert!(
        unique.len() >= 21,
        "the complete supplied ROM collection is required"
    );
    let mut cases = 0;
    let mut failures = Vec::new();
    for (hash, item) in unique {
        if !selected(&hash) {
            continue;
        }
        cases += 1;
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let bytes = fs::read(&item.path).unwrap();
            let detected = detect_rom(&bytes);
            let DetectionDecision::Automatic(kind) = detected.decision else {
                panic!("{}: {detected:?}", item.path.display());
            };
            let mut vm = machine(65536, true);
            vm.bus.load_cartridge(1, kind, bytes).unwrap();
            let case = format!("rom-{}", &hash[..12]);
            frames(&mut vm, 1800);
            report.capture(
                &vm,
                &format!("{case}-title"),
                "genuine pre-input scene; human title/attract classification",
            );
            if kind == MapperKind::FmPac {
                frames(&mut vm, 1800);
                assert!(vm.bus.vdp.text_screen().contains("BASIC"));
                report.capture(
                    &vm,
                    &format!("{case}-basic"),
                    "FM-PAC is firmware, expected BASIC; not a game",
                );
                return;
            }
            start_rom_scene(&mut vm, &hash);
            report.capture(
                &vm,
                &format!("{case}-input"),
                "post game-specific physical switches; title/menu/gameplay requires visual review",
            );
            let mut waited = false;
            for _ in 0..3000 {
                if structured_graphics(&vm) {
                    break;
                }
                waited = true;
                frames(&mut vm, 1);
            }
            if waited {
                report.capture(
                    &vm,
                    &format!("{case}-input-settled"),
                    "bounded transition wait; final observed input scene",
                );
            }
            graphic_scene(&vm);
            let before = vm.bus.vdp.completed_frame().unwrap().pixels.to_vec();
            if hash.starts_with("cfcab1d74893") {
                key(&mut vm, 0, 4, 15); // The author's 1..7 token-drop controls.
            } else if hash.starts_with("02cb912e63de") {
                key(&mut vm, 8, 7, 15);
                let right = vm.bus.vdp.completed_frame().unwrap().pixels.to_vec();
                report.capture(
                    &vm,
                    &format!("{case}-right"),
                    "Right moves the player while the camera scrolls the map left",
                );
                assert!(
                    lode_background_shift(&before, &right) >= 8,
                    "Right must scroll the actual stage left"
                );
                key(&mut vm, 8, 4, 15);
                assert!(
                    lode_background_shift(&right, &vm.bus.vdp.completed_frame().unwrap().pixels)
                        <= -8,
                    "Left must reverse camera movement"
                );
            } else if hash.starts_with("399447d80120") {
                let initial_x = actor_center_x(&vm, [80, 55, 190, 110], [222, 148, 107]);
                key(&mut vm, 8, 7, 30);
                let right_x = actor_center_x(&vm, [80, 55, 190, 110], [222, 148, 107]);
                report.capture(
                    &vm,
                    &format!("{case}-right"),
                    "Right moves Snake after the mandatory radio and entrance walk",
                );
                assert!(right_x > initial_x + 12.0, "Right must move Snake");
                key(&mut vm, 8, 4, 30);
                assert!(
                    actor_center_x(&vm, [80, 55, 190, 110], [222, 148, 107]) < right_x - 12.0,
                    "Left must reverse Snake's movement"
                );
            } else if hash.starts_with("c7f138f16ddb") {
                let initial_x = actor_center_x(&vm, [80, 135, 220, 184], [33, 255, 255]);
                key(&mut vm, 8, 7, 20);
                let right_x = actor_center_x(&vm, [80, 135, 220, 184], [33, 255, 255]);
                report.capture(
                    &vm,
                    &format!("{case}-right"),
                    "Right moves the cyan player in the manually started pyramid",
                );
                assert!(
                    right_x > initial_x + 8.0,
                    "Right must move the actual player"
                );
                key(&mut vm, 8, 4, 20);
            } else {
                key(&mut vm, 8, 7, 20);
                key(&mut vm, 8, 0, 15);
            }
            frames(
                &mut vm,
                if hash.starts_with("02cb912e63de") {
                    30
                } else {
                    300
                },
            );
            report.capture(
                &vm,
                &format!("{case}-action"),
                "physical game controls plus guest time; visual movement/stage review pending",
            );
            let mut waited = false;
            for _ in 0..3000 {
                if structured_graphics(&vm) {
                    break;
                }
                waited = true;
                frames(&mut vm, 1);
            }
            if waited {
                report.capture(
                    &vm,
                    &format!("{case}-action-settled"),
                    "bounded transition wait; final observed action scene",
                );
            }
            graphic_scene(&vm);
            assert!(
                vm.bus.vdp.completed_frame().unwrap().pixels.as_ref() != before,
                "static scene did not respond or animate after real switch input"
            );
            assert_eq!(vm.bus.cartridge(2).unwrap().kind(), MapperKind::FmPac);
        }));
        if outcome.is_err() {
            failures.push(format!("{} {:?}", hash, item.path));
            report
                .lines
                .push(format!("ERROR\t{}\t{:?}", hash, item.path));
        }
    }
    assert!(cases > 0, "no selected cases matched");
    report.finish(&media);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn lode_background_shift(before: &[u8], after: &[u8]) -> i32 {
    assert_eq!(before.len(), 256 * 212 * 3);
    assert_eq!(after.len(), before.len());
    // This version follows the player with its camera. Upper-stage ladders,
    // gold and bricks provide a stable independent reference, above the actors.
    let score = |shift: i32| {
        (24..112)
            .flat_map(|y| (64..192).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                let a = (y * 256 + (x as i32 + shift) as usize) * 3;
                let b = (y * 256 + x) * 3;
                before[a..a + 3] == after[b..b + 3]
            })
            .count()
    };
    let (shift, matches) = (-48..=48)
        .map(|shift| (shift, score(shift)))
        .max_by_key(|(_, score)| *score)
        .unwrap();
    assert!(
        matches > 10_000 && matches > score(0) + 100,
        "a real coherent map scroll is required: offset={shift}, matched={matches}"
    );
    shift
}

fn actor_center_x(vm: &Machine, rect: [usize; 4], color: [u8; 3]) -> f64 {
    let frame = vm.bus.vdp.completed_frame().unwrap();
    assert_eq!(frame.width, 256);
    let pixels = frame.pixels.as_chunks::<3>().0;
    let [left, top, right, bottom] = rect;
    let mut sum = 0;
    let mut count = 0;
    for y in top..bottom {
        for x in left..right {
            if pixels[y * frame.width + x] == color {
                sum += x;
                count += 1;
            }
        }
    }
    assert!(
        (10..100).contains(&count),
        "the selected player sprite must be visible"
    );
    sum as f64 / f64::from(count)
}

fn gradius_ship_y(vm: &Machine) -> f64 {
    let frame = vm.bus.vdp.completed_frame().unwrap();
    assert_eq!(frame.width, 256);
    let pixels = frame.pixels.as_chunks::<3>().0;
    let mut sum = 0;
    let mut count = 0;
    for y in 24..168 {
        for x in 32..64 {
            if pixels[y * 256 + x] == [255; 3] {
                sum += y;
                count += 1;
            }
        }
    }
    assert!(
        (3..80).contains(&count),
        "the white player ship must be visible"
    );
    sum as f64 / f64::from(count)
}

#[test]
#[ignore = "explicit diagnostic: requires exact media filter and a bounded ordinary-switch script"]
fn scripted_supplied_media_replays_only_physical_switches() {
    let script = std::env::var_os("MSX_COLLECTION_SCRIPT")
        .map(PathBuf::from)
        .expect("set MSX_COLLECTION_SCRIPT to an explicit bounded input script");
    let filter = std::env::var("MSX_COLLECTION_FILTER").expect("set an exact media SHA256 prefix");
    assert!(!filter.contains(',') && filter.len() >= 12);
    let media = inventory();
    let mut report = Report::new(&media);
    let selected: BTreeMap<_, _> = media
        .iter()
        .filter(|item| item.hash.starts_with(&filter))
        .map(|item| (&item.hash, item))
        .collect();
    assert_eq!(selected.len(), 1, "one unique media identity is required");
    let item = selected.values().next().unwrap();
    let ram = std::env::var("MSX_COLLECTION_RAM")
        .map(|value| value.parse::<usize>().unwrap())
        .unwrap_or(65536);
    assert!([65536, 131072, 262144, 524288].contains(&ram));
    let rom = item.path.extension().unwrap().eq_ignore_ascii_case("rom");
    let fmpac = std::env::var("MSX_COLLECTION_NO_FMPAC").as_deref() != Ok("1");
    let mut vm = machine(ram, fmpac);
    let bytes = fs::read(&item.path).unwrap();
    if rom {
        let DetectionDecision::Automatic(kind) = detect_rom(&bytes).decision else {
            panic!("the selected ROM needs an explicit board diagnostic first");
        };
        vm.bus.load_cartridge(1, kind, bytes).unwrap();
    } else {
        vm.bus
            .fdc
            .insert(
                DiskImage::from_bytes(bytes).unwrap(),
                std::env::var("MSX_COLLECTION_WRITABLE").as_deref() != Ok("1"),
                0,
            )
            .unwrap();
    }
    if let Some(path) = std::env::var_os("MSX_COLLECTION_RESTORE") {
        game_driver::restore(&mut vm, &PathBuf::from(path)).unwrap();
    }
    game_driver::script(&mut vm, &script);
    report.capture(
        &vm,
        "script-final",
        "explicit physical-switch diagnostic; not a gameplay acceptance result",
    );
    report.finish(&media);
}

/// Use the same guest controls as the independently retained per-game tests.
/// Several Konami games start in an attract scene: Space there is not the same
/// operation as Space at their actual title. No BIOS RAM or game state is edited.
fn start_rom_scene(vm: &mut Machine, hash: &str) {
    if [
        "399447d80120",
        "89cfeee7d990",
        "84426787217e",
        "6e7a8a2d2fad",
        "c7f138f16ddb",
    ]
    .iter()
    .any(|prefix| hash.starts_with(prefix))
    {
        key(vm, 8, 7, 20); // Leave the attract scene with a cursor key.
        frames(vm, 180);
        key(vm, 8, 0, 30); // Start from the title.
        if hash.starts_with("c7f138f16ddb") {
            // START SELECT is a real second menu, followed by the walking-to-
            // pyramid introduction. A title/start edge alone does not enter play.
            frames(vm, 180);
            key(vm, 8, 0, 3);
            frames(vm, 1500);
        } else if hash.starts_with("399447d80120") {
            // The original Japanese radio call advances with Return. Snake's
            // entrance walk must complete before cursor input controls him.
            frames(vm, 1600);
            for _ in 0..4 {
                key(vm, 7, 7, 3);
                frames(vm, 180);
            }
            frames(vm, 600);
        } else if hash.starts_with("89cfeee7d990") {
            frames(vm, 1200);
            for _ in 0..8 {
                key(vm, 8, 0, 20); // Read the opening radio call.
                frames(vm, 180);
            }
        } else {
            frames(vm, 900);
        }
    } else if hash.starts_with("51475af0f566") {
        // At 1800 frames the R-Type tagline and copyright have finished drawing.
        // A single start edge avoids restarting the later stage/death sequence.
        key(vm, 8, 0, 30);
        frames(vm, 600);
    } else if hash.starts_with("02cb912e63de") {
        // Replay the separately retained Lode Runner+ worker regression from
        // power-on; its early menu acknowledgements are not interchangeable
        // with holding Start after the title has entered its later cycle.
        let rom = vm.bus.cartridge(1).unwrap().rom().to_vec();
        *vm = machine(65536, true);
        vm.bus.load_cartridge(1, MapperKind::Ascii8, rom).unwrap();
        for target in [600, 1200, 3600] {
            if vm.frames() < target {
                frames(vm, target - vm.frames());
            }
            key(vm, 8, 0, 3);
            if target == 1200 {
                key(vm, 7, 7, 3);
            }
            if target == 3600 {
                vm.bus.peripherals.set_joystick(
                    0,
                    sony_msx::peripherals::JoystickState {
                        trigger_a: true,
                        ..Default::default()
                    },
                    vm.cycles(),
                );
                frames(vm, 6);
                vm.bus
                    .peripherals
                    .set_joystick(0, Default::default(), vm.cycles());
            }
        }
        frames(vm, 600);
    } else if hash.starts_with("42a0470e9ff2") || hash.starts_with("f37f768926dd") {
        key(vm, 8, 0, 20);
        frames(vm, 600);
        key(vm, 8, 0, 20);
        frames(vm, 1800);
    } else if hash.starts_with("cfcab1d74893") {
        key(vm, 8, 0, 30);
        frames(vm, 180);
        key(vm, 0, 4, 20);
        frames(vm, 60);
    } else {
        // Unreviewed menu flows remain explicitly classified by their captures.
        for _ in 0..4 {
            key(vm, 8, 0, 15);
            frames(vm, 285);
            key(vm, 7, 7, 4);
        }
        frames(vm, 900);
    }
}

fn structured_graphics(vm: &Machine) -> bool {
    let Some(frame) = vm.bus.vdp.completed_frame() else {
        return false;
    };
    let colors: BTreeSet<_> = frame.pixels.as_chunks::<3>().0.iter().copied().collect();
    colors.len() >= 3
        && frame
            .pixels
            .chunks(frame.width * 3)
            .map(sha256_hex)
            .collect::<BTreeSet<_>>()
            .len()
            > 30
}
fn disk_role(hash: &str) -> &'static str {
    match &hash[..12] {
        "23881ab89d50" | "601c7105f855" => {
            "F1 circuit data; racing aliases; game-consumption requires requested swap"
        }
        "9b567c836ee7" | "288da336de6d" => "RuneWorth Game B/A; consumed after boot disk",
        "67a4fec5fb2f" | "015076ef9402" => {
            "RuneWorth User C / preserved saved character; never boot independently"
        }
        "55072be0b570" => "Sangokushi II Game B; strategy alias",
        "085af3f1f68c" | "fa7f6bedff1c" => {
            "Sangokushi II User D / preserved campaign; never boot independently"
        }
        "167fb8b5d1f0" => "Ultima IV Britain/world data, not Ultima V",
        "70409a85f08a" | "1fc1970e46d1" => "Ultima IV character/data save medium",
        "2a57bad1d6cd" | "658f67f01341" => "Ys II Data Disk variants; insert at RET request",
        "bffafa5cb6ed" | "1c7269c9554f" | "c5a07db1dc37" => {
            "Ys II saved/user media variants; never boot independently"
        }
        "73e0a0f83cdf" => "3 Wishes disk 2, paired with disk 1",
        "e31f48e1045b" => "Laydock II second disk; later media context",
        "927288e12866" => "Laydock II preserved pilot copy; original pilot files retained",
        "669b2c62d238" => "blank MSX-DOS FAT12 user medium; expected BASIC, not game",
        _ => "boot/program medium; separate genuine-BIOS scene check required",
    }
}

fn media_by_prefix<'a>(media: &'a [Media], prefix: &str) -> &'a Media {
    media
        .iter()
        .find(|item| item.hash.starts_with(prefix))
        .unwrap_or_else(|| panic!("missing supplied media identity {prefix}"))
}
fn skip_intro(vm: &mut Machine, until: u64) {
    let start = vm.frames();
    for offset in (600..until).step_by(300) {
        let target = start + offset;
        if vm.frames() < target {
            frames(vm, target - vm.frames());
        }
        vm.bus.keyboard.set_key(8, 0, true);
        vm.bus.keyboard.set_key(7, 7, true);
        frames(vm, 5);
        vm.bus.keyboard.set_key(8, 0, false);
        vm.bus.keyboard.set_key(7, 7, false);
        frames(vm, 5);
    }
    if vm.frames() < start + until {
        frames(vm, start + until - vm.frames());
    }
}
fn swap_read_only(vm: &mut Machine, item: &Media) {
    let deadline = vm.cycles() + 3_579_545 * 6;
    while vm.bus.fdc.snapshot().busy && vm.cycles() < deadline {
        vm.step();
    }
    assert!(
        !vm.bus.fdc.snapshot().busy,
        "swap must wait for real drive idle"
    );
    let cpu = vm.cpu.regs;
    let cycles = vm.cycles();
    let frame = vm.frames();
    vm.bus.fdc.eject(cycles).unwrap();
    vm.bus
        .fdc
        .insert(
            DiskImage::from_bytes(fs::read(&item.path).unwrap()).unwrap(),
            true,
            cycles,
        )
        .unwrap();
    assert_eq!(vm.cpu.regs, cpu);
    assert_eq!(
        (vm.cycles(), vm.frames()),
        (cycles, frame),
        "data swaps must not reset or execute the CPU"
    );
}

fn ys_data_prompt(vm: &Machine) -> bool {
    let Some(frame) = vm.bus.vdp.completed_frame() else {
        return false;
    };
    if (frame.width, frame.height) != (256, 212) {
        return false;
    }
    // Visually checked glyph mask for the actual bitmap prompt:
    // "INSERT DATADISK / IN DRIVE A-RET." text_screen() decodes name tables,
    // so it cannot serve as an oracle for these SCREEN 5 bitmap letters.
    let mask: Vec<_> = frame.pixels[64 * 256 * 3..112 * 256 * 3]
        .as_chunks::<3>()
        .0
        .iter()
        .map(|pixel| u8::from(*pixel == [255; 3]))
        .collect();
    sha256_hex(&mask) == "3a0f683124a08a38dd7cb3758a0140c8973980ab12f5f07965c7f03cfcd4615c"
}

#[test]
#[ignore = "boots supplied disk sets in their actual boot/data roles through the genuine Sony BIOS"]
fn disk_boot_sets_reach_scenes_and_requested_data_swaps_keep_the_cpu_running() {
    let media = inventory();
    let mut report = Report::new(&media);
    let mut failures = Vec::new();
    let mut cases = 0;
    for (label, prefix, ram, writable, control) in [
        ("anti-air", "bb0056e1588e", 65536, false, false),
        ("feedback", "9d54275b5c20", 65536, false, false),
        ("three-wishes", "2d72f826a657", 65536, false, false),
        ("f1-opening", "18205ae531de", 65536, false, false),
        (
            "gradius3-original-derived-compat-copy",
            "baad76edeb03",
            524288,
            true,
            false,
        ),
        (
            "gradius3-configured-derived-compat-copy",
            "425b2097f2d0",
            524288,
            true,
            false,
        ),
        ("laydock2", "06121e119f2b", 65536, false, false),
        ("load-runner", "03617bff3cf1", 65536, false, false),
        ("psycho-world", "3a6feab9798c", 65536, false, false),
        ("runeworth-dd", "51f40a704440", 65536, false, false),
        ("sangokushi-ii", "bdfcf4e43a44", 65536, false, true),
        ("ultima-iv", "ea865e97b3a1", 65536, false, false),
        ("ultima-iv-alt", "0fde51c719db", 65536, false, false),
        ("undeadline", "084b8bd63696", 65536, false, false),
        ("ys-ii", "0712c49e26b3", 65536, false, false),
    ] {
        let source = media_by_prefix(&media, prefix);
        if !selected(&source.hash) {
            continue;
        }
        cases += 1;
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut vm = machine(ram, true);
            let source_bytes = fs::read(&source.path).unwrap();
            let disk_bytes = if label.starts_with("gradius3") {
                // Explicitly modified GUEST copy. The original release loops
                // during external-FM initialization on this real Sony topology;
                // never label this derived-image result as an original pass.
                let copy = msx_disk_cli::compatibility::prepare_copy(
                    msx_disk_cli::compatibility::GRADIUS_INTERNAL_FM,
                    &source_bytes,
                )
                .unwrap();
                assert_eq!(
                    source_bytes
                        .iter()
                        .zip(&copy.bytes)
                        .filter(|(a, b)| a != b)
                        .count(),
                    12
                );
                fs::write(
                    report
                        .guard
                        .as_ref()
                        .unwrap()
                        .join(format!("{label}-provenance.json")),
                    copy.provenance_json(),
                )
                .unwrap();
                eprintln!(
                    "{label}: explicit internal-APRL guest compatibility copy; original={} derived={}; external FM-PAC2 retained",
                    copy.source_sha256, copy.output_sha256
                );
                copy.bytes
            } else {
                source_bytes
            };
            vm.bus
                .fdc
                .insert(DiskImage::from_bytes(disk_bytes).unwrap(), !writable, 0)
                .unwrap();
            if control {
                vm.bus.keyboard.set_key(6, 1, true);
                frames(&mut vm, 900);
                vm.bus.keyboard.set_key(6, 1, false);
            }
            if label.starts_with("gradius3") {
                // Native disk timings and the first-run power configuration
                // precede its title. Do not confuse STAGE01 or GAMEOVER with
                // a uniform/stalled display by sampling a later death loop.
                frames(&mut vm, 6000);
                key(&mut vm, 8, 0, 3);
                frames(&mut vm, 3840);
                key(&mut vm, 8, 0, 3);
                frames(&mut vm, 2760);
            } else if label == "psycho-world" {
                frames(&mut vm, 7200);
                key(&mut vm, 8, 0, 3);
                frames(&mut vm, 100);
                key(&mut vm, 8, 6, 3);
                frames(&mut vm, 100);
                key(&mut vm, 8, 0, 3);
                frames(&mut vm, 100);
                key(&mut vm, 8, 0, 3);
                frames(&mut vm, 2400);
            } else {
                skip_intro(&mut vm, 7200);
            }
            if label == "laydock2" {
                // The default FM-PAC configuration loads its music/mission
                // after SELECT -> GAME START -> 1 PLAYER. The sparse SELECT
                // menu is legitimate, but it is not the mission oracle.
                frames(&mut vm, 3600);
                report.capture(
                    &vm,
                    "disk-laydock2-game-start",
                    "SELECT menu; Game Start is selected before confirmation",
                );
                key(&mut vm, 8, 0, 4);
                frames(&mut vm, 120);
                report.capture(
                    &vm,
                    "disk-laydock2-one-player",
                    "How many players? Default 1 Player selected",
                );
                key(&mut vm, 8, 0, 4);
                frames(&mut vm, 4800);
            }
            report.capture(
                &vm,
                &format!("disk-{label}-boot"),
                if label.starts_with("gradius3") {
                    "explicit internal-APRL guest compatibility COPY; original release requires this workflow on Sony+externalFM; genuine boot and stage"
                } else {"real boot + documented skip keys; classify title/menu/request/gameplay visually"},
            );
            assert!(
                !vm.bus.vdp.text_screen().contains("MSX BASIC"),
                "bootable game returned to BASIC"
            );
            assert!(
                vm.bus.fdc.snapshot().bytes_read > 512,
                "game must actually consume disk data"
            );
            if label.starts_with("gradius3") {
                graphic_scene(&vm);
                let initial_y = gradius_ship_y(&vm);
                key(&mut vm, 8, 5, 24);
                let up_y = gradius_ship_y(&vm);
                report.capture(
                    &vm,
                    &format!("disk-{label}-up"),
                    "Up moves the white ship above its starting height",
                );
                assert!(up_y < initial_y - 12.0, "Up must move the ship");
                key(&mut vm, 8, 6, 48);
                report.capture(
                    &vm,
                    &format!("disk-{label}-down"),
                    "Down reverses the manually controlled ship",
                );
                assert!(
                    gradius_ship_y(&vm) > up_y + 24.0,
                    "Down must reverse the ship"
                );
            } else if label == "ys-ii" {
                assert!(ys_data_prompt(&vm), "expected real Ys II data request");
                let before = vm.bus.fdc.snapshot().bytes_read;
                swap_read_only(&mut vm, media_by_prefix(&media, "658f67f01341"));
                for _ in 0..24 {
                    key(&mut vm, 7, 7, 5);
                    frames(&mut vm, 295);
                }
                report.capture(
                    &vm,
                    "disk-ys-ii-data",
                    "Data Disk consumed after explicit RET request; room/town scene review",
                );
                assert!(vm.bus.fdc.snapshot().bytes_read > before + 512);
                graphic_scene(&vm);
            } else if label == "runeworth-dd" {
                swap_read_only(&mut vm, media_by_prefix(&media, "288da336de6d"));
                for _ in 0..12 {
                    key(&mut vm, 2, 6, 5);
                    key(&mut vm, 7, 7, 5);
                    frames(&mut vm, 290);
                }
                report.capture(
                    &vm,
                    "disk-runeworth-game-a",
                    "Game A after opening disk; next user/media prompt review",
                );
            } else if label == "f1-opening" {
                graphic_scene(&vm);
            } else if !structured_graphics(&vm) {
                // Preserve the exact late state before reporting a bounded
                // loader/menu failure; never turn a blank canvas into a pass.
                frames(&mut vm, 3600);
                report.capture(
                    &vm,
                    &format!("disk-{label}-late"),
                    "extra bounded loader interval; no game-specific memory changes",
                );
                graphic_scene(&vm);
            }
            assert_eq!(vm.bus.cartridge(2).unwrap().kind(), MapperKind::FmPac);
        }));
        if outcome.is_err() {
            failures.push(label);
            report.lines.push(format!("ERROR\tdisk-{label}\t{prefix}"));
        }
    }
    assert!(cases > 0);
    report.finish(&media);
    assert!(
        failures.is_empty(),
        "disk cases need investigation: {failures:?}"
    );
}

#[test]
#[ignore = "reads every supplied data/save/boot image through the WD2793 without changing any source"]
fn every_disk_path_has_lossless_controller_read_coverage_in_its_declared_media_role() {
    use sony_msx::devices::fdc::Fdc;
    let media = inventory();
    let mut report = Report::new(&media);
    let mut unique = BTreeMap::new();
    for item in &media {
        if !item.path.extension().unwrap().eq_ignore_ascii_case("rom") {
            unique.entry(item.hash.clone()).or_insert(item);
        }
    }
    let mut cases = 0;
    for (hash, item) in unique {
        if !selected(&hash) {
            continue;
        }
        cases += 1;
        let original = fs::read(&item.path).unwrap();
        let image = DiskImage::from_bytes(original.clone()).unwrap();
        let geometry = image.geometry();
        let mut fdc = Fdc::default();
        fdc.insert(image, true, 0).unwrap();
        fdc.write(5, 0x80, 0);
        let mut now = 0;
        for track in 0..geometry.tracks as u8 {
            fdc.write(3, track, now);
            fdc.write(0, 0x10, now);
            for _ in 0..300 {
                if !fdc.snapshot().busy {
                    break;
                }
                now = fdc.snapshot().deadline.unwrap();
                fdc.advance(now);
            }
            assert!(!fdc.snapshot().busy);
            assert_eq!(fdc.drive().head_track(), track);
            for side in 0..geometry.sides {
                fdc.write(4, side, now);
                for sector in 1..=geometry.sectors_per_track {
                    fdc.write(2, sector, now);
                    fdc.write(0, 0x80, now);
                    let mut data = Vec::new();
                    for _ in 0..2048 {
                        if fdc.snapshot().drq {
                            data.push(fdc.read(3, now));
                        } else if fdc.snapshot().busy {
                            now = fdc.snapshot().deadline.expect("active read event");
                            fdc.advance(now);
                        } else {
                            break;
                        }
                    }
                    assert_eq!(
                        fdc.peek(0, now) & 0x5c,
                        0,
                        "{} CHS {track}/{side}/{sector}",
                        item.path.display()
                    );
                    let offset = ((usize::from(track) * usize::from(geometry.sides)
                        + usize::from(side))
                        * usize::from(geometry.sectors_per_track)
                        + usize::from(sector - 1))
                        * usize::from(geometry.sector_size);
                    assert_eq!(
                        data,
                        &original[offset..offset + usize::from(geometry.sector_size)],
                        "{} CHS {track}/{side}/{sector}",
                        item.path.display()
                    );
                }
            }
        }
        assert_eq!(fdc.image().unwrap().bytes(), original);
        assert!(!fdc.image().unwrap().is_dirty());
        let line = format!(
            "disk-{}\tWD2793 Native\t0\t0000\tn/a\t{}\t{}\t{}; complete physical read, not a gameplay verdict",
            &hash[..12],
            fdc.snapshot().bytes_read,
            fdc.snapshot().bytes_written,
            disk_role(&hash)
        );
        eprintln!("{line}");
        report.lines.push(line);
    }
    assert!(cases > 0);
    report.finish(&media);
}
