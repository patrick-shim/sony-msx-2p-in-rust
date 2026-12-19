//! End-to-end command protocol tests use public VDP ports and an actual Z80
//! program on the Sony machine bus. No private command-engine calls are used.
use sony_msx::{
    devices::vdp::Vdp,
    machine::{BiosImages, Machine},
};

const CE: u8 = 1;
const BD: u8 = 0x10;
const TR: u8 = 0x80;

fn register(vdp: &mut Vdp, index: u8, value: u8) {
    vdp.write(0x99, value);
    vdp.write(0x99, 0x80 | index);
}
fn status(vdp: &mut Vdp, index: u8) -> u8 {
    register(vdp, 15, index);
    vdp.read(0x99)
}
fn mode(vdp: &mut Vdp, screen: u8) {
    register(
        vdp,
        0,
        match screen {
            5 => 6,
            6 => 8,
            7 => 10,
            8 => 14,
            _ => 0,
        },
    );
}
fn parameters(coordinates: [u16; 6], color: u8, arg: u8, command: u8) -> [u8; 15] {
    let mut values = [0; 15];
    for (chunk, value) in values[..12]
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip(coordinates)
    {
        chunk.copy_from_slice(&value.to_le_bytes());
    }
    values[12..].copy_from_slice(&[color, arg, command]);
    values
}
fn issue(vdp: &mut Vdp, values: [u8; 15]) {
    register(vdp, 17, 32);
    for value in values {
        vdp.write(0x9b, value);
    }
}
fn pointer(vdp: &mut Vdp, address: u32, write: bool) {
    register(vdp, 14, (address >> 14) as u8);
    vdp.write(0x99, address as u8);
    vdp.write(
        0x99,
        ((address >> 8) as u8 & 0x3f) | if write { 0x40 } else { 0 },
    );
}
fn write_byte(vdp: &mut Vdp, address: u32, value: u8) {
    pointer(vdp, address, true);
    vdp.write(0x98, value);
    vdp.advance(20); // Covers the measured text-mode 100+16+data clock gap.
}
fn read_byte(vdp: &mut Vdp, address: u32) -> u8 {
    pointer(vdp, address, false);
    vdp.advance(20);
    let value = vdp.read(0x98);
    vdp.advance(20);
    value
}

#[test]
fn indirect_register_stream_masks_command_coordinates_before_forwarding() {
    let mut vdp = Vdp::default();
    mode(&mut vdp, 8);
    issue(
        &mut vdp,
        parameters([0xffff, 0xffff, 0xfe01, 0xfc02, 1, 1], 0xab, 0, 0x50),
    );
    assert_eq!(vdp.registers()[33], 1);
    assert_eq!(vdp.registers()[35], 3);
    assert_eq!(vdp.registers()[37], 0);
    assert_eq!(vdp.registers()[39], 0);
    assert_eq!(vdp.command_snapshot().destination_x, 1);
    assert_eq!(vdp.command_snapshot().destination_y, 2);
    assert_eq!(status(&mut vdp, 2) & CE, CE);
    assert_eq!(vdp.vram()[65536 + 256], 0);
    vdp.advance(15);
    assert_eq!(vdp.vram()[65536 + 256], 0);
    vdp.advance(1);
    assert_eq!(vdp.vram()[65536 + 256], 0xab);
    assert_eq!(status(&mut vdp, 2) & CE, 0);
    assert_eq!(vdp.registers()[17] & 63, 47);
}

#[test]
fn public_ports_interoperate_with_command_planar_banks_in_every_bitmap_mode() {
    for (screen, x, y, logical_address, physical_address, packed, color) in [
        (5, 1, 256, 32768, 32768, 0x0b, 11),
        (6, 3, 256, 32768, 32768, 3, 3),
        (7, 2, 256, 65537, 98304, 0xb0, 11),
        (8, 1, 256, 65537, 98304, 0xab, 0xab),
    ] {
        let mut vdp = Vdp::default();
        mode(&mut vdp, screen);
        issue(&mut vdp, parameters([0, 0, x, y, 1, 1], color, 0, 0x50));
        vdp.advance(20);
        assert_eq!(vdp.vram()[physical_address], packed, "screen {screen}");
        assert_eq!(read_byte(&mut vdp, logical_address), packed);
        write_byte(&mut vdp, logical_address, 0xff);
        issue(&mut vdp, parameters([x, y, 0, 0, 1, 1], 0, 0, 0x40));
        vdp.advance(20);
        assert_eq!(
            status(&mut vdp, 7),
            match screen {
                5 | 7 => 15,
                6 => 3,
                _ => 255,
            }
        );
    }
}

