//! Opt-in supplied-game regression, never native desktop automation.
//! Run: cargo test --release --test fdd_game -- --ignored --nocapture
//! Override the read-only disk with MSX_PSYCHO_WORLD_DISK if stored elsewhere.
use msx_disk_image::DiskImage;
use sony_msx::{
    devices::{
        fdc::{
            FddMode,
            trace::{DiskTraceConfig, Event},
        },
        vdp::{frame::Frame, mode::DisplayMode},
    },
    diagnostics::digest::sha256_hex,
    machine::{BiosImages, Machine},
};
use std::{
    fs,
    path::{Path, PathBuf},
};

const DISK_SHA256: &str = "3a6feab9798c1b945c37d89fac30e23870954a4d109f8851a573b9e34ae3bb21";
const READ_BYTES: u64 = 122_880;
const FRAME_LIMIT: u64 = 11_000;

fn frames(machine: &mut Machine, count: u64) {
    let end = machine.frames() + count;
    assert!(
        end <= FRAME_LIMIT,
        "bounded Psycho World frame budget exhausted"
    );
    while machine.frames() < end {
        machine.step();
    }
}
fn until_frame(machine: &mut Machine, target: u64) {
    assert!(
        machine.frames() <= target,
        "game missed the shared input schedule"
    );
    frames(machine, target - machine.frames());
}
fn pulse(machine: &mut Machine, row: u8, column: u8) {
    machine.bus.keyboard.set_key(row, column, true);
    frames(machine, 3);
    machine.bus.keyboard.set_key(row, column, false);
    frames(machine, 3);
}
fn completed(machine: &Machine) -> Frame {
    machine
        .bus
        .vdp
        .completed_frame()
        .expect("game must seal a real VDP frame")
        .clone()
}
fn pixel(frame: &Frame, x: usize, y: usize) -> &[u8] {
    &frame.pixels[(y * frame.width + x) * 3..(y * frame.width + x + 1) * 3]
}
fn hero_x(frame: &Frame) -> (u64, u64) {
    // The opening hero's purple clothing is unique in this small spawn area.
    // Locate the sprite in the visible picture, without reading game RAM.
    let mut sum = 0;
    let mut count = 0;
    for y in 96..140 {
        for x in 0..120 {
            if pixel(frame, x, y) == [148, 0, 222] {
                sum += x as u64;
                count += 1;
            }
        }
    }
    assert!(count > 20, "opening hero must be visible above the HUD");
    (sum, count)
}
fn run(mode: FddMode, bytes: &[u8]) -> (Vec<u8>, u64) {
    let bios = Path::new(env!("CARGO_MANIFEST_DIR")).join("local/bios");
    let images = BiosImages::load(&bios).unwrap_or_else(|error| {
        panic!(
            "Psycho World requires local Sony BIOS assets at {}: {error}",
            bios.display()
        )
    });
    let mut machine = Machine::new(images).unwrap();
    machine.bus.fdc.set_mode(mode, 0).unwrap();
    machine
        .bus
        .fdc
        .insert(DiskImage::from_bytes(bytes.to_vec()).unwrap(), true, 0)
        .unwrap();
    machine.bus.fdc.set_trace(Some(DiskTraceConfig {
        max_events: 500_000,
        transfers: true,
        registers: false,
        status_reads: false,
        commands: false,
        status: false,
        sector_commits: false,
        selection: false,
        media: false,
        ..Default::default()
    }));
    loop {
        let state = machine.bus.fdc.snapshot();
        if state.bytes_read >= READ_BYTES && !state.busy {
            break;
        }
        assert!(
            machine.frames() < 5000,
            "{mode} did not reach bounded read checkpoint: {state:?}"
        );
        machine.step();
    }
    let load_cycles = machine.cycles();
    let trace = machine.bus.fdc.trace().unwrap();
    assert_eq!(trace.dropped(), 0, "{mode} bounded read trace overflowed");
    let stream: Vec<_> = trace
        .events()
        .iter()
        .filter_map(|entry| match entry.event {
            Event::Byte {
                write: false,
                value,
                substituted: false,
                ..
            } => Some(value),
            _ => None,
        })
        .collect();
    assert_eq!(
        stream.len(),
        READ_BYTES as usize,
        "{mode} must stop at the same idle sector boundary"
    );
    assert_eq!(
        sha256_hex(&stream),
        "30a93925a890abe46bc95247d544c53b9f516494d08631ad5792b89a3ed4d5a7"
    );
    machine.bus.fdc.set_trace(None);
    until_frame(&mut machine, 7200);
    pulse(&mut machine, 8, 0); // Intro -> start menu.
    until_frame(&mut machine, 7320);
    let menu = completed(&machine);
    pulse(&mut machine, 8, 6); // DOWN selects Start rather than DataLoad.
    until_frame(&mut machine, 7440);
    pulse(&mut machine, 8, 0);
    until_frame(&mut machine, 7560);
    pulse(&mut machine, 8, 0); // Confirm Yes.
    until_frame(&mut machine, 10200);
    let stage = completed(&machine);
    // The real V9958 samples BL in left erase, before these visible rows.
    // The tile/bitmap switch must leave the complete black gap above the HUD;
    // later table/scroll writes cannot reinterpret an already scanned row.
    for y in 144..150 {
        for x in 0..stage.width {
            assert_eq!(pixel(&stage, x, y), [0, 0, 0], "{mode} split gap {x},{y}");
        }
    }
    eprintln!(
        "{mode}: prefix_cycles={load_cycles} frames={} mode={:?} geometry={}x{} writes={} stage_sha={}",
        machine.frames(),
        machine.bus.vdp.display_mode(),
        stage.width,
        stage.height,
        machine.bus.fdc.snapshot().bytes_written,
        sha256_hex(&stage.pixels)
    );
    assert_eq!(machine.bus.vdp.display_mode(), DisplayMode::Graphic4);
    assert_eq!((stage.width, stage.height), (256, 212));
    assert_ne!(
        stage.pixels, menu.pixels,
        "{mode} Start input must leave the menu"
    );
    // Stable independently inspected anchors: HUD border/panel/title, grass,
    // ladder and opening hero. This rejects a blank or WORLD 1 START frame.
    for (x, y, rgb) in [
        (13, 152, [148, 148, 148]),
        (17, 157, [107, 33, 181]),
        (90, 180, [255, 255, 74]),
        (143, 156, [0, 181, 181]),
        (17, 80, [33, 148, 33]),
        (121, 50, [148, 107, 74]),
    ] {
        assert_eq!(
            pixel(&stage, x, y),
            rgb,
            "{mode} stable game anchor {x},{y}"
        );
    }
    let before = hero_x(&stage);
    machine.bus.keyboard.set_key(8, 7, true);
    frames(&mut machine, 24);
    machine.bus.keyboard.set_key(8, 7, false);
    frames(&mut machine, 6);
    let after = hero_x(&completed(&machine));
    assert!(
        after.0 * before.1 > before.0 * after.1 + 4 * before.1 * after.1,
        "{mode} ordinary RIGHT input must move the visible hero"
    );
    let state = machine.bus.fdc.snapshot();
    assert_eq!(state.bytes_written, 0);
    assert_eq!(state.sectors_written, 0);
    assert!(machine.bus.fdc.drive().write_protected());
    assert!(!machine.bus.fdc.image().unwrap().is_dirty());
    assert!(machine.bus.fdc.image().unwrap().bytes() == bytes);
    (stream, load_cycles)
}

