use sony_msx::{
    devices::ppi::{Keyboard, Ppi},
    peripherals::{
        Cassette, JoystickPorts, JoystickState, PauseController, PeripheralHub,
        PeripheralTraceConfig, PrinterPort, RenshaTurbo,
    },
};

#[test]
fn joystick_switches_mux_strobes_open_collector_outputs_and_layout_are_independent() {
    let mut ports = JoystickPorts::default();
    assert_eq!(ports.read(0x0f, true, false), 0xff);
    ports.set_port(
        0,
        JoystickState {
            up: true,
            left: true,
            trigger_a: true,
            ..Default::default()
        },
    );
    ports.set_port(
        1,
        JoystickState {
            down: true,
            right: true,
            trigger_b: true,
            ..Default::default()
        },
    );
    assert_eq!(ports.read(0x0f, true, false), 0xea);
    assert_eq!(ports.read(0x4f, true, false), 0xd5);
    assert_eq!(
        ports.read(0x1f, true, false),
        0xff,
        "high pin8 releases a standard common-return joystick"
    );
    assert_eq!(
        ports.read(0x0c, true, false) & 0x30,
        0,
        "low pin6/7 output forces low even without buttons"
    );
    assert_eq!(ports.read(0x0f, false, false) & 0x80, 0);
    ports.set_jis_layout(false);
    assert_eq!(ports.read(0x0f, true, false) & 0x40, 0);
    assert!(!ports.set_port(2, JoystickState::default()));
    assert_eq!(ports.port(2), None);
}

#[test]
fn rensha_is_a_release_gate_and_has_a_bounded_emulated_cycle_frequency() {
    let mut turbo = RenshaTurbo::default();
    assert!(!turbo.release_signal(u64::MAX));
    turbo.set_speed(100);
    let half = turbo.half_period_cycles().unwrap();
    assert_eq!(half, 3_579_545 * 47 / 6000);
    assert!(!turbo.release_signal(half - 1));
    assert!(turbo.release_signal(half));
    assert!(!turbo.release_signal(half * 2));
    turbo.set_speed(255);
    assert_eq!(turbo.speed(), 100);
    let mut hub = PeripheralHub::default();
    hub.set_rensha_speed(100, 0);
    hub.set_joystick(
        0,
        JoystickState {
            trigger_a: true,
            ..Default::default()
        },
        0,
    );
    assert_eq!(hub.psg_read(0x0f, 0) & 0x10, 0);
    assert_eq!(hub.psg_read(0x0f, half) & 0x10, 0x10);
    assert_eq!(hub.keyboard_row(8, 0xfe, half), 0xff);
    assert_eq!(hub.keyboard_row(7, 0xfe, half), 0xfe);
    assert_eq!(
        hub.keyboard_row(8, 0xff, half * 2),
        0xff,
        "autofire must never synthesize a press"
    );
}

#[test]
fn cassette_motor_pauses_transport_and_output_capture_is_bounded() {
    let mut tape = Cassette::default();
    tape.load(vec![false, true, false], 10, 0).unwrap();
    tape.advance_to(100);
    assert!(!tape.input_high());
    tape.set_capture(Some(2)).unwrap();
    tape.set_lines(true, false, 100);
    tape.advance_to(109);
    assert!(!tape.input_high());
    tape.advance_to(110);
    assert!(tape.input_high());
    tape.set_lines(false, true, 115);
    tape.advance_to(1000);
    assert_eq!(tape.snapshot().level_fraction, 5);
    assert_eq!(tape.snapshot().level_index, 1);
    tape.set_lines(true, false, 1000);
    tape.advance_to(1005);
    assert!(!tape.input_high());
    assert_eq!(tape.samples().len(), 2);
    assert_eq!(tape.dropped(), 1);
    tape.advance_to(u64::MAX);
    assert!(tape.input_high());
    assert_eq!(tape.snapshot().level_index, 3);
    let old = tape.clone();
    assert!(tape.load(vec![true], 0, u64::MAX).is_err());
    assert_eq!(tape, old);
    tape.eject(u64::MAX);
    assert!(!tape.loaded());
}

#[test]
fn cassette_playback_and_edges_are_invariant_under_clock_chunking() {
    let mut whole = Cassette::default();
    whole.load(vec![false, true, false, true], 17, 0).unwrap();
    whole.set_lines(true, false, 0);
    let mut split = whole.clone();
    whole.advance_to(66);
    for now in 1..=66 {
        split.advance_to(now);
    }
    assert_eq!(whole, split);
    whole.rewind(66);
    assert_eq!(whole.snapshot().level_index, 0);
    assert!(!whole.input_high());
}