#[test]
fn s7_inspection_is_non_consuming_but_cpu_status_reads_consume_lmcm_data() {
    let mut vdp = Vdp::default();
    mode(&mut vdp, 5);
    vdp.debug_load_vram(0, &[0xab]).unwrap();
    issue(&mut vdp, parameters([0, 0, 0, 0, 2, 1], 0, 0, 0xa0));
    assert_eq!(status(&mut vdp, 2) & (CE | TR), CE);
    vdp.advance(15);
    assert_eq!(status(&mut vdp, 2) & (CE | TR), CE | TR);
    assert_eq!(vdp.status(7), 10);
    assert_eq!(vdp.status(7), 10);
    assert_eq!(vdp.status(2) & TR, TR);
    assert_eq!(status(&mut vdp, 7), 10);
    assert_eq!(vdp.status(2) & TR, 0);
    assert_eq!(status(&mut vdp, 7), 10); // No ready unit to consume yet.
    vdp.advance(15);
    assert_eq!(status(&mut vdp, 7), 11);
    assert_eq!(status(&mut vdp, 2) & (CE | TR), 0);
}

#[test]
fn srch_bd_and_border_x_survive_debug_reads_until_s9_is_read() {
    let mut vdp = Vdp::default();
    mode(&mut vdp, 8);
    write_byte(&mut vdp, 2, 0x42);
    issue(&mut vdp, parameters([0, 0, 0, 0, 0, 0], 0x42, 0, 0x60));
    vdp.advance(100);
    assert_eq!(status(&mut vdp, 2) & (CE | BD), BD);
    assert_eq!(status(&mut vdp, 8), 2);
    assert_eq!(vdp.status(9), 0xfe);
    assert_eq!(status(&mut vdp, 2) & BD, BD);
    assert_eq!(status(&mut vdp, 9), 0xfe);
    assert_eq!(status(&mut vdp, 2) & BD, 0);
    // A right-border failure retains a nine-bit position and does not set BD.
    issue(&mut vdp, parameters([255, 0, 0, 0, 0, 0], 0x77, 0, 0x60));
    vdp.advance(20);
    assert_eq!(status(&mut vdp, 8), 0);
    assert_eq!(status(&mut vdp, 9), 0xff);
    assert_eq!(vdp.status(2) & BD, 0);
}

#[test]
fn preloaded_hmmc_and_lmmc_data_are_paced_through_both_register_ports() {
    for (command, first_cost, first_byte, final_byte) in
        [(0xb0, 16, 0xa0, 0xab), (0xf0, 8, 0x0a, 0x0b)]
    {
        let mut vdp = Vdp::default();
        mode(&mut vdp, 5);
        let nx = if command == 0xb0 { 2 } else { 4 };
        issue(&mut vdp, parameters([0, 0, 0, 0, nx, 1], 10, 0, command));
        assert_eq!(vdp.status(2) & (CE | TR), CE);
        vdp.advance(first_cost);
        assert_eq!(vdp.vram()[0], first_byte);
        assert_eq!(status(&mut vdp, 2) & (CE | TR), CE | TR);
        vdp.advance(500);
        assert_eq!(vdp.status(2) & CE, CE);
        register(&mut vdp, 17, 0x80 | 44);
        vdp.write(0x9b, 11);
        assert_eq!(status(&mut vdp, 2) & TR, 0);
        // With the long CPU wait LMMC's destination is already prefetched.
        // At these absolute blanking phases its write reaches slot 3124;
        // HMMC's new write reaches slot 3100. Neither is an averaged unit cost.
        let remaining = if command == 0xb0 { 5 } else { 9 };
        vdp.advance(remaining - 1);
        assert_eq!(
            vdp.vram()[if command == 0xb0 { 0 } else { 1 }],
            if command == 0xb0 { first_byte } else { 0 }
        );
        vdp.advance(1);
        assert_eq!(vdp.vram()[if command == 0xb0 { 0 } else { 1 }], final_byte);
        assert_eq!(status(&mut vdp, 2) & (CE | TR), TR);
        assert_eq!(vdp.registers()[17], 0x80 | 44);
    }
}

