//! Independent public-bus and real-BIOS peripheral acceptance checks.
use sony_msx::{
    audio::{capture::CaptureConfig, mixer::MixConfig},
    bus::Bus,
    devices::vdp::CYCLES_PER_FRAME,
    diagnostics::{TraceConfig, TraceWriter},
    input,
    machine::{BiosImages, Machine},
    peripherals::{JoystickState, PeripheralEvent, PeripheralTraceConfig},
};
use std::path::Path;

fn machine(program: &[u8]) -> Machine {
    let mut bios = vec![0; 32768];
    bios[..program.len()].copy_from_slice(program);
    Machine::new(BiosImages {
        bios,
        extension: vec![0; 16384],
        disk: vec![0; 16384],
        kanji_driver: vec![0; 32768],
        music: vec![0; 16384],
        kanji_font: vec![0; 262144],
        firmware: vec![0; 1048576],
    })
    .unwrap()
}
fn out(program: &mut Vec<u8>, port: u8, value: u8) {
    program.extend([0x3e, value, 0xd3, port]);
}
fn input_to_ram(program: &mut Vec<u8>, port: u8, address: u16) {
    let [lo, hi] = address.to_le_bytes();
    program.extend([0xdb, port, 0x32, lo, hi]);
}
fn run_until_halt(vm: &mut Machine) {
    for _ in 0..10000 {
        vm.step();
        if vm.cpu.halted {
            return;
        }
    }
    panic!("synthetic peripheral program did not halt");
}
fn run_cycles(vm: &mut Machine, cycles: u64) {
    let target = vm.cycles() + cycles;
    while vm.cycles() < target {
        vm.step();
    }
}
fn select_psg(vm: &mut Machine, register: u8, value: u8) {
    vm.bus.output(0xa0, register);
    vm.bus.output(0xa1, value);
}

