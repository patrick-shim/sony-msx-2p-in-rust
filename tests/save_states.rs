//! Whole-machine continuation, including in-flight peripherals, without assets.
use sony_msx::{
    audio::capture::CaptureConfig,
    bus::Bus,
    devices::{cartridge::MapperKind, fdc::controller::Phase},
    machine::{BiosImages, Machine},
};
#[path = "support/dmk.rs"]
mod dmk;

fn machine() -> Machine {
    let mut bios = vec![0; 32768];
    bios[..7].copy_from_slice(&[0x3c, 0x32, 0, 0xc1, 0xc3, 0, 0]);
    let mut vm = Machine::new(BiosImages {
        bios,
        extension: vec![0; 16384],
        disk: vec![0; 16384],
        kanji_driver: vec![0; 32768],
        music: vec![0; 16384],
        kanji_font: vec![0; 262144],
        firmware: vec![0; 1048576],
    })
    .unwrap();
    vm.bus.slots.primary = 0xc0;
    vm.bus
        .load_cartridge(1, MapperKind::SccI128, vec![0xff; 131072])
        .unwrap();
    vm.bus
        .load_cartridge(2, MapperKind::FmPac, vec![0; 65536])
        .unwrap();
    vm
}
fn reg(vm: &mut Machine, index: u8, value: u8) {
    vm.bus.output(0x99, value);
    vm.bus.output(0x99, 0x80 | index);
}
fn until(vm: &mut Machine, cycle: u64) {
    while vm.cycles() < cycle {
        vm.step();
    }
}
fn roundtrip(vm: &Machine) -> Machine {
    let bytes = vm.save_state().unwrap();
    let other = vm.restored_state(&bytes).unwrap();
    assert_eq!(
        other.save_state().unwrap(),
        bytes,
        "all execution state survives an immediate round trip"
    );
    other
}

#[test]
fn restores_partial_raster_command_audio_and_ram_then_continues_identically() {
    let mut a = machine();
    for (register, value) in [(0, 6), (1, 0x40), (8, 2), (17, 32)] {
        reg(&mut a, register, value);
    }
    for value in [0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0xa5, 0, 0xc0] {
        a.bus.output(0x9b, value);
    }
    for (r, v) in [(0, 7), (1, 0), (7, 0x3e), (8, 15), (11, 19), (13, 10)] {
        a.bus.output(0xa0, r);
        a.bus.output(0xa1, v);
    }
    a.bus
        .peripherals
        .cassette_mut()
        .load(vec![true, false, true], 1000, 0)
        .unwrap();
    a.bus.output(0xab, 0x80);
    a.bus.output(0xaa, 0x20);
    until(&mut a, 20_017);
    // Force an immediate palette update after part of an active row: the
    // already rendered span, not just end-of-frame pixels, must survive.
    reg(&mut a, 16, 2);
    a.bus.output(0x9a, 0x17);
    a.bus.output(0x9a, 3);
    assert_ne!(a.bus.vdp.command_snapshot().status & 1, 0);
    let mut b = roundtrip(&a);
    for vm in [&mut a, &mut b] {
        vm.bus
            .audio
            .configure_capture(Some(CaptureConfig {
                start_cycle: vm.cycles(),
                max_samples: 10000,
                ..Default::default()
            }))
            .unwrap();
    }
    for _ in 0..30_000 {
        assert_eq!(a.step(), b.step());
    }
    assert_eq!(a.save_state().unwrap(), b.save_state().unwrap());
    assert_eq!(
        a.bus.audio.capture().unwrap().samples(),
        b.bus.audio.capture().unwrap().samples()
    );
}

