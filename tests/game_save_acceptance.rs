//! Opt-in genuine-game persistence acceptance. Input is only keyboard switches;
//! immutable source media and batteries are loaded into independent machines.
//! Explicit OS-temp captures assist review and are centrally removed afterward.
use msx_disk_image::DiskImage;
use msx_disk_storage::{PersistentFile, PersistentFormat, WritePolicy};
use sony_msx::{
    devices::{cartridge::MapperKind, fdc::FddMode},
    diagnostics::{digest::sha256_hex, image::write_png},
    machine::{BiosImages, Machine},
};
use std::{
    fs,
    path::{Path, PathBuf},
};
mod scratch {
    include!("support/temp_workspace.rs");
}

fn repository() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}
fn frames(machine: &mut Machine, count: u64) {
    let target = machine.frames() + count;
    while machine.frames() < target {
        machine.step();
    }
}
fn key(machine: &mut Machine, row: u8, column: u8) {
    machine.bus.keyboard.set_key(row, column, true);
    frames(machine, 4);
    machine.bus.keyboard.set_key(row, column, false);
    frames(machine, 12);
}
fn image(path: &Path) -> DiskImage {
    DiskImage::from_bytes(fs::read(path).unwrap()).unwrap()
}
fn capture(machine: &Machine, name: &str) {
    let Some(base) = std::env::var_os("MSX_ACCEPTANCE_OUTPUT").map(PathBuf::from) else {
        return;
    };
    let base = base.canonicalize().expect("existing owned review output");
    assert!(base.starts_with(std::env::temp_dir().canonicalize().unwrap()));
    assert!(
        base.join("OWNER.txt").is_file(),
        "review output must be owned"
    );
    let frame = machine
        .bus
        .vdp
        .completed_frame()
        .expect("genuine completed VDP frame");
    let path = base.join(format!("{name}.png"));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .unwrap();
    write_png(&mut file, frame.width, frame.height, &frame.pixels).unwrap();
    eprintln!(
        "{name}: frame={} pc={:04x} fdc={:?} sram={:?}",
        machine.frames(),
        machine.cpu.regs.pc,
        machine.bus.fdc.snapshot(),
        machine
            .bus
            .cartridge(2)
            .and_then(|c| c.sram())
            .map(|s| s.snapshot())
    );
}
fn machine_with_fmpac(pac: &[u8]) -> Machine {
    assert_eq!(pac.len(), 8206);
    assert!(pac.starts_with(b"PAC2 BACKUP DATA"));
    let root = repository();
    let mut machine = Machine::new(BiosImages::load(&root.join("local/bios")).unwrap()).unwrap();
    machine
        .bus
        .load_cartridge(
            2,
            MapperKind::FmPac,
            fs::read(root.join("roms/fmpac/fmpac.rom")).unwrap(),
        )
        .unwrap();
    machine
        .bus
        .cartridge_mut(2)
        .unwrap()
        .sram_mut()
        .unwrap()
        .load_bytes(&pac[16..])
        .unwrap();
    machine.bus.fdc.set_mode(FddMode::Turbo, 0).unwrap();
    machine
}