#[test]
fn z80_reads_both_joysticks_through_psg_mux_strobes_and_open_collector_lines() {
    let mut program = Vec::new();
    out(&mut program, 0xa8, 0xc0);
    for (value, target) in [
        (0x0f, 0xc000),
        (0x4f, 0xc001),
        (0x1f, 0xc002),
        (0x0c, 0xc003),
    ] {
        out(&mut program, 0xa0, 15);
        out(&mut program, 0xa1, value);
        out(&mut program, 0xa0, 14);
        input_to_ram(&mut program, 0xa2, target);
    }
    program.push(0x76);
    let mut vm = machine(&program);
    vm.bus
        .peripherals
        .set_trace(Some(PeripheralTraceConfig {
            capacity: 64,
            io: true,
        }))
        .unwrap();
    vm.bus.peripherals.set_joystick(
        0,
        JoystickState {
            up: true,
            left: true,
            trigger_a: true,
            ..Default::default()
        },
        0,
    );
    vm.bus.peripherals.set_joystick(
        1,
        JoystickState {
            down: true,
            right: true,
            trigger_b: true,
            ..Default::default()
        },
        0,
    );
    run_until_halt(&mut vm);
    assert_eq!(
        (0..4)
            .map(|offset| vm.bus.read_memory(0xc000 + offset))
            .collect::<Vec<_>>(),
        [0xea, 0xd5, 0xff, 0xca]
    );
    let reads: Vec<_> = vm
        .bus
        .peripherals
        .trace()
        .unwrap()
        .events()
        .iter()
        .filter_map(|entry| {
            if let PeripheralEvent::PortRead { port: 0xa2, value } = entry.event {
                Some(value)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(reads, [0xea, 0xd5, 0xff, 0xca]);
    vm.bus.peripherals.joystick_mut().set_jis_layout(false);
    select_psg(&mut vm, 15, 0x0f);
    vm.bus.output(0xa0, 14);
    assert_eq!(vm.bus.input(0xa2), 0xaa);
}

#[test]
fn ppi_cassette_motor_and_output_pins_drive_transport_and_psg_input_without_cpu_shortcuts() {
    let mut vm = machine(&[]);
    vm.bus
        .peripherals
        .cassette_mut()
        .load(vec![false, true, false, true], 10, 0)
        .unwrap();
    vm.bus
        .peripherals
        .cassette_mut()
        .set_capture(Some(4))
        .unwrap();
    vm.bus.output(0xa0, 14);
    vm.bus.output(0xab, 0x82); // Mode0: C outputs, bit4 low starts the motor.
    assert!(vm.bus.peripherals.cassette().motor_on());
    assert_eq!(vm.bus.input(0xa2) & 0x80, 0);
    vm.step();
    vm.step(); // Two NOPs with S1985 M1 wait: ten master cycles.
    assert_eq!(vm.cycles(), 10);
    assert_ne!(vm.bus.input(0xa2) & 0x80, 0);
    vm.step();
    vm.bus.output(0xab, 9); // BSR C4 high stops transport at fraction5.
    run_cycles(&mut vm, 100);
    let stopped = vm.bus.peripherals.cassette().snapshot();
    assert_eq!((stopped.level_index, stopped.level_fraction), (1, 5));
    vm.bus.output(0xab, 11); // BSR C5 high records cassette output, motor off.
    assert!(vm.bus.peripherals.cassette().output_high());
    vm.bus.output(0xab, 8); // BSR C4 low resumes from the same fractional position.
    vm.step();
    assert_eq!(vm.cycles(), 120);
    assert_eq!(vm.bus.input(0xa2) & 0x80, 0);
    vm.bus.output(0xab, 10);
    let tape = vm.bus.peripherals.cassette();
    assert_eq!(tape.samples().len(), 4);
    assert_eq!(tape.dropped(), 1);
    assert_eq!(
        tape.samples()
            .iter()
            .map(|sample| sample.cycle)
            .collect::<Vec<_>>(),
        [0, 15, 115, 115]
    );
    assert_eq!(
        tape.samples()
            .iter()
            .map(|sample| (sample.motor_on, sample.output_high))
            .collect::<Vec<_>>(),
        [(true, false), (false, false), (false, true), (true, true)]
    );
}

#[test]
fn click_follows_only_driven_c7_and_bsr_edges_are_integrated_before_mode_changes() {
    let mut vm = machine(&[]);
    vm.bus
        .audio
        .configure(
            48000,
            MixConfig {
                psg_gain: 256,
                scc_gain: 0,
                ym2413_gain: 0,
                master_gain: 256,
                dc_block: false,
            },
        )
        .unwrap();
    vm.bus
        .audio
        .configure_capture(Some(CaptureConfig {
            max_samples: 4,
            ..Default::default()
        }))
        .unwrap();
    assert_eq!(vm.bus.ppi.port_c_pins(), 0xff);
    assert!(!vm.bus.audio.snapshot().click_level); // Input pull-ups do not drive DAC.
    vm.bus.cycles = 10;
    vm.bus.output(0xa8, 0);
    assert!(!vm.bus.audio.snapshot().click_level);
    vm.bus.cycles = 20;
    vm.bus.output(0xab, 0x82);
    vm.bus.cycles = 30;
    vm.bus.output(0xab, 15); // Set C7.
    assert!(vm.bus.audio.snapshot().click_level);
    vm.bus.cycles = 40;
    vm.bus.output(0xab, 14); // Clear C7.
    vm.bus.cycles = 50;
    vm.bus.output(0xab, 15); // Set C7 again.
    vm.bus.cycles = 60;
    vm.bus.output(0xab, 0x9b); // Input mode removes the drive.
    assert!(!vm.bus.audio.snapshot().click_level);
    vm.bus.audio.advance_to(75);
    assert_eq!(vm.bus.audio.capture().unwrap().samples(), [137]); // 512*20/75, rounded.
    assert_eq!(vm.bus.primary_select(), 0);
}

#[test]
fn rensha_releases_pressed_space_and_trigger_on_emulated_time_while_cpu_is_paused() {
    let mut vm = machine(&[]);
    vm.step();
    vm.bus.output(0xab, 0x82);
    vm.bus.output(0xaa, 0x18); // Keyboard row8, motor off.
    vm.bus.keyboard.set_key(8, 0, true);
    vm.bus.keyboard.set_key(7, 1, true);
    vm.bus.peripherals.set_joystick(
        0,
        JoystickState {
            up: true,
            trigger_a: true,
            ..Default::default()
        },
        vm.cycles(),
    );
    select_psg(&mut vm, 15, 0x0f);
    vm.bus.output(0xa0, 14);
    vm.bus.peripherals.set_rensha_speed(100, vm.cycles());
    let half = vm.bus.peripherals.rensha().half_period_cycles().unwrap();
    assert_eq!(vm.bus.input(0xa9) & 1, 0);
    assert_eq!(vm.bus.input(0xa2) & 0x11, 0);
    vm.bus.peripherals.press_pause_button(vm.cycles());
    let before = vm.cpu.regs;
    let tstates = vm.cpu.t_states;
    let m1 = vm.cpu.m1_cycles_last_step();
    while vm.cycles() < half {
        assert_eq!(vm.step(), 1);
        assert!(!vm.cpu_advanced_last_step());
    }
    assert_eq!(vm.cpu.regs, before);
    assert_eq!(vm.cpu.t_states, tstates);
    assert_eq!(vm.cpu.m1_cycles_last_step(), m1);
    assert_eq!(vm.bus.input(0xa9) & 1, 1); // SPACE released by gate.
    assert_eq!(vm.bus.input(0xa2) & 0x11, 0x10); // Trigger released, direction still pressed.
    vm.bus.output(0xaa, 0x17);
    assert_eq!(vm.bus.input(0xa9) & 2, 0); // Other keyboard row unaffected.
    vm.bus.keyboard.set_key(8, 0, false);
    vm.bus
        .peripherals
        .set_joystick(0, JoystickState::default(), vm.cycles());
    vm.bus.output(0xaa, 0x18);
    while vm.cycles() < half * 2 {
        vm.step();
    }
    assert_eq!(vm.bus.input(0xa9), 0xff); // Autofire cannot invent a press.
    assert_eq!(vm.bus.input(0xa2) & 0x10, 0x10);
    assert_eq!(vm.bus.audio.psg().snapshot().cycles, vm.cycles());
    vm.bus.peripherals.press_pause_button(vm.cycles());
    assert_eq!(vm.step(), 5);
    assert!(vm.cpu_advanced_last_step());
    assert_eq!(vm.cpu.regs.pc, before.pc + 1);
}

fn paused_irq_machine() -> Machine {
    let mut vm = machine(&[]);
    vm.step(); // Seed an observable previous M1 count, which WAIT must preserve.
    vm.bus.load_scc_cartridge(vec![0; 32768]).unwrap();
    vm.bus.output(0xa8, 0xd0);
    vm.bus.write_memory(0x9000, 0x3f);
    vm.cpu.regs.pc = 0x98e0; // Fetching this address would mutate SCC deformation.
    vm.cpu.regs.af = 0x1234;
    vm.cpu.regs.sp = 0xf000;
    vm.cpu.iff1 = true;
    vm.cpu.iff2 = true;
    vm.cpu.im = 1;
    vm.bus.output(0x99, 0x20);
    vm.bus.output(0x99, 0x81); // Vblank IRQ enabled.
    vm.bus.output(0xab, 0x82);
    let now = vm.cycles();
    vm.bus
        .peripherals
        .cassette_mut()
        .load(vec![false, true], CYCLES_PER_FRAME * 2, now)
        .unwrap();
    vm.bus.fdc.write(0, 0x40, vm.cycles()); // Empty-drive STEP IN still advances mechanism.
    vm.bus
        .peripherals
        .set_trace(Some(PeripheralTraceConfig {
            capacity: 2,
            io: true,
        }))
        .unwrap();
    vm.bus.peripherals.press_pause_button(vm.cycles());
    vm
}

#[test]
fn observed_wait_freezes_cpu_without_reads_but_advances_every_peripheral_and_resumes_into_irq() {
    let (mut plain, mut observed) = (paused_irq_machine(), paused_irq_machine());
    let before = plain.cpu.regs;
    let tstates = plain.cpu.t_states;
    let m1 = plain.cpu.m1_cycles_last_step();
    let mut trace = TraceWriter::new(
        Vec::new(),
        TraceConfig {
            max_records: 8,
            bus: true,
            ..Default::default()
        },
    )
    .unwrap();
    for sequence in 0..CYCLES_PER_FRAME {
        trace.begin_step(sequence, observed.cycles());
        let registers = observed.cpu.regs;
        assert_eq!(plain.step(), observed.step_observed(&mut trace));
        trace.wait_step(&registers);
        assert!(!observed.cpu_advanced_last_step());
    }
    assert_eq!(plain.cpu.regs, before);
    assert_eq!(plain.cpu.t_states, tstates);
    assert_eq!(plain.cpu.m1_cycles_last_step(), m1);
    assert_eq!(plain.cpu.regs, observed.cpu.regs);
    assert_eq!(plain.bus.peripherals, observed.bus.peripherals);
    assert_eq!(plain.bus.audio.snapshot(), observed.bus.audio.snapshot());
    assert_eq!(
        plain.bus.audio.scc().unwrap().snapshot(),
        observed.bus.audio.scc().unwrap().snapshot()
    );
    assert_eq!(plain.bus.audio.scc().unwrap().snapshot().deformation, 0);
    assert_eq!(plain.bus.fdc.snapshot(), observed.bus.fdc.snapshot());
    assert_eq!(plain.bus.fdc.drive().head_track(), 1);
    assert_eq!(plain.bus.fdc.snapshot().last_cycle, plain.cycles());
    assert_eq!(plain.bus.vdp.cycles(), plain.cycles());
    assert_eq!(plain.bus.audio.snapshot().cycle, plain.cycles());
    assert_eq!(
        plain.bus.peripherals.cassette().snapshot().level_fraction,
        CYCLES_PER_FRAME
    );
    assert_eq!(plain.bus.peripherals.pause().frame_index(), 1);
    assert!(plain.bus.vdp.irq());
    assert_eq!(plain.bus.vdp.vram(), observed.bus.vdp.vram());
    assert_eq!(plain.bus.ram.bytes(), observed.bus.ram.bytes());
    let text = String::from_utf8(trace.finish().unwrap()).unwrap();
    let records: Vec<_> = text.lines().skip(2).collect();
    assert_eq!(records.len(), 8);
    assert!(
        records
            .iter()
            .all(|line| line.starts_with("wait\t") && line.ends_with("\t0"))
    );
    for vm in [&mut plain, &mut observed] {
        vm.bus.peripherals.press_pause_button(vm.cycles());
        assert_eq!(vm.step(), 13);
        assert!(vm.cpu_advanced_last_step());
        assert_eq!(vm.cpu.regs.pc, 0x38);
        assert_eq!(vm.cpu.regs.af, before.af);
        assert_eq!(vm.cpu.regs.sp, 0xeffe);
        assert_eq!(vm.bus.read_memory(0xeffe), 0xe0);
        assert_eq!(vm.bus.read_memory(0xefff), 0x98);
        assert_eq!(vm.cpu.t_states, tstates + 13);
        assert_eq!(vm.cpu.m1_cycles_last_step(), 0);
        assert_eq!(vm.bus.audio.scc().unwrap().snapshot().deformation, 0);
    }
    assert_eq!(plain.cpu.regs, observed.cpu.regs);
    assert_eq!(plain.bus.ram.bytes(), observed.bus.ram.bytes());
}

#[test]
fn speed_pause_continues_receiving_vsync_and_resumes_without_a_host_timer() {
    let mut vm = machine(&[]);
    vm.bus.peripherals.set_speed_level(3);
    while vm.frames() < 1 {
        vm.step();
    }
    assert!(vm.bus.peripherals.cpu_should_pause());
    let before = vm.cpu.regs;
    let tstates = vm.cpu.t_states;
    while vm.frames() < 4 {
        assert_eq!(vm.step(), 1);
        assert!(!vm.cpu_advanced_last_step());
    }
    assert_eq!(vm.cpu.regs, before);
    assert_eq!(vm.cpu.t_states, tstates);
    assert_eq!(vm.bus.peripherals.pause().frame_index(), 4);
    assert!(!vm.bus.peripherals.cpu_should_pause());
    assert_eq!(vm.step(), 5);
    assert!(vm.cpu_advanced_last_step());
    assert_eq!(vm.cpu.regs.pc, before.pc + 1);
}

fn boot() -> Machine {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("local/bios");
    let mut vm =
        Machine::new(BiosImages::load(&path).expect(
            "import the local Sony BIOS assets before running native peripheral acceptance",
        ))
        .unwrap();
    for _ in 0..1800 {
        run_cycles(&mut vm, CYCLES_PER_FRAME);
        let screen = vm.bus.vdp.text_screen();
        if screen.contains("BASIC") && screen.lines().any(|line| line.trim() == "Ok") {
            return vm;
        }
    }
    panic!(
        "Sony boot failed before printer test: PC={:04x}, screen={:?}",
        vm.cpu.regs.pc,
        vm.bus.vdp.text_screen()
    );
}

#[test]
fn real_sony_basic_lprint_reaches_centronics_strobes_and_returns_to_prompt() {
    let mut vm = boot();
    // The text encoder follows the BIOS CAPS state. Toggle the real CAPS key
    // (matrix row 6, column 3) so quoted data is entered as uppercase too.
    vm.bus.keyboard.set_key(6, 3, true);
    run_cycles(&mut vm, CYCLES_PER_FRAME * 3);
    vm.bus.keyboard.set_key(6, 3, false);
    run_cycles(&mut vm, CYCLES_PER_FRAME * 3);
    vm.bus.peripherals.printer_mut().clear_capture();
    vm.bus
        .peripherals
        .set_trace(Some(PeripheralTraceConfig {
            capacity: 8192,
            io: false,
        }))
        .unwrap();
    for key in input::encode("LPRINT \"RUST\"").unwrap() {
        key.set(&mut vm.bus.keyboard, true);
        run_cycles(&mut vm, CYCLES_PER_FRAME * 3);
        key.set(&mut vm.bus.keyboard, false);
        run_cycles(&mut vm, CYCLES_PER_FRAME * 3);
    }
    run_cycles(&mut vm, CYCLES_PER_FRAME * 30);
    let bytes = vm.bus.peripherals.printer().captured_bytes();
    assert_eq!(
        bytes,
        b"RUST\r\n",
        "printer did not receive the BIOS-driven line; PC={:04x},screen={:?}",
        vm.cpu.regs.pc,
        vm.bus.vdp.text_screen()
    );
    let traced: Vec<_> = vm
        .bus
        .peripherals
        .trace()
        .unwrap()
        .events()
        .iter()
        .filter_map(|entry| {
            if let PeripheralEvent::PrinterByte { value } = entry.event {
                Some(value)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(traced, bytes);
    let screen = vm.bus.vdp.text_screen();
    assert!(screen.to_ascii_uppercase().contains("LPRINT"));
    assert!(
        screen.lines().filter(|line| line.trim() == "Ok").count() >= 2,
        "{screen}"
    );
}

#[test]
fn real_sony_basic_csave_emits_clocked_tape_edges_and_stops_the_motor() {
    let mut vm = boot();
    vm.bus
        .peripherals
        .cassette_mut()
        .set_capture(Some(65_536))
        .unwrap();
    for key in input::encode("10 PRINT 42\nCSAVE \"RUST\"").unwrap() {
        key.set(&mut vm.bus.keyboard, true);
        run_cycles(&mut vm, 3 * CYCLES_PER_FRAME);
        key.set(&mut vm.bus.keyboard, false);
        run_cycles(&mut vm, 3 * CYCLES_PER_FRAME);
    }
    run_cycles(&mut vm, 1200 * CYCLES_PER_FRAME);
    let tape = vm.bus.peripherals.cassette();
    let edges = tape.samples();
    assert_eq!(tape.dropped(), 0);
    assert!(edges.len() > 30_000);
    assert!(edges.iter().any(|edge| edge.motor_on));
    assert!(!tape.motor_on());
    assert!(!edges.last().unwrap().motor_on);
    assert!(edges.windows(2).all(|pair| pair[0].cycle < pair[1].cycle));
    let carrier = edges
        .windows(2)
        .filter(|pair| {
            pair[0].motor_on
                && pair[1].motor_on
                && pair[0].output_high != pair[1].output_high
                && (700..=800).contains(&(pair[1].cycle - pair[0].cycle))
        })
        .count();
    assert!(
        carrier > 10_000,
        "firmware did not emit a sustained cassette carrier"
    );
    let screen = vm.bus.vdp.text_screen();
    assert!(!screen.contains("error"), "{screen}");
    assert!(
        screen.lines().filter(|line| line.trim() == "Ok").count() >= 2,
        "{screen}"
    );
}
