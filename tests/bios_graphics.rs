//! Real Sony firmware drives mode changes and drawing commands through the Z80
//! and VDP ports. Fixtures do not call command-engine methods or patch ROM/RAM.
use sony_msx::{
    devices::vdp::{CYCLES_PER_FRAME, mode::DisplayMode},
    input,
    machine::{BiosImages, Machine},
};
use std::path::Path;

fn run_cycles(machine: &mut Machine, cycles: u64) {
    let end = machine.cycles() + cycles;
    while machine.cycles() < end {
        machine.step();
    }
}
fn boot() -> Machine {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("local/bios");
    let mut machine =
        Machine::new(BiosImages::load(&path).expect("import local Sony BIOS assets first"))
            .unwrap();
    for _ in 0..1800 {
        run_cycles(&mut machine, CYCLES_PER_FRAME);
        let screen = machine.bus.vdp.text_screen();
        if screen.contains("BASIC") && screen.lines().any(|line| line.trim() == "Ok") {
            return machine;
        }
    }
    panic!(
        "real BIOS boot did not complete: pc={:04x} command={:?}",
        machine.cpu.regs.pc,
        machine.bus.vdp.command_snapshot()
    );
}
fn type_command(machine: &mut Machine, text: &str) {
    for key in input::encode(text).unwrap() {
        key.set(&mut machine.bus.keyboard, true);
        run_cycles(machine, 3 * CYCLES_PER_FRAME);
        key.set(&mut machine.bus.keyboard, false);
        run_cycles(machine, 3 * CYCLES_PER_FRAME);
    }
    run_cycles(machine, 180 * CYCLES_PER_FRAME);
}
fn pixel(rgb: &[u8], width: usize, x: usize, y: usize) -> &[u8] {
    &rgb[(y * width + x) * 3..(y * width + x + 1) * 3]
}

fn run_graphics_program(machine: &mut Machine, body: &str) {
    // MSX BASIC restores text mode when a direct command finishes. A numbered
    // program with a terminal idle loop keeps the requested graphics visible.
    // See Language Specifications for MSX BASIC, SCREEN, page 42.
    type_command(machine, &format!("10 {body}\r20 GOTO 20\rRUN"));
}

#[test]
fn real_basic_line_and_fill_work_in_every_bitmap_packing() {
    for (screen, mode, width, color, expected) in [
        (5, DisplayMode::Graphic4, 256, 15, [255, 255, 255]),
        (6, DisplayMode::Graphic5, 512, 3, [107, 255, 107]),
        (7, DisplayMode::Graphic6, 512, 15, [255, 255, 255]),
        (8, DisplayMode::Graphic7, 256, 15, [107, 0, 255]),
    ] {
        let mut machine = boot();
        run_graphics_program(
            &mut machine,
            &format!("SCREEN {screen}:COLOR {color},1,1:LINE (40,80)-(47,87),{color},BF"),
        );
        assert_eq!(machine.bus.vdp.display_mode(), mode, "SCREEN {screen}");
        let (actual_width, _, rgb) = machine.bus.vdp.render_rgb();
        assert_eq!(actual_width, width);
        assert_eq!(
            pixel(&rgb, width, 40, 80),
            expected,
            "SCREEN {screen} top-left"
        );
        assert_eq!(
            pixel(&rgb, width, 47, 87),
            expected,
            "SCREEN {screen} bottom-right"
        );
        assert_ne!(
            pixel(&rgb, width, 39, 80),
            expected,
            "SCREEN {screen} left clipping"
        );
        assert_eq!(
            machine.bus.vdp.status(2) & 1,
            0,
            "SCREEN {screen} command never completed"
        );
        assert_eq!(machine.bus.vdp.unsupported_command_count(), 0);
    }
}

#[test]
fn real_basic_selects_yjk_yae_and_eighty_column_text() {
    for (screen, bits) in [(12, 8), (10, 24), (11, 24)] {
        let mut machine = boot();
        run_graphics_program(&mut machine, &format!("SCREEN {screen}"));
        assert_eq!(
            machine.bus.vdp.registers()[25] & 24,
            bits,
            "SCREEN {screen}"
        );
        assert_eq!(machine.bus.vdp.render_rgb().0, 256);
    }
    let mut machine = boot();
    type_command(&mut machine, "SCREEN 0:WIDTH 80");
    assert_eq!(machine.bus.vdp.display_mode(), DisplayMode::Text2);
    type_command(&mut machine, "PRINT 6*7");
    assert!(
        machine
            .bus
            .vdp
            .text_screen()
            .lines()
            .any(|line| line.trim() == "42")
    );
    assert_eq!(machine.bus.vdp.unsupported_command_count(), 0);
}
