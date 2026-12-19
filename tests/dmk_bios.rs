//! Real Sony disk BIOS and host persistence with a DMK container throughout.
use msx_disk_image::DiskImage;
use msx_disk_storage::{DiskFile, WritePolicy};
use sony_msx::{
    devices::vdp::CYCLES_PER_FRAME,
    input,
    machine::{BiosImages, Machine},
};
use std::path::Path;
#[path = "support/temp_workspace.rs"]
mod scratch;
fn run(vm: &mut Machine, frames: u64) {
    let end = vm.cycles() + frames * CYCLES_PER_FRAME;
    while vm.cycles() < end {
        vm.step();
    }
}
fn boot(image: DiskImage) -> Machine {
    let bios = BiosImages::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("local/bios")).unwrap();
    let mut vm = Machine::new(bios).unwrap();
    vm.bus.fdc.insert(image, false, 0).unwrap();
    for _ in 0..1800 {
        run(&mut vm, 1);
        if vm
            .bus
            .vdp
            .text_screen()
            .lines()
            .any(|line| line.trim() == "Ok")
        {
            return vm;
        }
    }
    panic!(
        "DMK BIOS boot failed: {} {:?}",
        vm.bus.vdp.text_screen(),
        vm.bus.fdc.snapshot()
    );
}
fn type_command(vm: &mut Machine, text: &str) {
    for key in input::encode(text).unwrap() {
        key.set(&mut vm.bus.keyboard, true);
        run(vm, 3);
        key.set(&mut vm.bus.keyboard, false);
        run(vm, 3);
        if key.is_enter() {
            run(vm, 600);
        }
    }
}
#[test]
fn sony_disk_basic_saves_dmk_flushes_reopens_and_loads_in_fresh_machine() {
    let scratch = scratch::TempWorkspace::new("dmk-real-bios");
    let policy = WritePolicy::new(scratch.path()).unwrap();
    let path = scratch.join("local/disks/roundtrip.dmk");
    let container = DiskImage::formatted_720k().to_dmk_bytes(false).unwrap();
    policy.create_bytes(&path, &container).unwrap();
    let (mut file, image) = DiskFile::open(&path, true, &policy).unwrap();
    let mut vm = boot(image);
    type_command(&mut vm, "10 PRINT 97531\nSAVE\"ROUND.BAS\",A");
    assert!(
        !vm.bus.vdp.text_screen().to_lowercase().contains("error"),
        "{}",
        vm.bus.vdp.text_screen()
    );
    assert!(vm.bus.fdc.snapshot().sectors_written >= 5);
    assert!(vm.bus.fdc.image().unwrap().is_dmk());
    file.flush(vm.bus.fdc.image_mut().unwrap()).unwrap();
    let (_, reopened) = DiskFile::open(&path, false, &policy).unwrap();
    assert!(reopened.is_dmk());
    assert_ne!(reopened.bytes(), container);
    let mut fresh = boot(reopened);
    type_command(&mut fresh, "LOAD\"ROUND.BAS\"\nRUN");
    assert!(
        fresh
            .bus
            .vdp
            .text_screen()
            .lines()
            .any(|line| line.trim() == "97531"),
        "{}",
        fresh.bus.vdp.text_screen()
    );
    assert!(fresh.bus.fdc.snapshot().bytes_read >= 512);
}