#[test]
fn resumes_mid_sector_read_at_exact_byte_and_drq_deadline() {
    let mut a = machine();
    let mut raw = vec![0; 737280];
    for (i, b) in raw[..512].iter_mut().enumerate() {
        *b = (i as u8).wrapping_mul(7);
    }
    a.bus
        .fdc
        .insert(sony_msx::disk::DiskImage::from_bytes(raw).unwrap(), true, 0)
        .unwrap();
    a.bus.fdc.write(5, 0x80, 0);
    a.bus.fdc.write(1, 0, 0);
    a.bus.fdc.write(0, 0x80, 0);
    for _ in 0..37 {
        while !a.bus.fdc.snapshot().drq {
            let deadline = a.bus.fdc.snapshot().deadline.unwrap();
            until(&mut a, deadline);
        }
        let now = a.cycles();
        a.bus.fdc.read(3, now);
    }
    assert_eq!(a.bus.fdc.snapshot().phase, Phase::Read);
    let mut b = roundtrip(&a);
    let mut stream = Vec::new();
    for _ in 0..2000 {
        assert_eq!(a.bus.fdc.snapshot(), b.bus.fdc.snapshot());
        if !a.bus.fdc.snapshot().busy {
            break;
        }
        if a.bus.fdc.snapshot().drq {
            let x = a.bus.fdc.read(3, a.cycles());
            let y = b.bus.fdc.read(3, b.cycles());
            assert_eq!(x, y);
            stream.push(x);
        }
        let deadline = a.bus.fdc.snapshot().deadline.unwrap();
        until(&mut a, deadline);
        until(&mut b, deadline);
    }
    assert_eq!(stream.len(), 475);
    assert!(!a.bus.fdc.snapshot().busy);
    assert!(a.bus.fdc.drive().write_protected());
    assert_eq!(a.save_state().unwrap(), b.save_state().unwrap());
}

#[test]
fn preserves_prefix_continuation_halt_irq_and_wait_state() {
    let mut a = machine();
    a.bus.unload_cartridge(1).unwrap();
    a.bus
        .load_cartridge(1, MapperKind::Mirrored, vec![0xdd; 65536])
        .unwrap();
    a.bus.slots.primary = 0x55;
    a.step();
    assert!(a.cpu.instruction_pending());
    let mut b = roundtrip(&a);
    a.bus.slots.primary = 0xff;
    b.bus.slots.primary = 0xff;
    a.bus.ram.write(a.cpu.regs.pc, 0x76);
    b.bus.ram.write(b.cpu.regs.pc, 0x76);
    assert_eq!(a.step(), b.step());
    assert!(a.cpu.halted);
    a.cpu.iff1 = true;
    a.cpu.iff2 = true;
    a.cpu.im = 1;
    a.cpu.request_nmi();
    let mut b = roundtrip(&a);
    assert_eq!(a.step(), b.step());
    assert_eq!(a.save_state().unwrap(), b.save_state().unwrap());
}

#[test]
fn rejects_corrupt_wrong_version_and_rom_mismatch_without_mutating_live_state() {
    let mut vm = machine();
    until(&mut vm, 1000);
    let original = vm.save_state().unwrap();
    for bytes in [
        original[..original.len() - 1].to_vec(),
        {
            let mut b = original.clone();
            b[12] = 99;
            b
        },
        {
            let mut b = original.clone();
            let last = b.len() - 1;
            b[last] ^= 1;
            b
        },
    ] {
        assert!(vm.restore_state(&bytes).is_err());
        assert_eq!(vm.save_state().unwrap(), original);
    }
    let mut wrong = machine();
    wrong.bus.unload_cartridge(1).unwrap();
    wrong
        .bus
        .load_cartridge(1, MapperKind::SccI128, vec![0x21; 131072])
        .unwrap();
    let before = wrong.save_state().unwrap();
    assert!(wrong.restore_state(&original).is_err());
    assert_eq!(wrong.save_state().unwrap(), before);
    // A valid checksum alone is insufficient: ranges must be checked before
    // invalid hardware state can replace the running machine.
    let mut malformed = machine();
    malformed.cpu.im = 3;
    let invalid = malformed.save_state().unwrap();
    assert!(vm.restore_state(&invalid).is_err());
    assert_eq!(vm.save_state().unwrap(), original);
}