fn hud(machine: &Machine) -> Vec<u8> {
    let frame = machine.bus.vdp.completed_frame().unwrap();
    assert_eq!(frame.width, 256);
    frame.pixels[170 * 256 * 3..180 * 256 * 3].to_vec()
}
fn load_ys_record(pac: &[u8], record: usize, label: &str) -> (Machine, Vec<u8>) {
    assert!((1..=8).contains(&record));
    let root = repository();
    let mut machine = machine_with_fmpac(pac);
    machine
        .bus
        .fdc
        .insert(image(&root.join("disks/ys2/ys2-d1.dsk")), true, 0)
        .unwrap();
    frames(&mut machine, 3600);
    key(&mut machine, 8, 0);
    frames(&mut machine, 2400);
    assert!(
        !machine.bus.fdc.snapshot().busy,
        "wait for a genuine idle disk request before swapping"
    );
    machine
        .bus
        .fdc
        .insert(
            image(&root.join("disks/ys2/ys2-d2.dsk")),
            true,
            machine.cycles(),
        )
        .unwrap();
    key(&mut machine, 7, 7);
    frames(&mut machine, 1800);
    let initial_hud = hud(&machine);
    key(&mut machine, 6, 5); // Dismiss the opening conversation.
    frames(&mut machine, 120);
    key(&mut machine, 6, 5); // F1: the game's LOAD menu.
    frames(&mut machine, 120);
    key(&mut machine, 7, 7);
    key(&mut machine, 8, 6); // DISK -> S-RAM.
    key(&mut machine, 7, 7);
    frames(&mut machine, 120);
    for _ in 1..record {
        key(&mut machine, 8, 6);
    }
    key(&mut machine, 7, 7);
    frames(&mut machine, 120);
    key(&mut machine, 7, 7);
    frames(&mut machine, 120);
    frames(&mut machine, 1200);
    capture(&machine, &format!("{label}-loaded"));
    let restored = machine.bus.vdp.completed_frame().unwrap().clone();
    // A real saved character has replaced the opening scene's all-zero HUD.
    assert!(
        restored
            .pixels
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|pixel| **pixel != [0, 0, 0])
            .count()
            > 15_000
    );
    assert_ne!(
        hud(&machine),
        initial_hud,
        "saved character stats must replace the opening all-zero HUD"
    );
    assert!(!machine.bus.fdc.snapshot().busy);
    (machine, initial_hud)
}

#[test]
#[ignore = "requires operator Ys II media and migrated PAC2 save; never writes original media"]
fn migrated_fmpac_ys_two_loads_saves_and_reloads_in_a_fresh_machine() {
    let root = repository();
    let save=root.join("local/saves/cart2-FMPAC-3cfe44646b69a622656b96305f1b975f48ca018839f7946895f7a1352d9720aa.sram");
    let original = fs::read(&save).unwrap();
    let (mut machine, _) = load_ys_record(&original, 1, "ys2-migrated");
    let expected_hud = hud(&machine);
    key(&mut machine, 7, 0); // F4: game's SAVE selection.
    frames(&mut machine, 120);
    capture(&machine, "ys2-copy-slot-eight-selected");
    key(&mut machine, 7, 7);
    key(&mut machine, 8, 6);
    key(&mut machine, 7, 7);
    for _ in 0..7 {
        key(&mut machine, 8, 6);
    }
    key(&mut machine, 7, 7);
    key(&mut machine, 7, 7);
    frames(&mut machine, 600);
    capture(&machine, "ys2-copy-saved");
    let payload = machine
        .bus
        .cartridge(2)
        .unwrap()
        .sram()
        .unwrap()
        .bytes()
        .to_vec();
    assert_ne!(
        payload.as_slice(),
        &original[16..],
        "real SAVE must change copied SRAM"
    );
    let changes: Vec<_> = payload
        .iter()
        .zip(&original[16..])
        .enumerate()
        .filter_map(|(i, (a, b))| (a != b).then_some(i))
        .collect();
    eprintln!(
        "YsII copied-SRAM changed bytes={} range={:?}..{:?}",
        changes.len(),
        changes.first(),
        changes.last()
    );
    let scratch = scratch::TempWorkspace::new("ys2-fmpac-roundtrip");
    fs::create_dir_all(scratch.path().join("local/saves")).unwrap();
    let policy = WritePolicy::battery(scratch.path()).unwrap();
    let copied_save = scratch.path().join("local/saves/ys2.pac");
    let (mut store, _) =
        PersistentFile::open_with_format(&copied_save, PersistentFormat::FmPac, true, &policy)
            .unwrap();
    assert!(store.commit(&payload).unwrap());
    let saved_pac = fs::read(&copied_save).unwrap();
    assert_eq!(&saved_pac[16..], payload.as_slice());
    let (fresh, _) = load_ys_record(&saved_pac, 8, "ys2-fresh-copy");
    assert_eq!(
        hud(&fresh),
        expected_hud,
        "a fresh machine must recover the saved MP/EXP/GOLD fields"
    );
    assert_eq!(
        fresh.bus.fdc.snapshot().bytes_written,
        0,
        "SRAM save must not write the source disk"
    );
    assert_eq!(sha256_hex(&fs::read(&save).unwrap()), sha256_hex(&original));
}
