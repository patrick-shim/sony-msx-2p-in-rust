//! These are real-ROM acceptance tests. Missing assets fail with an import
//! instruction instead of silently reporting successful compatibility coverage.
use sony_msx::{
    bus::{BusEvent, BusObserver},
    devices::vdp::CYCLES_PER_FRAME,
    input,
    machine::{BiosImages, Machine},
};
use std::path::Path;

fn machine() -> Machine {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("local/bios");
    let images = BiosImages::load(&directory)
        .expect("run tools/import-reference.ps1 to supply the local Sony ROMs");
    Machine::new(images).unwrap()
}
fn run_cycles(machine: &mut Machine, cycles: u64) {
    let end = machine.cycles() + cycles;
    while machine.cycles() < end {
        machine.step();
    }
}
fn boot_to_basic(machine: &mut Machine) {
    for _ in 0..1800 {
        run_cycles(machine, CYCLES_PER_FRAME);
        let screen = machine.bus.vdp.text_screen();
        if screen.contains("BASIC") && screen.lines().any(|line| line.trim() == "Ok") {
            return;
        }
    }
    panic!(
        "Sony BIOS failed to reach BASIC; PC={:04x}; VDP={:02x?}; screen={:?}",
        machine.cpu.regs.pc,
        machine.bus.vdp.registers(),
        machine.bus.vdp.text_screen()
    );
}

#[test]
fn real_sony_roms_boot_basic_and_execute_keyboard_input() {
    let mut machine = machine();
    boot_to_basic(&mut machine);
    let banner = machine.bus.vdp.text_screen();
    assert!(banner.contains("MSX BASIC version 3.0"), "{banner}");
    assert!(banner.contains("Bytes free"), "{banner}");
    for key in input::encode("PRINT 2+2").unwrap() {
        key.set(&mut machine.bus.keyboard, true);
        run_cycles(&mut machine, CYCLES_PER_FRAME * 3);
        key.set(&mut machine.bus.keyboard, false);
        run_cycles(&mut machine, CYCLES_PER_FRAME * 3);
    }
    run_cycles(&mut machine, CYCLES_PER_FRAME * 30);
    let screen = machine.bus.vdp.text_screen();
    assert!(
        screen.to_ascii_uppercase().contains("PRINT 2+2"),
        "keyboard input was not accepted: {screen}"
    );
    assert!(
        screen.lines().any(|line| line.trim() == "4"),
        "BASIC did not evaluate arithmetic: {screen}"
    );
    assert!(
        screen.lines().filter(|line| line.trim() == "Ok").count() >= 2,
        "BASIC did not return to its prompt: {screen}"
    );
}

#[test]
fn tracing_preserves_machine_state_and_cold_boot_is_repeatable() {
    struct Counter(u64);
    impl BusObserver for Counter {
        fn observe(&mut self, _: BusEvent) {
            self.0 += 1;
        }
    }
    let mut plain = machine();
    let mut observed = machine();
    let mut counter = Counter(0);
    for _ in 0..200_000 {
        assert_eq!(plain.step(), observed.step_observed(&mut counter));
    }
    assert!(counter.0 > 200_000);
    assert_eq!(plain.cpu.regs, observed.cpu.regs);
    assert_eq!(plain.cycles(), observed.cycles());
    assert_eq!(plain.bus.ram.bytes(), observed.bus.ram.bytes());
    assert_eq!(plain.bus.vdp.vram(), observed.bus.vdp.vram());
    assert_eq!(plain.bus.vdp.registers(), observed.bus.vdp.registers());
}

#[test]
fn absent_rom_directory_is_an_error() {
    assert!(BiosImages::load(Path::new("local/nonexistent-rom-directory")).is_err());
}