#[test]
fn pending_disk_write_latch_and_partial_sector_survive_without_restarting_the_command() {
    let mut a = machine();
    a.bus
        .fdc
        .insert(
            sony_msx::disk::DiskImage::from_bytes(vec![0; 737280]).unwrap(),
            false,
            0,
        )
        .unwrap();
    a.bus.fdc.write(5, 0x80, 0);
    a.bus.fdc.write(1, 0, 0);
    a.bus.fdc.write(0, 0xa0, 0);
    let value = |index: usize| (index as u8).wrapping_mul(11) ^ 0xa7;
    let mut sent = 0;
    while sent < 123 {
        if a.bus.fdc.snapshot().drq {
            a.bus.fdc.write(3, value(sent), a.cycles());
            sent += 1;
        } else {
            let next = a.bus.fdc.snapshot().deadline.unwrap();
            until(&mut a, next);
        }
    }
    assert_eq!(a.bus.fdc.snapshot().phase, Phase::Write);
    assert!(a.bus.fdc.image().unwrap().is_dirty());
    let mut b = roundtrip(&a);
    for _ in 0..2000 {
        assert_eq!(a.bus.fdc.snapshot(), b.bus.fdc.snapshot());
        if !a.bus.fdc.snapshot().busy {
            break;
        }
        if a.bus.fdc.snapshot().drq {
            a.bus.fdc.write(3, value(sent), a.cycles());
            b.bus.fdc.write(3, value(sent), b.cycles());
            sent += 1;
        }
        let next = a.bus.fdc.snapshot().deadline.unwrap();
        until(&mut a, next);
        until(&mut b, next);
    }
    assert_eq!(sent, 512);
    assert!(!a.bus.fdc.snapshot().busy);
    assert_eq!(
        &a.bus.fdc.image().unwrap().bytes()[..512],
        &(0..512).map(value).collect::<Vec<_>>()
    );
    assert_eq!(a.save_state().unwrap(), b.save_state().unwrap());
}

#[test]
fn duplicate_dmk_id_selection_and_bad_crc_record_remain_the_same_after_restore() {
    let mut a = machine();
    a.bus
        .fdc
        .insert(
            sony_msx::disk::DiskImage::from_dmk(dmk::protected_track()).unwrap(),
            true,
            0,
        )
        .unwrap();
    a.bus.fdc.write(5, 0x80, 0);
    a.bus.fdc.write(1, 0, 0);
    for command in 0..2 {
        a.bus.fdc.write(0, 0x80, a.cycles());
        let wanted = if command == 0 { 128 } else { 37 };
        let mut read = 0;
        while read < wanted {
            if a.bus.fdc.snapshot().drq {
                assert_eq!(
                    a.bus.fdc.read(3, a.cycles()),
                    if command == 0 { 0x11 } else { 0x22 }
                );
                read += 1;
            } else {
                let next = a.bus.fdc.snapshot().deadline.unwrap();
                until(&mut a, next);
            }
        }
        if command == 0 {
            while a.bus.fdc.snapshot().busy {
                let next = a.bus.fdc.snapshot().deadline.unwrap();
                until(&mut a, next);
            }
        }
    }
    let mut b = roundtrip(&a);
    let mut remaining = Vec::new();
    for _ in 0..1000 {
        if !a.bus.fdc.snapshot().busy {
            break;
        }
        if a.bus.fdc.snapshot().drq {
            let byte = a.bus.fdc.read(3, a.cycles());
            assert_eq!(byte, b.bus.fdc.read(3, b.cycles()));
            remaining.push(byte);
        }
        let next = a.bus.fdc.snapshot().deadline.unwrap();
        until(&mut a, next);
        until(&mut b, next);
    }
    assert_eq!(remaining, vec![0x22; 219]);
    assert_eq!(a.bus.fdc.peek(0, a.cycles()) & 0x28, 0x28);
    assert!(b.bus.fdc.image().unwrap().is_dmk());
    assert_eq!(a.save_state().unwrap(), b.save_state().unwrap());
}

