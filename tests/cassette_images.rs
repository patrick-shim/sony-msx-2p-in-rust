//! Genuine BIOS tape decoding through PSG input/PPI motor pins, with no loader
//! interception and no file output. These tests require the local Sony ROMs.
use msx_cassette_image::{Baud, CAS_MARKER, TapeImage};
use sony_msx::{
    bus::Bus,
    devices::vdp::CYCLES_PER_FRAME,
    input,
    machine::{BiosImages, Machine},
};
use std::path::Path;

fn run(vm: &mut Machine, frames: u64) {
    let end = vm.cycles() + frames * CYCLES_PER_FRAME;
    while vm.cycles() < end {
        vm.step();
    }
}
fn boot() -> Machine {
    let images = BiosImages::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("local/bios"))
        .expect("import the read-only Sony BIOS assets first");
    let mut vm = Machine::new(images).unwrap();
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
    panic!("BASIC did not boot: {}", vm.bus.vdp.text_screen());
}
fn type_text(vm: &mut Machine, text: &str) {
    for key in input::encode(text).unwrap() {
        key.set(&mut vm.bus.keyboard, true);
        run(vm, 3);
        key.set(&mut vm.bus.keyboard, false);
        run(vm, 3);
    }
}
fn binary_cas() -> Vec<u8> {
    let mut cas = CAS_MARKER.to_vec();
    cas.extend_from_slice(&[0xd0; 10]);
    cas.extend_from_slice(b"PROBE ");
    cas.extend_from_slice(&CAS_MARKER);
    cas.extend_from_slice(&[0x00, 0xc1, 0x07, 0xc1, 0x00, 0xc1]);
    cas.extend_from_slice(&[0x31, 0x7f, 0x80, 0xff, 0x00, 0x55, 0xaa, 0xc9]);
    cas
}

fn load_binary(image: TapeImage) {
    let mut vm = boot();
    let now = vm.cycles();
    vm.bus.peripherals.cassette_mut().load_image(image, now);
    type_text(&mut vm, "BLOAD\"CAS:\"");
    for _ in 0..1800 {
        run(&mut vm, 1);
        if vm.bus.read(0xc107) == 0xc9 && !vm.bus.peripherals.cassette().motor_on() {
            break;
        }
    }
    let actual: Vec<_> = (0xc100..0xc108)
        .map(|address| vm.bus.read(address))
        .collect();
    assert_eq!(
        actual,
        [0x31, 0x7f, 0x80, 0xff, 0x00, 0x55, 0xaa, 0xc9],
        "{}; PC={:04x}; tape={:?}",
        vm.bus.vdp.text_screen(),
        vm.cpu.regs.pc,
        vm.bus.peripherals.cassette().snapshot()
    );
}

#[test]
fn sony_bios_decodes_cas_at_both_standard_bauds() {
    for baud in [Baud::B1200, Baud::B2400] {
        load_binary(TapeImage::from_cas(&binary_cas(), baud).unwrap());
    }
}
#[test]
fn sony_bios_decodes_real_pcm_waveform_from_wav() {
    let image = TapeImage::from_cas(&binary_cas(), Baud::B1200).unwrap();
    let wav = image.to_wav(44100).unwrap();
    load_binary(TapeImage::from_wav(&wav).unwrap());
}

#[test]
fn guest_csave_recording_reloads_in_a_fresh_sony_machine_through_wav() {
    let mut vm = boot();
    type_text(&mut vm, "10 PRINT 2468");
    vm.bus
        .peripherals
        .cassette_mut()
        .set_capture(Some(200000))
        .unwrap();
    type_text(&mut vm, "CSAVE\"PROBE\"");
    let mut began = false;
    for _ in 0..1800 {
        run(&mut vm, 1);
        began |= vm.bus.peripherals.cassette().motor_on();
        if began && !vm.bus.peripherals.cassette().motor_on() {
            break;
        }
    }
    let tape = vm.bus.peripherals.cassette();
    assert!(began && !tape.motor_on() && tape.dropped() == 0);
    let levels: Vec<_> = tape
        .samples()
        .windows(2)
        .filter_map(|pair| {
            let duration = pair[1].cycle - pair[0].cycle;
            (pair[0].motor_on && duration != 0).then_some((pair[0].output_high, duration))
        })
        .collect();
    let recording = TapeImage::from_levels(levels).unwrap();
    assert!(recording.spans().len() > 10000);
    let wav = recording.to_wav(48000).unwrap();
    let mut fresh = boot();
    let now = fresh.cycles();
    fresh
        .bus
        .peripherals
        .cassette_mut()
        .load_image(TapeImage::from_wav(&wav).unwrap(), now);
    type_text(&mut fresh, "CLOAD");
    for _ in 0..1800 {
        run(&mut fresh, 1);
        if fresh.bus.peripherals.cassette().position_cycles() > 0
            && !fresh.bus.peripherals.cassette().motor_on()
        {
            break;
        }
    }
    type_text(&mut fresh, "RUN");
    run(&mut fresh, 60);
    assert!(
        fresh
            .bus
            .vdp
            .text_screen()
            .lines()
            .any(|line| line.trim() == "2468"),
        "{}",
        fresh.bus.vdp.text_screen()
    );
}

#[test]
fn stopped_recording_does_not_grow_when_the_guest_keeps_running() {
    let mut tape = sony_msx::peripherals::Cassette::default();
    tape.set_capture(Some(100)).unwrap();
    tape.set_lines(true, false, 10);
    tape.set_lines(true, true, 100);
    tape.advance_to(200);
    tape.stop_capture();
    let before = tape.recorded_image(200).unwrap();
    tape.advance_to(10000);
    assert_eq!(tape.recorded_image(10000).unwrap(), before);
    assert_eq!(before.duration_cycles(), 190);
}