#[test]
fn printer_captures_only_falling_strobes_and_respects_busy_disconnect_and_aliases() {
    let mut printer = PrinterPort::default();
    printer.set_capacity(2).unwrap();
    assert_eq!(printer.read(0x90), 0);
    assert_eq!(printer.read(0x91), 0xff);
    printer.write(0x95, b'A');
    assert_eq!(printer.write(0x94, 0), Some(b'A'));
    printer.write(0x91, b'B');
    assert_eq!(printer.write(0x90, 0), None);
    printer.write(0x90, 1);
    assert_eq!(printer.write(0x90, 0), Some(b'B'));
    printer.write(0x90, 1);
    printer.set_busy(true);
    assert_eq!(printer.read(0x94), 2);
    assert_eq!(printer.write(0x90, 0), None);
    printer.set_busy(false);
    printer.write(0x90, 1);
    printer.write(0x90, 0);
    assert_eq!(printer.captured_bytes(), b"AB");
    assert_eq!(printer.dropped(), 1);
    printer.set_connected(false);
    assert_eq!(printer.read(0x90), 2);
    printer.write(0x90, 1);
    assert_eq!(printer.write(0x90, 0), None);
}

#[test]
fn ppi_mode_direction_and_bsr_use_effective_pins_and_preserve_the_slot_latch() {
    let mut ppi = Ppi::default();
    let mut keyboard = Keyboard::default();
    keyboard.set_key(8, 0, true);
    keyboard.set_key(15, 1, true);
    assert_eq!(ppi.port_a_pins(), 0);
    ppi.write(0, 0xe4);
    assert_eq!(ppi.port_a_pins(), 0xe4);
    ppi.write(2, 8);
    assert_eq!(
        ppi.read(1, 0xe4, &keyboard),
        0xfd,
        "input row nibble floats high"
    );
    ppi.write(3, 0x82);
    assert_eq!(ppi.port_c, 0, "mode-set clears C latch");
    ppi.write(2, 0x18);
    assert_eq!(ppi.read(1, 0xe4, &keyboard), 0xfe);
    let control = ppi.control;
    ppi.write(3, 15);
    assert_eq!(ppi.port_c_pins(), 0x98);
    assert_eq!(ppi.control, control);
    ppi.write(3, 14);
    assert_eq!(ppi.port_c_pins(), 0x18);
    ppi.write(3, 0x80);
    ppi.write(1, 0xa5);
    assert_eq!(ppi.read(1, 0xe4, &keyboard), 0xa5);
    assert_eq!(ppi.port_a_pins(), 0xe4);
    ppi.write(3, 0x9b);
    assert_eq!(ppi.port_c_pins(), 0xff);
    assert_eq!(ppi.port_a_pins(), 0xe4);
    assert!(ppi.mode_supported());
    ppi.write(3, 0xa2);
    assert!(!ppi.mode_supported());
}

#[test]
fn physical_pause_is_independent_from_cpu_halt_and_the_speed_policy() {
    let mut pause = PauseController::default();
    assert!(!pause.cpu_should_pause());
    pause.set_speed_level(3);
    let mut paused = 0;
    for _ in 0..8 {
        pause.on_vsync();
        paused += u8::from(pause.cpu_should_pause());
    }
    assert_eq!(paused, 3);
    pause.press_button();
    for _ in 0..16 {
        pause.on_vsync();
        assert!(pause.cpu_should_pause());
    }
    pause.press_button();
    pause.set_speed_level(0);
    assert!(!pause.cpu_should_pause());
    pause.set_speed_level(255);
    assert_eq!(pause.speed_level(), 7);
}

#[test]
fn optional_trace_is_bounded_does_not_advance_state_twice_and_reset_keeps_configuration() {
    let mut plain = PeripheralHub::default();
    let mut traced = plain.clone();
    traced
        .set_trace(Some(PeripheralTraceConfig {
            capacity: 2,
            io: true,
        }))
        .unwrap();
    for hub in [&mut plain, &mut traced] {
        hub.cassette_mut().load(vec![false, true], 10, 0).unwrap();
        hub.ppi_c_write(0x00, 0);
        hub.advance_to(10);
        assert_eq!(hub.psg_read(0x0f, 10), 0xff);
        hub.record_port_read(0xa2, 0xff, 10);
        hub.record_port_write(0xaa, 0x20, 10);
        hub.ppi_c_write(0x20, 10);
    }
    assert_eq!(plain.cassette().snapshot(), traced.cassette().snapshot());
    let trace = traced.trace().unwrap();
    assert_eq!(trace.events().len(), 2);
    assert_eq!(trace.dropped(), 2);
    traced.reset();
    assert!(traced.trace().unwrap().events().is_empty());
    traced.record_port_read(0xa2, 0xff, 0);
    assert_eq!(traced.trace().unwrap().events().len(), 1);
}
