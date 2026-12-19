//! Same real Sony Disk BASIC save/load/protection workflow in both profiles.
use msx_disk_image::DiskImage;
use msx_disk_storage::{DiskFile, WritePolicy};
use sony_msx::{
    devices::fdc::{
        FddMode,
        trace::{DiskTraceConfig, Event},
    },
    diagnostics::digest::sha256_hex,
    input,
    machine::{BiosImages, Machine},
};
#[path = "support/temp_workspace.rs"]
mod scratch;
use scratch::TempWorkspace;
use std::path::Path;

fn frames(machine: &mut Machine, count: u64) {
    let end = machine.frames() + count;
    while machine.frames() < end {
        machine.step();
    }
}
fn boot(mode: FddMode, image: DiskImage, protected: bool) -> Machine {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut machine =
        Machine::new(BiosImages::load(&workspace.join("local/bios")).unwrap()).unwrap();
    machine.bus.fdc.set_mode(mode, 0).unwrap();
    machine.bus.fdc.insert(image, protected, 0).unwrap();
    for _ in 0..1800 {
        frames(&mut machine, 1);
        let screen = machine.bus.vdp.text_screen();
        if screen.contains("Disk BASIC version 1.0")
            && screen.lines().any(|line| line.trim() == "Ok")
        {
            return machine;
        }
    }
    panic!("{mode} failed to boot: {}", machine.bus.vdp.text_screen());
}
fn type_command(machine: &mut Machine, text: &str) {
    for key in input::encode(text).unwrap() {
        key.set(&mut machine.bus.keyboard, true);
        frames(machine, 3);
        key.set(&mut machine.bus.keyboard, false);
        frames(machine, 3);
        if key.is_enter() {
            frames(machine, 600);
        }
    }
}
fn active_cycles(machine: &Machine) -> u64 {
    let mut start = None;
    let mut elapsed = 0;
    let trace = machine.bus.fdc.trace().unwrap();
    assert_eq!(trace.dropped(), 0);
    for item in trace.events() {
        match item.event {
            Event::Command { value } => start = (value & 0xf0 != 0xd0).then_some(item.cycle),
            Event::Complete { .. } => {
                if let Some(begin) = start.take() {
                    elapsed += item.cycle - begin;
                }
            }
            _ => {}
        }
    }
    assert!(elapsed > 0);
    elapsed
}
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}
// Independently interpret this small, single-cluster FAT12 test file. The real
// BIOS writes the live clock into the directory and unrelated scratch bytes
// into sector slack, so neither is part of the logical SAVE payload oracle.
fn file_info(bytes: &[u8]) -> (Vec<u8>, [std::ops::Range<usize>; 2]) {
    let word = |at| usize::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]));
    let sector_size = word(11);
    let root = (word(14) + usize::from(bytes[16]) * word(22)) * sector_size;
    let root_len = word(17) * 32;
    let entry = bytes[root..root + root_len]
        .as_chunks::<32>()
        .0
        .iter()
        .position(|entry| &entry[..11] == b"TIMING  BAS")
        .expect("saved FAT12 entry");
    let at = root + entry * 32;
    let len = u32::from_le_bytes(bytes[at + 28..at + 32].try_into().unwrap()) as usize;
    let cluster_size = usize::from(bytes[13]) * sector_size;
    assert!(len < cluster_size);
    let cluster = word(at + 26);
    assert!(cluster >= 2);
    let data = root + root_len.div_ceil(sector_size) * sector_size + (cluster - 2) * cluster_size;
    (
        bytes[data..data + len].to_vec(),
        [at + 22..at + 26, data + len..data + cluster_size],
    )
}

#[test]
fn real_sony_bios_native_and_turbo_save_identical_file_bytes_and_load_in_fresh_machines() {
    let scratch = TempWorkspace::new("fdd-bios");
    let policy = WritePolicy::new(scratch.path()).unwrap();
    let directory = scratch.join("local/disks");
    let mut results = Vec::new();
    for mode in [FddMode::Native, FddMode::Turbo] {
        let path = directory.join(format!("{mode}.dsk"));
        policy
            .create_image(&path, &DiskImage::formatted_720k())
            .unwrap();
        let (mut file, image) = DiskFile::open(&path, true, &policy).unwrap();
        let mut writer = boot(mode, image, false);
        type_command(&mut writer, "10 PRINT 2468");
        writer.bus.fdc.set_trace(Some(DiskTraceConfig {
            max_events: 20_000,
            ..Default::default()
        }));
        type_command(&mut writer, "SAVE \"TIMING.BAS\",A");
        let screen = writer.bus.vdp.text_screen();
        assert!(
            !screen.to_ascii_lowercase().contains("error"),
            "{mode}: {screen}"
        );
        assert!(!writer.bus.fdc.snapshot().busy);
        let save_cycles = active_cycles(&writer);
        let sectors = writer.bus.fdc.snapshot().sectors_written;
        assert!(sectors >= 5);
        let image = writer.bus.fdc.image_mut().unwrap();
        assert!(image.is_dirty());
        assert!(file.flush(image).unwrap());
        assert!(!image.is_dirty());
        let saved_bytes = image.bytes().to_vec();
        let (payload, _) = file_info(&saved_bytes);
        assert_eq!(payload, b"10 PRINT 2468\r\n\x1a");
        assert_eq!(crc32(&payload), 0x24c03992);
        assert_eq!(
            sha256_hex(&payload),
            "61539f8bd5f705b426146993878543fe5a7931f06caab5bea90a82872fec5b70"
        );
        let (_, reopened) = DiskFile::open(&path, false, &policy).unwrap();
        assert!(reopened.bytes() == saved_bytes, "reopened image differs");
        let mut reader = boot(mode, reopened, true);
        reader.bus.fdc.set_trace(Some(DiskTraceConfig {
            max_events: 20_000,
            ..Default::default()
        }));
        type_command(&mut reader, "LOAD \"TIMING.BAS\"\nRUN");
        let screen = reader.bus.vdp.text_screen();
        assert!(
            screen.lines().any(|line| line.trim() == "2468"),
            "{mode}: {screen}"
        );
        let load_cycles = active_cycles(&reader);
        type_command(&mut reader, "SAVE \"DENIED.BAS\",A");
        assert!(
            reader
                .bus
                .vdp
                .text_screen()
                .to_ascii_lowercase()
                .contains("protect")
        );
        assert!(
            reader.bus.fdc.image().unwrap().bytes() == saved_bytes,
            "protected image changed"
        );
        assert_eq!(reader.bus.fdc.snapshot().sectors_written, 0);
        assert!(!reader.bus.fdc.image().unwrap().is_dirty());
        results.push((saved_bytes, save_cycles, load_cycles));
    }
    let (native_file, allowed) = file_info(&results[0].0);
    let (turbo_file, turbo_allowed) = file_info(&results[1].0);
    assert_eq!(native_file, turbo_file);
    assert_eq!(allowed, turbo_allowed);
    let differences: Vec<_> = results[0]
        .0
        .iter()
        .zip(&results[1].0)
        .enumerate()
        .filter_map(|(offset, (a, b))| (a != b).then_some(offset))
        .collect();
    assert!(
        differences
            .iter()
            .all(|offset| allowed.iter().any(|range| range.contains(offset))),
        "unexpected image differences at {differences:?}"
    );
    assert!(
        results[1].1 < results[0].1,
        "Turbo must shorten actual BIOS write mechanics"
    );
    assert!(
        results[1].2 < results[0].2,
        "Turbo must shorten actual BIOS read mechanics"
    );
}
