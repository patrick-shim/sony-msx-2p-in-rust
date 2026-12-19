//! Integration through Sony's public register window and an executing Z80.
use msx_disk_image::{DiskImage, MSX_720K};
use sony_msx::{
    devices::fdc::{
        Fdc,
        controller::{Phase, SEARCH_REVOLUTIONS},
        drive::REVOLUTION_CYCLES,
    },
    machine::{BiosImages, Machine},
};

fn mounted(write_protected: bool) -> Fdc {
    let mut bytes = vec![0; MSX_720K.byte_len()];
    for (i, byte) in bytes[..512].iter_mut().enumerate() {
        *byte = i as u8;
    }
    let mut fdc = Fdc::default();
    fdc.insert(DiskImage::from_bytes(bytes).unwrap(), write_protected, 0)
        .unwrap();
    fdc.write(5, 0x80, 0);
    fdc.write(1, 0, 0);
    fdc
}
fn next(fdc: &mut Fdc, now: &mut u64) {
    *now = fdc.snapshot().deadline.expect("busy controller deadline");
    fdc.advance(*now);
}

#[test]
fn sony_active_low_polling_delivers_a_sector_and_status_read_acknowledges_normal_irq() {
    let mut fdc = mounted(true);
    let mut now = 0;
    fdc.write(0, 0x80, now);
    let mut data = Vec::new();
    for _ in 0..2000 {
        let lines = fdc.read(7, now);
        if lines & 0x80 == 0 {
            data.push(fdc.read(3, now));
        }
        if lines & 0x40 == 0 {
            break;
        }
        next(&mut fdc, &mut now);
    }
    assert_eq!(data, (0..512).map(|i| i as u8).collect::<Vec<_>>());
    assert_eq!(fdc.read(7, now) & 0x40, 0);
    assert_eq!(fdc.read(0, now) & 0x1d, 0);
    assert_eq!(fdc.read(7, now), 255);
    assert_eq!(fdc.snapshot().bytes_read, 512);
}

#[test]
fn missed_first_write_drq_aborts_without_dirtying_the_inserted_image() {
    let mut fdc = mounted(false);
    let original = fdc.image().unwrap().bytes().to_vec();
    let mut now = 0;
    fdc.write(0, 0xa0, now);
    next(&mut fdc, &mut now);
    next(&mut fdc, &mut now);
    assert_eq!(fdc.snapshot().phase, Phase::WriteFirstCheck);
    assert_eq!(fdc.read(7, now) & 0x80, 0);
    next(&mut fdc, &mut now);
    assert!(!fdc.snapshot().busy);
    assert_eq!(fdc.read(0, now) & 4, 4);
    assert_eq!(fdc.image().unwrap().bytes(), original);
    assert!(!fdc.image().unwrap().is_dirty());
}

#[test]
fn writing_and_late_side_latch_changes_do_not_redirect_a_sector() {
    let mut fdc = mounted(false);
    let mut now = 0;
    fdc.write(0, 0xa0, now);
    let mut sent = 0;
    for _ in 0..2000 {
        if fdc.read(7, now) & 0x80 == 0 {
            fdc.write(3, (sent as u8).wrapping_mul(7), now);
            sent += 1;
            if sent == 1 {
                fdc.write(4, 1, now);
            }
        }
        if !fdc.snapshot().busy {
            break;
        }
        next(&mut fdc, &mut now);
    }
    assert_eq!(sent, 512);
    assert_eq!(fdc.read(0, now) & 0x5c, 0);
    assert_eq!(
        fdc.image().unwrap().read_sector(0, 0, 1).unwrap(),
        (0..512)
            .map(|i| (i as u8).wrapping_mul(7))
            .collect::<Vec<_>>()
    );
    assert!(
        fdc.image()
            .unwrap()
            .read_sector(0, 1, 1)
            .unwrap()
            .iter()
            .all(|b| *b == 0)
    );
    assert!(
        fdc.eject(now).is_err(),
        "dirty images must not be silently discarded"
    );
}