#[test]
#[ignore = "requires the supplied read-only Psycho World disk and local Sony BIOS; set MSX_PSYCHO_WORLD_DISK"]
fn supplied_psycho_world_native_and_turbo_read_identical_bytes_and_start_the_game() {
    let path = std::env::var_os("MSX_PSYCHO_WORLD_DISK").map_or_else(
        || PathBuf::from("D:/Projects/sony-msx-hbf1xv/games/disks/Psycho World/psycho_world.dsk"),
        PathBuf::from,
    );
    let original=fs::read(&path).unwrap_or_else(|error|panic!("Psycho World disk missing at {}: {error}; set MSX_PSYCHO_WORLD_DISK to the supplied original",path.display()));
    assert_eq!(
        sha256_hex(&original),
        DISK_SHA256,
        "this regression targets the supplied Psycho World image, not a different dump"
    );
    let native = run(FddMode::Native, &original);
    let turbo = run(FddMode::Turbo, &original);
    assert_eq!(
        native.0, turbo.0,
        "actual CPU-consumed disk bytes must match exactly"
    );
    assert!(
        turbo.1 < native.1,
        "Turbo must shorten the same real-game load checkpoint"
    );
    assert_eq!(
        sha256_hex(&fs::read(&path).unwrap()),
        DISK_SHA256,
        "original source disk changed"
    );
}