#[test]
fn tape_cursor_and_stopped_recording_end_survive_further_guest_time() {
    let mut a = machine();
    a.bus
        .peripherals
        .cassette_mut()
        .load(vec![true, false, true], 1000, 0)
        .unwrap();
    a.bus
        .peripherals
        .cassette_mut()
        .set_capture(Some(1024))
        .unwrap();
    a.bus.output(0xab, 0x80);
    a.bus.output(0xaa, 0x20);
    until(&mut a, 500);
    a.bus.output(0xaa, 0);
    until(&mut a, 1500);
    a.bus.peripherals.cassette_mut().stop_capture();
    let recorded = a
        .bus
        .peripherals
        .cassette()
        .recorded_image(a.cycles())
        .unwrap()
        .state_bytes();
    let mut b = roundtrip(&a);
    for _ in 0..5000 {
        assert_eq!(a.step(), b.step());
        assert_eq!(
            a.bus.peripherals.cassette().input_high(),
            b.bus.peripherals.cassette().input_high()
        );
    }
    assert_eq!(
        b.bus
            .peripherals
            .cassette()
            .recorded_image(b.cycles())
            .unwrap()
            .state_bytes(),
        recorded
    );
    assert_eq!(a.save_state().unwrap(), b.save_state().unwrap());
}

#[test]
fn every_implemented_board_preserves_mutable_banking_sram_and_sound_ram() {
    for kind in MapperKind::ALL {
        let size = [8192, 16384, 32768, 49152, 65536, 131072, 262144, 393216]
            .into_iter()
            .find(|size| kind.validate_size(*size).is_ok())
            .unwrap();
        let mut a = machine();
        a.bus.unload_cartridge(1).unwrap();
        a.bus.load_cartridge(1, kind, vec![0x2b; size]).unwrap();
        a.bus.slots.primary = 0xd4;
        for (address, value) in [
            (0x5000, 3),
            (0x6000, 0x80),
            (0x6800, 0x81),
            (0x7000, 0x80),
            (0x7800, 5),
            (0x9000, 0x3f),
            (0xb000, 0x80),
            (0xbffe, 0x20),
            (0x5ffe, 0x4d),
            (0x5fff, 0x69),
            (0x4000, 0x93),
        ] {
            a.bus.write(address, value);
        }
        let mut b = roundtrip(&a);
        for _ in 0..100 {
            assert_eq!(a.step(), b.step(), "{kind}");
        }
        assert_eq!(a.save_state().unwrap(), b.save_state().unwrap(), "{kind}");
    }
}

#[test]
fn queued_cpu_vram_write_and_read_ahead_continue_at_the_same_slots() {
    let mut a = machine();
    a.bus.vdp.debug_load_vram(0, &[0x11, 0x22]).unwrap();
    a.bus.output(0x99, 0);
    a.bus.output(0x99, 0x40);
    a.bus.output(0x98, 0xa5);
    assert_eq!(a.bus.vdp.vram()[0], 0x11);
    let mut b = roundtrip(&a);
    for _ in 0..20 {
        assert_eq!(a.step(), b.step());
    }
    assert_eq!(a.bus.vdp.vram()[0], 0xa5);
    assert_eq!(a.save_state().unwrap(), b.save_state().unwrap());
    a.bus.output(0x99, 0);
    a.bus.output(0x99, 0);
    let mut b = roundtrip(&a);
    for _ in 0..20 {
        assert_eq!(a.step(), b.step());
    }
    assert_eq!(a.bus.input(0x98), 0xa5);
    assert_eq!(b.bus.input(0x98), 0xa5);
    assert_eq!(a.save_state().unwrap(), b.save_state().unwrap());
}

#[test]
fn pending_read_result_between_vram_slot_and_buffer_latch_survives_hardware_wait() {
    let mut a = machine();
    a.bus.vdp.debug_load_vram(0, &[0x71]).unwrap();
    a.bus.peripherals.pause_mut().press_button();
    a.bus.output(0x99, 0);
    a.bus.output(0x99, 0);
    for _ in 0..3 {
        assert_eq!(a.step(), 1);
    }
    assert_eq!(a.cycles(), 3);
    let mut b = roundtrip(&a);
    assert_eq!(a.step(), 1);
    assert_eq!(b.step(), 1);
    assert_eq!(a.bus.input(0x98), 0x71);
    assert_eq!(b.bus.input(0x98), 0x71);
    assert_eq!(a.save_state().unwrap(), b.save_state().unwrap());
}