#[test]
fn early_cpu_transfer_writes_overwrite_one_latch_instead_of_queuing_pixels() {
    let mut vdp = Vdp::default();
    mode(&mut vdp, 8);
    issue(&mut vdp, parameters([0, 0, 0, 0, 2, 1], 0x11, 0, 0xf0));
    register(&mut vdp, 44, 0x22);
    register(&mut vdp, 44, 0x33);
    vdp.advance(8);
    assert_eq!(vdp.vram()[0], 0x33);
    assert_eq!(vdp.status(2) & (CE | TR), CE | TR);
    vdp.advance(1000);
    assert_eq!(vdp.vram()[65536], 0);
    register(&mut vdp, 44, 0x44);
    vdp.advance(8);
    assert_eq!(vdp.vram()[65536], 0);
    vdp.advance(1); // Earliest eligible blanking slot is master clock 6100.
    assert_eq!(vdp.vram()[65536], 0x44);
    assert_eq!(vdp.status(2) & CE, 0);
}

#[test]
fn nonbitmap_cmd_enable_and_disable_are_observed_through_control_ports() {
    let mut vdp = Vdp::default();
    issue(&mut vdp, parameters([0, 0, 1, 2, 1, 1], 0x55, 0, 0x50));
    vdp.advance(20);
    assert_eq!(vdp.vram()[513], 0);
    assert_eq!(vdp.unsupported_command_count(), 1);
    register(&mut vdp, 25, 0x40);
    issue(&mut vdp, parameters([0, 0, 1, 2, 1, 1], 0x55, 0, 0x50));
    vdp.advance(16);
    assert_eq!(vdp.vram()[513], 0);
    vdp.advance(1); // Read slot 196, write slot 220 after command start at 120.
    assert_eq!(vdp.vram()[513], 0x55);
    issue(&mut vdp, parameters([0, 0, 10, 2, 100, 1], 0xaa, 0, 0xc0));
    register(&mut vdp, 25, 0);
    vdp.advance(100);
    assert_eq!(vdp.status(2) & CE, 0);
    assert_eq!(vdp.vram()[522], 0);
}

#[test]
fn command_restart_does_not_spend_old_idle_time_or_finish_aborted_units() {
    let mut vdp = Vdp::default();
    mode(&mut vdp, 8);
    vdp.advance(1000);
    issue(&mut vdp, parameters([0, 0, 0, 0, 4, 1], 0x11, 0, 0xc0));
    assert_eq!(vdp.vram()[0], 0);
    vdp.advance(8);
    assert_eq!(vdp.vram()[0], 0);
    vdp.advance(1); // Start at master 6000, first write at blanking slot 6052.
    assert_eq!(vdp.vram()[0], 0x11);
    issue(&mut vdp, parameters([0, 0, 10, 0, 1, 1], 0x22, 0, 0xc0));
    vdp.advance(8);
    assert_eq!(vdp.vram()[5], 0);
    vdp.advance(1); // Replacement starts its own delay; write slot is 6108.
    assert_eq!(vdp.vram()[5], 0x22);
    assert_eq!(vdp.vram()[65536], 0);
    assert_eq!(vdp.commands_issued(), 2);
    assert_eq!(vdp.commands_completed(), 1);
}

#[test]
fn command_throughput_follows_raster_blank_and_display_sprite_availability() {
    let mut blank = Vdp::default();
    mode(&mut blank, 8);
    register(&mut blank, 1, 0x40);
    blank.debug_load_vram(65536 + 127, &[3]).unwrap();
    issue(&mut blank, parameters([0, 0, 255, 1, 1, 1], 0, 0, 0xe0));
    blank.advance(11);
    assert_eq!(blank.vram()[65791], 3);
    let mut active = Vdp::default();
    mode(&mut active, 8);
    register(&mut active, 1, 0x40);
    active.debug_load_vram(65536 + 127, &[3]).unwrap();
    active.advance(70 * 228); // First active line of the unadjusted NTSC picture.
    issue(&mut active, parameters([0, 0, 255, 1, 1, 1], 0, 0, 0xe0));
    // Active sprite allocation puts the read at 92 and the write at 162.
    active.advance(26);
    assert_eq!(active.vram()[65791], 0);
    active.advance(1);
    assert_eq!(active.vram()[65791], 3);
}

