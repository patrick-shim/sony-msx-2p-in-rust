//! Read-only status extraction. Reading a status register can acknowledge IRQ
//! or disk-change lines, so presentation uses only immutable device snapshots.
use crate::DeviceIndicators;
use sony_msx::machine::Machine;

pub(crate) fn device_indicators(machine: &Machine) -> DeviceIndicators {
    let ppi = &machine.bus.ppi;
    let fdc = &machine.bus.fdc;
    let disk = fdc.snapshot();
    let printer = machine.bus.peripherals.printer();
    DeviceIndicators {
        // Active-low CAPS is PPI C6. Input pull-ups cannot drive the lamp.
        caps_led: ppi.control & 8 == 0 && ppi.port_c_pins() & 0x40 == 0,
        // MSX2 Technical Handbook figure 5.22: PSG port B7 low lights KANA.
        // The emulated S1985 forces PSG port B to its hardware output mode.
        kana_led: machine.bus.audio.psg().registers()[15] & 0x80 == 0,
        cpu_halted: machine.cpu.halted,
        cpu_wait: machine.bus.peripherals.cpu_should_pause(),
        disk_present: fdc.image().is_some(),
        disk_selected: fdc.drive().available(),
        disk_motor: fdc.drive().motor_on(machine.cycles()),
        disk_busy: disk.busy,
        disk_read_bytes: disk.bytes_read,
        disk_written_bytes: disk.bytes_written,
        disk_commands: disk.commands_accepted,
        cassette_motor: machine.bus.peripherals.cassette().motor_on(),
        printer_busy: printer.busy(),
        printer_bytes: (printer.captured_bytes().len() as u64).saturating_add(printer.dropped()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sony_msx::machine::BiosImages;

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
    fn output(program: &mut Vec<u8>, port: u8, value: u8) {
        program.extend([0x3e, value, 0xd3, port]);
    }
    fn store(program: &mut Vec<u8>, address: u16, value: u8) {
        let [lo, hi] = address.to_le_bytes();
        program.extend([0x3e, value, 0x32, lo, hi]);
    }
    fn jump(program: &mut Vec<u8>, opcode: u8, target: usize) {
        let [lo, hi] = (target as u16).to_le_bytes();
        program.extend([opcode, lo, hi]);
    }
    fn until(machine: &mut Machine, condition: impl Fn(&Machine) -> bool) {
        let deadline = machine.cycles() + 4_000_000;
        loop {
            machine.step();
            if condition(machine) {
                return;
            }
            assert!(
                machine.cycles() < deadline,
                "guest program did not reach its checkpoint"
            );
        }
    }
    fn next_halt(machine: &mut Machine) {
        machine.cpu.halted = false;
        until(machine, |machine| machine.cpu.halted);
    }

    #[test]
    fn guest_io_controls_caps_kana_cassette_and_accepted_printer_activity() {
        let mut program = Vec::new();
        output(&mut program, 0xab, 0x82);
        output(&mut program, 0xaa, 0x40);
        output(&mut program, 0xa0, 15);
        output(&mut program, 0xa1, 0x80);
        program.push(0x76);
        output(&mut program, 0xab, 0x0c); // BSR reset C6 -> CAPS on.
        output(&mut program, 0xa1, 0x00); // Selected PSG15 -> KANA on.
        output(&mut program, 0x91, b'X');
        output(&mut program, 0x90, 1);
        output(&mut program, 0x90, 0); // One accepted falling strobe.
        program.push(0x76);
        output(&mut program, 0xab, 0x9b); // Input mode: CAPS driver released.
        output(&mut program, 0xa1, 0x80);
        program.push(0x76);
        let mut machine = machine(&program);
        assert!(!device_indicators(&machine).caps_led);
        next_halt(&mut machine);
        let off = device_indicators(&machine);
        assert!(!off.caps_led && !off.kana_led);
        assert!(off.cassette_motor && off.cpu_halted);
        assert_eq!(off.printer_bytes, 0);
        next_halt(&mut machine);
        let on = device_indicators(&machine);
        assert!(on.caps_led && on.kana_led);
        assert_eq!(on.printer_bytes, 1);
        assert!(!on.printer_busy);
        assert_eq!(machine.bus.peripherals.printer().captured_bytes(), b"X");
        next_halt(&mut machine);
        let input = device_indicators(&machine);
        assert!(!input.caps_led && !input.kana_led && !input.cassette_motor);
        assert_eq!(input.printer_bytes, 1);
    }

    #[test]
    fn guest_sector_transfers_drive_exact_read_write_counters_without_ack_side_effects() {
        let mut program = Vec::new();
        output(&mut program, 0xa8, 0xcc);
        store(&mut program, 0xffff, 8); // Disk slot3.2, RAM slot3.0.
        store(&mut program, 0x7ffd, 0x80);
        store(&mut program, 0x7ff9, 0);
        store(&mut program, 0x7ffa, 1);
        for read in [false, true] {
            store(&mut program, 0x7ff8, if read { 0x80 } else { 0xa0 });
            program.extend([0x01, 0, 2, 0x21, 0, 0xc0]); // BC=512, HL=C000.
            let request = program.len();
            program.extend([0x3a, 0xff, 0x7f, 0xe6, 0x80]);
            jump(&mut program, 0xc2, request);
            if read {
                program.extend([0x3a, 0xfb, 0x7f, 0x77, 0x23]);
            } else {
                store(&mut program, 0x7ffb, 0x5a);
            }
            program.extend([0x0b, 0x78, 0xb1]);
            jump(&mut program, 0xc2, request);
            let complete = program.len();
            program.extend([0x3a, 0xff, 0x7f, 0xe6, 0x40]);
            jump(&mut program, 0xc2, complete);
            program.push(0x76);
        }
        let mut machine = machine(&program);
        machine
            .bus
            .fdc
            .insert(msx_disk_image::DiskImage::formatted_720k(), false, 0)
            .unwrap();
        let initial = device_indicators(&machine);
        assert!(initial.disk_present && initial.disk_selected);
        assert!(!initial.disk_motor && !initial.disk_busy);
        assert_eq!(initial.disk_commands, 0);
        until(&mut machine, |machine| device_indicators(machine).disk_busy);
        let busy = device_indicators(&machine);
        assert!(busy.disk_motor);
        assert_eq!(busy.disk_commands, 1);
        assert_eq!(busy.disk_written_bytes, 0);
        next_halt(&mut machine);
        let write = device_indicators(&machine);
        assert_eq!((write.disk_written_bytes, write.disk_read_bytes), (512, 0));
        assert!(!write.disk_busy);
        assert_eq!(
            machine
                .bus
                .fdc
                .image()
                .unwrap()
                .read_sector(0, 0, 1)
                .unwrap(),
            &[0x5a; 512]
        );

        let before = machine.bus.fdc.snapshot();
        assert!(before.intrq);
        for _ in 0..4 {
            assert_eq!(device_indicators(&machine), write);
        }
        assert_eq!(
            machine.bus.fdc.snapshot(),
            before,
            "telemetry must not acknowledge an IRQ"
        );
        next_halt(&mut machine);
        let read = device_indicators(&machine);
        assert_eq!((read.disk_written_bytes, read.disk_read_bytes), (512, 512));
        assert_eq!(read.disk_commands, 2);
        assert!(!read.disk_busy);
        for address in 0xc000..0xc200 {
            assert_eq!(machine.bus.read_memory(address), 0x5a);
        }
    }

    #[test]
    fn device_selection_and_wait_are_independent_of_transport_and_disk_presence() {
        let mut program = Vec::new();
        output(&mut program, 0xa8, 0xcc);
        store(&mut program, 0xffff, 8);
        store(&mut program, 0x7ffd, 0x81); // Missing second drive, motor spinning.
        program.push(0x76);
        let mut machine = machine(&program);
        next_halt(&mut machine);
        let selected = device_indicators(&machine);
        assert!(!selected.disk_present && !selected.disk_selected);
        assert!(selected.disk_motor);
        assert!(!selected.disk_busy && !selected.cpu_wait);
        assert_eq!(
            (
                selected.disk_commands,
                selected.disk_read_bytes,
                selected.disk_written_bytes
            ),
            (0, 0, 0)
        );
        let now = machine.cycles();
        machine.bus.peripherals.press_pause_button(now);
        let waiting = device_indicators(&machine);
        assert!(waiting.cpu_wait && waiting.cpu_halted);
        assert_eq!(waiting.disk_commands, 0);
    }
}
