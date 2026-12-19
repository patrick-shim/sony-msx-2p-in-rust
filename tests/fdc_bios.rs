//! Firmware acceptance: no disk BIOS traps, RAM injection or ROM patches.
use msx_disk_image::DiskImage;
use msx_disk_storage::{DiskFile, WritePolicy};
use sony_msx::{
    devices::{
        fdc::trace::{DiskTraceConfig, Event},
        vdp::CYCLES_PER_FRAME,
    },
    input,
    machine::{BiosImages, Machine},
};
#[path = "support/temp_workspace.rs"]
mod scratch;
use scratch::TempWorkspace;
use std::path::Path;

fn machine(image: DiskImage, protected: bool, traced: bool) -> Machine {
    let bios = BiosImages::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("local/bios"))
        .expect("run tools/import-reference.ps1 to supply the unmodified Sony ROMs");
    let mut machine = Machine::new(bios).unwrap();
    if traced {
        machine.bus.fdc.set_trace(Some(DiskTraceConfig {
            max_events: 20_000,
            ..Default::default()
        }));
    }
    machine.bus.fdc.insert(image, protected, 0).unwrap();
    for _ in 0..1800 {
        run_frames(&mut machine, 1);
        let screen = machine.bus.vdp.text_screen();
        if screen.contains("Disk BASIC version 1.0")
            && screen.lines().any(|line| line.trim() == "Ok")
        {
            return machine;
        }
    }
    panic!(
        "disk boot did not return to BASIC; pc={:04x}, fdc={:?}, screen={:?}",
        machine.cpu.regs.pc,
        machine.bus.fdc.snapshot(),
        machine.bus.vdp.text_screen()
    );
}

fn run_frames(machine: &mut Machine, frames: u64) {
    let end = machine.cycles() + frames * CYCLES_PER_FRAME;
    while machine.cycles() < end {
        machine.step();
    }
}

fn type_command(machine: &mut Machine, text: &str) {
    for key in input::encode(text).unwrap() {
        key.set(&mut machine.bus.keyboard, true);
        run_frames(machine, 3);
        key.set(&mut machine.bus.keyboard, false);
        run_frames(machine, 3);
        if key.is_enter() {
            run_frames(machine, 600);
        }
    }
}

// Read FAT12 independently of the image/controller implementation, including
// the directory's actual length and both FAT copies. No assumed data LBA.
fn file_bytes(bytes: &[u8], name: &[u8; 11]) -> Vec<u8> {
    let word = |at| usize::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]));
    let sector_size = word(11);
    let cluster_size = usize::from(bytes[13]) * sector_size;
    let fat_start = word(14) * sector_size;
    let fat_len = word(22) * sector_size;
    assert_eq!(
        &bytes[fat_start..fat_start + fat_len],
        &bytes[fat_start + fat_len..fat_start + 2 * fat_len]
    );
    let root_start = fat_start + usize::from(bytes[16]) * fat_len;
    let root_len = word(17) * 32;
    let data_start = root_start + root_len.div_ceil(sector_size) * sector_size;
    let entry = bytes[root_start..root_start + root_len]
        .as_chunks::<32>()
        .0
        .iter()
        .find(|entry| &entry[..11] == name)
        .expect("BASIC SAVE did not create the FAT directory entry");
    let length = u32::from_le_bytes(entry[28..32].try_into().unwrap()) as usize;
    let mut cluster = usize::from(u16::from_le_bytes(entry[26..28].try_into().unwrap()));
    let mut result = Vec::new();
    for _ in 0..720 {
        assert!((2..0xff0).contains(&cluster), "invalid FAT12 chain");
        let offset = data_start + (cluster - 2) * cluster_size;
        result.extend_from_slice(&bytes[offset..offset + cluster_size]);
        let at = fat_start + cluster * 3 / 2;
        let pair = usize::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]));
        cluster = if cluster & 1 == 0 {
            pair & 0xfff
        } else {
            pair >> 4
        };
        if cluster >= 0xff8 {
            assert!(result.len() >= length);
            result.truncate(length);
            return result;
        }
    }
    panic!("FAT12 chain did not terminate");
}

#[test]
fn sony_disk_basic_saves_fat12_flushes_reopens_loads_and_runs() {
    let scratch = TempWorkspace::new("fdc-bios");
    let policy = WritePolicy::new(scratch.path()).unwrap();
    let path = scratch.join("local/disks/roundtrip.dsk");
    policy
        .create_image(&path, &DiskImage::formatted_720k())
        .unwrap();
    let (mut file, image) = DiskFile::open(&path, true, &policy).unwrap();
    let mut writer = machine(image, false, true);
    type_command(&mut writer, "10 PRINT 42\nSAVE \"ROUND.BAS\",A");
    let screen = writer.bus.vdp.text_screen();
    assert!(!screen.to_ascii_lowercase().contains("error"), "{screen}");
    assert!(
        writer.bus.fdc.snapshot().sectors_written >= 5,
        "{:?}",
        writer.bus.fdc.snapshot()
    );
    assert!(!writer.bus.fdc.snapshot().busy);
    let image = writer.bus.fdc.image_mut().unwrap();
    assert!(image.is_dirty());
    assert_eq!(
        file_bytes(image.bytes(), b"ROUND   BAS"),
        b"10 PRINT 42\r\n\x1a"
    );
    assert!(file.flush(image).unwrap());
    assert!(!image.is_dirty());
    assert!(!file.flush(image).unwrap());
    assert!(
        writer
            .bus
            .fdc
            .trace()
            .unwrap()
            .events()
            .iter()
            .any(|entry| matches!(entry.event, Event::SectorCommit { .. }))
    );

    let (_, saved) = DiskFile::open(&path, false, &policy).unwrap();
    assert_eq!(
        file_bytes(saved.bytes(), b"ROUND   BAS"),
        b"10 PRINT 42\r\n\x1a"
    );
    let baseline = saved.bytes().to_vec();
    let mut reader = machine(saved, true, false);
    type_command(&mut reader, "LOAD \"ROUND.BAS\"\nRUN");
    let screen = reader.bus.vdp.text_screen();
    assert!(
        screen.lines().any(|line| line.trim() == "42"),
        "BASIC LOAD/RUN failed: {screen}"
    );
    assert_eq!(reader.bus.fdc.image().unwrap().bytes(), baseline);
    assert!(!reader.bus.fdc.drive().is_dirty());
    assert!(reader.bus.fdc.trace().is_none());

    // The real BIOS sees the hardware protection bit and reports the failure.
    type_command(&mut reader, "SAVE \"NO.BAS\",A");
    let screen = reader.bus.vdp.text_screen();
    assert!(screen.to_ascii_lowercase().contains("protect"), "{screen}");
    assert_eq!(reader.bus.fdc.image().unwrap().bytes(), baseline);
    assert_eq!(reader.bus.fdc.snapshot().sectors_written, 0);
}