#[test]
fn screen6_lmmc_keeps_up_with_the_real_sony_logo_register_write_cadence() {
    let mut vdp = Vdp::default();
    mode(&mut vdp, 6);
    register(&mut vdp, 1, 0x63);
    register(&mut vdp, 8, 0x28);
    vdp.advance(70 * 228);
    issue(&mut vdp, parameters([0, 0, 112, 116, 16, 8], 3, 0, 0xb0));
    register(&mut vdp, 17, 0x80 | 44);
    // Captured from execution of the unmodified Sony f1xvext.rom. CPU supplies
    // pairs of pixels 37/46 T-states apart without polling TR between writes.
    // Applying 154/31 to a whole 96-clock logical unit loses about half these
    // pixels and leaves CE asserted forever after the BIOS's final data write.
    for pixel in 1..128 {
        vdp.advance(if pixel & 1 == 0 { 46 } else { 37 });
        assert_eq!(vdp.status(2) & TR, TR, "pixel {pixel}");
        vdp.write(0x9b, (pixel & 3) as u8);
    }
    vdp.advance(16);
    assert_eq!(vdp.status(2) & CE, 0);
    for pixel in 0..128 {
        let x = 112 + pixel % 16;
        let y = 116 + pixel / 16;
        let packed = vdp.vram()[y * 128 + x / 4];
        let color = (packed >> ((3 - x % 4) * 2)) & 3;
        assert_eq!(color, if pixel == 0 { 3 } else { (pixel & 3) as u8 });
    }
}

fn emit_out(program: &mut Vec<u8>, port: u8, value: u8) {
    program.extend([0x3e, value, 0xd3, port]);
}
fn emit_register(program: &mut Vec<u8>, index: u8, value: u8) {
    emit_out(program, 0x99, value);
    emit_out(program, 0x99, 0x80 | index);
}
fn emit_command(program: &mut Vec<u8>, values: [u8; 15]) {
    emit_register(program, 17, 32);
    for value in values {
        emit_out(program, 0x9b, value);
    }
}
fn emit_wait(program: &mut Vec<u8>, mask: u8, wait_zero: bool) {
    emit_register(program, 15, 2);
    program.extend([
        0xdb,
        0x99,
        0xe6,
        mask,
        if wait_zero { 0x28 } else { 0x20 },
        0xfa,
    ]);
}

#[test]
fn real_z80_on_the_machine_bus_uploads_packed_bytes_and_reads_back_all_lmcm_pixels() {
    let mut program = Vec::new();
    emit_out(&mut program, 0xa8, 0xc0); // RAM in page 3; program stays in slot-0 ROM.
    emit_register(&mut program, 0, 6); // SCREEN 5.
    emit_command(&mut program, parameters([0, 0, 0, 0, 4, 1], 0xab, 0, 0xf0));
    emit_wait(&mut program, TR, true);
    emit_register(&mut program, 44, 0xcd);
    emit_wait(&mut program, CE, false);
    emit_command(&mut program, parameters([0, 0, 0, 0, 4, 1], 0, 0, 0xa0));
    for address in 0xc000u16..0xc004 {
        emit_wait(&mut program, TR, true);
        emit_register(&mut program, 15, 7);
        program.extend([0xdb, 0x99, 0x32, address as u8, (address >> 8) as u8]);
    }
    program.push(0x76);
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
    for _ in 0..10_000 {
        machine.step();
        if machine.cpu.halted {
            break;
        }
    }
    assert!(
        machine.cpu.halted,
        "CPU failed to finish handshake program at {:04x}",
        machine.cpu.regs.pc
    );
    assert_eq!(&machine.bus.vdp.vram()[..2], &[0xab, 0xcd]);
    assert_eq!(
        (0xc000..0xc004)
            .map(|a| machine.bus.read_memory(a))
            .collect::<Vec<_>>(),
        [10, 11, 12, 13]
    );
    assert_eq!(machine.bus.vdp.status(2) & (CE | TR), 0);
    assert_eq!(machine.bus.vdp.commands_issued(), 2);
    assert_eq!(machine.bus.vdp.commands_completed(), 2);
}