#[test]
fn multi_sector_missing_id_waits_five_revolutions_and_force_can_cancel_it() {
    let mut fdc = mounted(false);
    fdc.write(2, 10, 0);
    fdc.write(0, 0x90, 0);
    fdc.advance(SEARCH_REVOLUTIONS * REVOLUTION_CYCLES - 1);
    assert!(fdc.snapshot().busy);
    fdc.write(0, 0xd0, SEARCH_REVOLUTIONS * REVOLUTION_CYCLES - 1);
    assert!(!fdc.snapshot().busy);
    assert_eq!(fdc.read(7, SEARCH_REVOLUTIONS * REVOLUTION_CYCLES), 255);
    fdc.write(0, 0xd8, SEARCH_REVOLUTIONS * REVOLUTION_CYCLES);
    fdc.read(0, SEARCH_REVOLUTIONS * REVOLUTION_CYCLES);
    assert!(fdc.snapshot().intrq);
    fdc.write(0, 0xd0, SEARCH_REVOLUTIONS * REVOLUTION_CYCLES);
    assert!(!fdc.snapshot().intrq);
}

fn out(program: &mut Vec<u8>, port: u8, value: u8) {
    program.extend([0x3e, value, 0xd3, port]);
}
fn store(program: &mut Vec<u8>, address: u16, value: u8) {
    program.extend([0x3e, value, 0x32, address as u8, (address >> 8) as u8]);
}

#[test]
fn real_z80_uses_the_slot_mapped_sony_window_to_copy_512_bytes_into_mapper_ram() {
    let mut program = Vec::new();
    out(&mut program, 0xa8, 0xcc);
    store(&mut program, 0xffff, 8);
    program.extend([0x31, 0xf0, 0xff]);
    store(&mut program, 0x7ffd, 0x80);
    store(&mut program, 0x7ff9, 0);
    store(&mut program, 0x7ffa, 1);
    store(&mut program, 0x7ff8, 0x80);
    program.extend([0x21, 0x00, 0xc0, 0x11, 0x00, 0x02]);
    let loop_pc = program.len() as u16;
    program.extend([0x3a, 0xff, 0x7f, 0xe6, 0x80, 0x20, 0xf9]); // Wait for active-low DRQ.
    program.extend([
        0x3a,
        0xfb,
        0x7f,
        0x77,
        0x23,
        0x1b,
        0x7a,
        0xb3,
        0xc2,
        loop_pc as u8,
        (loop_pc >> 8) as u8,
    ]);
    program.extend([0x3a, 0xff, 0x7f, 0xe6, 0x40, 0x20, 0xf9]); // Wait for INTRQ after CRC.
    program.extend([0x3a, 0xf8, 0x7f, 0x32, 0x00, 0xc2, 0x76]);
    let mut bios = vec![0; 32768];
    bios[..program.len()].copy_from_slice(&program);
    let images = BiosImages {
        bios,
        extension: vec![255; 16384],
        disk: vec![255; 16384],
        kanji_driver: vec![255; 32768],
        music: vec![255; 16384],
        kanji_font: vec![255; 262144],
        firmware: vec![255; 1048576],
    };
    let mut machine = Machine::new(images).unwrap();
    let mut bytes = vec![0; MSX_720K.byte_len()];
    for (i, byte) in bytes[..512].iter_mut().enumerate() {
        *byte = (i as u8).wrapping_mul(3);
    }
    machine
        .bus
        .fdc
        .insert(DiskImage::from_bytes(bytes).unwrap(), true, 0)
        .unwrap();
    for _ in 0..100_000 {
        machine.step();
        if machine.cpu.halted {
            break;
        }
    }
    assert!(
        machine.cpu.halted,
        "Z80 polling stalled at {:04x}: {:?}",
        machine.cpu.regs.pc,
        machine.bus.fdc.snapshot()
    );
    assert_eq!(
        (0xc000..0xc200)
            .map(|a| machine.bus.read_memory(a))
            .collect::<Vec<_>>(),
        (0..512)
            .map(|i| (i as u8).wrapping_mul(3))
            .collect::<Vec<_>>()
    );
    assert_eq!(machine.bus.read_memory(0xc200) & 0x1d, 0);
    assert_eq!(machine.bus.fdc.snapshot().bytes_read, 512);
}
