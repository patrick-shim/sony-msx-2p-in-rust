//! Device-visible bus phases, independent of instruction result/flag tests.
//! Timing facts: Zilog UM0080 CPU timing/instruction tables; MSX S1985 adds
//! one wait to genuine opcode fetches, including HALT, but not interrupt ACK.
use sony_msx::{
    bus::Bus,
    cpu::Cpu,
    machine::{BiosImages, Machine},
    peripherals::{PeripheralEvent, PeripheralTraceConfig},
};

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

#[test]
fn output_strobes_occur_after_operand_and_io_cycles_not_at_instruction_start() {
    let mut vm = machine(&[0x3e, 0x42, 0xd3, 0x91, 0x76]);
    vm.bus
        .peripherals
        .set_trace(Some(PeripheralTraceConfig {
            capacity: 8,
            io: true,
        }))
        .unwrap();
    assert_eq!(vm.step(), 8); // LD A,n = 7 + M1 wait.
    assert_eq!(vm.step(), 12); // OUT(n),A = 11 + M1 wait.
    let output = vm
        .bus
        .peripherals
        .trace()
        .unwrap()
        .events()
        .iter()
        .find(|event| {
            event.event
                == PeripheralEvent::PortWrite {
                    port: 0x91,
                    value: 0x42,
                }
        })
        .unwrap();
    assert_eq!(
        output.cycle, 20,
        "the output pins change at the end of the I/O cycle"
    );
    assert_eq!(vm.cpu.t_states, 18);
    assert_eq!(vm.cycles(), 20);
    assert_eq!(vm.bus.vdp.cycles(), 20);
    assert_eq!(vm.bus.audio.snapshot().cycle, 20);
}

#[test]
fn every_decoder_family_fits_its_bus_phases_in_both_flag_conditions() {
    let mut vm = machine(&[]);
    for flags in [0, 255] {
        for family in 0..6 {
            for opcode in 0..=255u8 {
                vm.bus.slots.primary = 0xff;
                vm.bus.slots.secondary[3] = 0;
                vm.cpu = Cpu::new();
                vm.cpu.regs.af = u16::from(flags as u8);
                vm.cpu.regs.bc = 0x0101;
                vm.cpu.regs.hl = 0x8000;
                vm.cpu.regs.de = 0x9000;
                vm.cpu.regs.ix = 0x8000;
                vm.cpu.regs.iy = 0x9000;
                vm.cpu.regs.sp = 0xf000;
                let program = match family {
                    0 => vec![opcode, 0, 0, 0],
                    1 => vec![0xcb, opcode, 0, 0],
                    2 => vec![0xed, opcode, 0, 0],
                    3 => vec![0xdd, opcode, 0, 0],
                    4 => vec![0xdd, 0xcb, 0, opcode],
                    _ => vec![0xfd, 0xcb, 0, opcode],
                };
                for (offset, byte) in program.into_iter().enumerate() {
                    vm.bus.write(offset as u16, byte);
                }
                let before = vm.cycles();
                let elapsed = vm.step();
                assert_eq!(
                    vm.cycles() - before,
                    u64::from(elapsed),
                    "family={family} op={opcode:02x} flags={flags:02x}"
                );
                assert_eq!(vm.bus.vdp.cycles(), vm.cycles());
                assert_eq!(vm.bus.audio.snapshot().cycle, vm.cycles());
            }
        }
    }
}

#[test]
fn interrupt_acknowledgement_and_halt_pay_machine_clocks_once() {
    let mut vm = machine(&[0x76]);
    assert_eq!(vm.step(), 5);
    assert_eq!(vm.step(), 5);
    vm.cpu.request_nmi();
    assert_eq!(vm.step(), 11);
    assert_eq!(vm.cycles(), 21);
    assert_eq!(vm.cpu.regs.pc, 0x66);
    assert_eq!(vm.cpu.t_states, 19);
    for mode in [0, 1, 2] {
        let mut vm = machine(&[]);
        vm.cpu.im = mode;
        vm.cpu.iff1 = true;
        vm.bus.vdp.write(0x99, 0x20);
        vm.bus.vdp.write(0x99, 0x81);
        // IRQ is asserted only by the actual VDP frame clock.
        while !vm.bus.vdp.irq() {
            vm.step();
        }
        vm.cpu.iff1 = true;
        let before = vm.cycles();
        let clocks = vm.step();
        assert_eq!(clocks, if mode == 2 { 19 } else { 13 });
        assert_eq!(vm.cycles() - before, u64::from(clocks));
    }
}
