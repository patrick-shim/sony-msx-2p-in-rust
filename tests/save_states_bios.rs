//! Real Sony BIOS and FM-PAC continuation; no game, save, or ROM file is written.
use sony_msx::{
    audio::capture::CaptureConfig,
    devices::{cartridge::MapperKind, vdp::CYCLES_PER_FRAME},
    input,
    machine::{BiosImages, Machine},
};
use std::{fs, path::Path};
fn cycles(vm: &mut Machine, count: u64) {
    let end = vm.cycles() + count;
    while vm.cycles() < end {
        vm.step();
    }
}
#[test]
fn genuine_firmware_basic_music_and_video_continue_after_whole_machine_restore() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let bios = root.join("local/bios");
    let fm_path = root.join("roms/fmpac/fmpac.rom");
    let fm = fs::read(&fm_path)
        .expect("import the genuine FM-PAC startup asset before real BIOS state acceptance");
    let fm_hash = sony_msx::diagnostics::digest::sha256(&fm);
    let images = BiosImages::load(&bios)
        .expect("import the genuine Sony BIOS assets before real BIOS state acceptance");
    let mut vm = Machine::new(images).unwrap();
    vm.bus.load_cartridge(2, MapperKind::FmPac, fm).unwrap();
    for _ in 0..1800 {
        cycles(&mut vm, CYCLES_PER_FRAME);
        let text = vm.bus.vdp.text_screen();
        if text.contains("BASIC") && text.lines().any(|s| s.trim() == "Ok") {
            break;
        }
    }
    assert!(vm.bus.vdp.text_screen().contains("MSX BASIC version 3.0"));
    for key in input::encode("PLAY\"T60O4L2CDEFG\"").unwrap() {
        key.set(&mut vm.bus.keyboard, true);
        cycles(&mut vm, 3 * CYCLES_PER_FRAME);
        key.set(&mut vm.bus.keyboard, false);
        cycles(&mut vm, 3 * CYCLES_PER_FRAME);
    }
    cycles(&mut vm, 12 * CYCLES_PER_FRAME);
    assert_ne!(
        vm.bus.audio.psg().registers()[8] & 31,
        0,
        "real BIOS music must be active at the checkpoint"
    );
    let checkpoint = vm.save_state().unwrap();
    let mut restored = vm.restored_state(&checkpoint).unwrap();
    assert_eq!(checkpoint, restored.save_state().unwrap());
    for machine in [&mut vm, &mut restored] {
        machine
            .bus
            .audio
            .configure_capture(Some(CaptureConfig {
                start_cycle: machine.cycles(),
                max_samples: 100000,
                ..Default::default()
            }))
            .unwrap();
    }
    let end = vm.cycles() + 60 * CYCLES_PER_FRAME;
    while vm.cycles() < end {
        assert_eq!(vm.step(), restored.step());
    }
    assert_eq!(vm.save_state().unwrap(), restored.save_state().unwrap());
    let a = vm.bus.audio.capture().unwrap().samples();
    let b = restored.bus.audio.capture().unwrap().samples();
    assert!(a.iter().any(|sample| *sample != 0));
    assert_eq!(a, b);
    assert_eq!(
        vm.bus.vdp.completed_frame(),
        restored.bus.vdp.completed_frame()
    );
    assert_eq!(
        sony_msx::diagnostics::digest::sha256(&fs::read(fm_path).unwrap()),
        fm_hash
    );
}
