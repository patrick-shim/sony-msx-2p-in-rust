use super::*;
use crate::bus::FlatMemory;
use registers::{C, H, N, PV, X, Y, Z};

fn program(bytes: &[u8]) -> (Cpu, FlatMemory) {
    let mut bus = FlatMemory::default();
    bus.bytes[..bytes.len()].copy_from_slice(bytes);
    (Cpu::default(), bus)
}

#[test]
fn cpu_executes_loop_call_stack_and_memory() {
    // Sum 3+2+1, call a routine, and store its doubled result.
    let (mut cpu, mut bus) = program(&[
        0x31, 0x00, 0xf0, 0x06, 3, 0xaf, 0x80, 0x10, 0xfd, 0xcd, 0x10, 0x00, 0x32, 0x00, 0x80,
        0x76, 0x87, 0xc9,
    ]);
    for _ in 0..30 {
        cpu.step(&mut bus);
        if cpu.halted {
            break;
        }
    }
    assert!(cpu.halted);
    assert_eq!(bus.bytes[0x8000], 12);
    assert_eq!(cpu.regs.sp, 0xf000);
    assert_eq!(cpu.regs.pc, 16);
}

#[test]
fn word_and_stack_accesses_wrap_at_ffff() {
    let (mut cpu, mut bus) = program(&[0xe5, 0xd1]);
    cpu.regs.sp = 1;
    cpu.regs.hl = 0xabcd;
    assert_eq!(cpu.step(&mut bus), 11);
    assert_eq!(cpu.regs.sp, 0xffff);
    assert_eq!(bus.bytes[0xffff], 0xcd);
    assert_eq!(bus.bytes[0], 0xab);
    assert_eq!(cpu.step(&mut bus), 10);
    assert_eq!(cpu.regs.de, 0xabcd);
    assert_eq!(cpu.regs.sp, 1);
}

#[test]
fn indexed_displacement_keeps_real_h_l_for_memory_moves() {
    let (mut cpu, mut bus) = program(&[0xdd, 0x66, 0xff, 0xfd, 0x75, 2, 0xdd, 0x65]);
    cpu.regs.ix = 0x8001;
    cpu.regs.iy = 0x9000;
    cpu.regs.hl = 0x1234;
    bus.bytes[0x8000] = 0x56;
    assert_eq!(cpu.step(&mut bus), 19);
    assert_eq!(cpu.regs.hl, 0x5634);
    assert_eq!(cpu.regs.ix, 0x8001);
    assert_eq!(cpu.regs.wz, 0x8000);
    assert_eq!(cpu.step(&mut bus), 19);
    assert_eq!(bus.bytes[0x9002], 0x34);
    assert_eq!(cpu.step(&mut bus), 8);
    assert_eq!(cpu.regs.ix, 0x0101);
    assert_eq!(cpu.regs.hl, 0x5634);
}

#[test]
fn indexed_inc_immediate_and_redundant_prefixes_have_exact_costs() {
    let (mut cpu, mut bus) = program(&[0xdd, 0xfd, 0xdd, 0x36, 0xfe, 0x7f, 0xdd, 0x34, 0xfe]);
    cpu.regs.ix = 2;
    assert_eq!(cpu.step(&mut bus), 27); // Three index prefixes, displaced LD.
    assert_eq!(cpu.m1_cycles_last_step(), 4);
    assert_eq!(bus.bytes[0], 0x7f);
    assert_eq!(cpu.step(&mut bus), 23);
    assert_eq!(bus.bytes[0], 0x80);
    assert_eq!(cpu.regs.f() & (H | PV | N), H | PV);
}

#[test]
fn ddcb_copies_real_register_and_only_counts_two_m1_cycles() {
    let (mut cpu, mut bus) = program(&[0xdd, 0xcb, 0xff, 0x04]); // RLC (IX-1),H
    cpu.regs.ix = 0x8001;
    cpu.regs.hl = 0x1234;
    cpu.regs.r = 0xfe;
    bus.bytes[0x8000] = 0x81;
    assert_eq!(cpu.step(&mut bus), 23);
    assert_eq!(cpu.m1_cycles_last_step(), 2);
    assert_eq!(cpu.regs.r, 0x80);
    assert_eq!(bus.bytes[0x8000], 3);
    assert_eq!(cpu.regs.h(), 3);
    assert_eq!(cpu.regs.ix, 0x8001);
    assert_eq!(cpu.regs.f() & C, C);
}

#[test]
fn bit_memory_uses_memptr_for_undocumented_flags() {
    let (mut cpu, mut bus) = program(&[0xcb, 0x46, 0xfd, 0xcb, 0, 0x46]);
    cpu.regs.hl = 0x8000;
    cpu.regs.wz = 0x2800;
    cpu.regs.iy = 0x1000;
    assert_eq!(cpu.step(&mut bus), 12);
    assert_eq!(cpu.regs.f() & (X | Y | Z | H | PV), X | Y | Z | H | PV);
    assert_eq!(cpu.step(&mut bus), 20);
    assert_eq!(cpu.regs.f() & (X | Y), 0);
}

#[test]
fn repeating_transfer_is_interruptible_between_iterations() {
    let (mut cpu, mut bus) = program(&[0xed, 0xb0, 0x76]);
    cpu.regs.hl = 0x8000;
    cpu.regs.de = 0x9000;
    cpu.regs.bc = 2;
    bus.bytes[0x8000] = 0x12;
    bus.bytes[0x8001] = 0x34;
    assert_eq!(cpu.step(&mut bus), 21);
    assert_eq!(cpu.regs.pc, 0);
    assert_eq!(cpu.regs.bc, 1);
    assert_eq!(cpu.regs.wz, 1);
    assert_eq!(cpu.step(&mut bus), 16);
    assert_eq!(cpu.regs.pc, 2);
    assert_eq!(&bus.bytes[0x9000..0x9002], &[0x12, 0x34]);
    assert_eq!(cpu.regs.f() & PV, 0);
}

#[test]
fn ei_repeated_ei_and_halt_delay_interrupt_acceptance() {
    let (mut cpu, mut bus) = program(&[0xfb, 0xfb, 0x76]);
    cpu.im = 1;
    cpu.set_irq(true, 0xff);
    assert_eq!(cpu.step(&mut bus), 4);
    assert_eq!(cpu.step(&mut bus), 4);
    assert_eq!(cpu.regs.pc, 2);
    assert_eq!(cpu.step(&mut bus), 4);
    assert!(cpu.halted);
    assert_eq!(cpu.step(&mut bus), 13);
    assert!(!cpu.halted);
    assert_eq!(cpu.m1_cycles_last_step(), 0);
    assert_eq!(cpu.regs.pc, 0x38);
    assert_eq!(
        u16::from_le_bytes([bus.bytes[0xfffd], bus.bytes[0xfffe]]),
        3
    );
}

#[test]
fn halt_idle_refreshes_without_advancing_pc() {
    let (mut cpu, mut bus) = program(&[0x76]);
    assert_eq!(cpu.step(&mut bus), 4);
    assert_eq!(cpu.regs.pc, 1);
    assert_eq!(cpu.step(&mut bus), 4);
    assert_eq!(cpu.regs.pc, 1);
    assert_eq!(cpu.regs.r, 2);
    assert_eq!(cpu.m1_cycles_last_step(), 1);
}

#[test]
fn im2_reads_wrapping_vector_and_retn_restores_iff() {
    let (mut cpu, mut bus) = program(&[]);
    cpu.im = 2;
    cpu.iff1 = true;
    cpu.iff2 = true;
    cpu.regs.i = 0xff;
    cpu.regs.pc = 0x1234;
    cpu.regs.sp = 0xf000;
    bus.bytes[0xffff] = 0x00;
    bus.bytes[0] = 0x80;
    cpu.set_irq(true, 0xff);
    assert_eq!(cpu.step(&mut bus), 19);
    assert_eq!(cpu.regs.pc, 0x8000);
    assert_eq!(cpu.regs.wz, 0x8000);
    assert_eq!(cpu.regs.r, 1);
    assert_eq!(cpu.m1_cycles_last_step(), 0);
    bus.bytes[0x66] = 0xed;
    bus.bytes[0x67] = 0x45;
    cpu.iff1 = true;
    cpu.iff2 = true;
    cpu.request_nmi();
    assert_eq!(cpu.step(&mut bus), 11);
    assert_eq!(cpu.regs.pc, 0x66);
    assert!(!cpu.iff1);
    assert!(cpu.iff2);
    assert_eq!(cpu.step(&mut bus), 14);
    assert_eq!(cpu.regs.pc, 0x8000);
    assert!(cpu.iff1);
}

#[test]
fn im0_executes_bus_supplied_opcode_without_reading_it_from_memory() {
    let (mut cpu, mut bus) = program(&[0x76]);
    cpu.iff1 = true;
    cpu.im = 0;
    cpu.set_irq(true, 0xc7);
    assert_eq!(cpu.step(&mut bus), 13);
    assert_eq!(cpu.regs.pc, 0);
    assert_eq!(cpu.m1_cycles_last_step(), 0);
    assert!(!cpu.halted);
}

#[test]
fn rrd_rld_roundtrip_and_ignore_index_before_ed() {
    let (mut cpu, mut bus) = program(&[0xdd, 0xed, 0x67, 0xed, 0x6f]);
    cpu.regs.hl = 0x8000;
    cpu.regs.set_a(0x12);
    bus.bytes[0x8000] = 0x34;
    assert_eq!(cpu.step(&mut bus), 22);
    assert_eq!(cpu.regs.a(), 0x14);
    assert_eq!(bus.bytes[0x8000], 0x23);
    assert_eq!(cpu.step(&mut bus), 18);
    assert_eq!(cpu.regs.a(), 0x12);
    assert_eq!(bus.bytes[0x8000], 0x34);
    assert_eq!(cpu.regs.wz, 0x8001);
}

#[test]
fn every_opcode_and_prefix_family_decodes_without_panicking() {
    for prefix in [
        vec![],
        vec![0xcb],
        vec![0xed],
        vec![0xdd],
        vec![0xfd],
        vec![0xdd, 0xcb, 0],
        vec![0xfd, 0xcb, 0],
    ] {
        for op in 0u8..=255 {
            let mut bytes = prefix.clone();
            bytes.extend([op, 0, 0, 0, 0]);
            let (mut cpu, mut bus) = program(&bytes);
            cpu.regs.sp = 0xf000;
            cpu.regs.hl = 0x8000;
            cpu.regs.ix = 0x9000;
            cpu.regs.iy = 0xa000;
            let cycles = cpu.step(&mut bus);
            assert!(
                (4..=40).contains(&cycles),
                "prefix={prefix:x?} op={op:02x}: {cycles}"
            );
        }
    }
}

#[test]
fn block_io_uses_full_port_address_and_correct_direction() {
    struct IoBus {
        ram: FlatMemory,
        writes: Vec<(u16, u8)>,
        reads: Vec<u16>,
    }
    impl Bus for IoBus {
        fn read(&mut self, a: u16) -> u8 {
            self.ram.read(a)
        }
        fn write(&mut self, a: u16, v: u8) {
            self.ram.write(a, v);
        }
        fn input(&mut self, port: u16) -> u8 {
            self.reads.push(port);
            0x81
        }
        fn output(&mut self, port: u16, value: u8) {
            self.writes.push((port, value));
        }
    }
    let (mut cpu, mut ram) = program(&[0xed, 0xa2, 0xed, 0xab]);
    ram.bytes[0x8001] = 0x55;
    let mut bus = IoBus {
        ram,
        writes: vec![],
        reads: vec![],
    };
    cpu.regs.bc = 0x0210;
    cpu.regs.hl = 0x8000;
    assert_eq!(cpu.step(&mut bus), 16);
    assert_eq!(bus.reads, [0x0210]);
    assert_eq!(bus.ram.bytes[0x8000], 0x81);
    assert_eq!(cpu.step(&mut bus), 16);
    assert_eq!(bus.writes, [(0x0010, 0x55)]);
    assert_eq!(cpu.regs.hl, 0x8000);
}

#[test]
fn an_entire_address_space_of_prefixes_yields_then_resumes_the_last_index() {
    let (mut cpu, mut bus) = program(&[]);
    for (position, byte) in bus.bytes.iter_mut().enumerate() {
        *byte = if position & 1 == 0 { 0xdd } else { 0xfd };
    }
    cpu.regs.ix = 0x8000;
    assert_eq!(cpu.step(&mut bus), 65_536 * 4);
    assert!(cpu.instruction_pending());
    assert_eq!(cpu.regs.pc, 0);
    assert_eq!(cpu.regs.r, 0);
    assert_eq!(cpu.m1_cycles_last_step(), 65_536);
    bus.bytes[..3].copy_from_slice(&[0x21, 0x34, 0x12]);
    assert_eq!(cpu.step(&mut bus), 10);
    assert!(!cpu.instruction_pending());
    assert_eq!(cpu.regs.ix, 0x8000);
    assert_eq!(cpu.regs.iy, 0x1234);
    assert_eq!(cpu.regs.pc, 3);
    assert_eq!(cpu.m1_cycles_last_step(), 1);
    assert_eq!(cpu.t_states, 65_536 * 4 + 10);
}

#[test]
fn prefix_continuation_preserves_q_and_defers_nmi_until_instruction_completes() {
    let (mut cpu, mut bus) = program(&[]);
    bus.bytes.fill(0xdd);
    cpu.regs.set_f(X | Y);
    cpu.iff1 = true;
    cpu.iff2 = true;
    cpu.step(&mut bus);
    cpu.request_nmi();
    // Complete the existing indexed instruction with SCF, whose undocumented
    // flags need Q from before the FIRST chunk, not the yielded boundary.
    bus.bytes[0] = 0x37;
    assert_eq!(cpu.step(&mut bus), 4);
    assert_eq!(cpu.regs.f(), C);
    assert_eq!(cpu.regs.pc, 1);
    assert!(cpu.iff1);
    assert_eq!(cpu.step(&mut bus), 11);
    assert_eq!(cpu.regs.pc, 0x66);
    assert_eq!(cpu.regs.wz, 0x66);
    assert!(!cpu.iff1);
    assert!(cpu.iff2);
}

#[test]
fn prefix_continuation_does_not_consume_ei_delay_or_accept_pending_irq() {
    let (mut cpu, mut bus) = program(&[0xfb]);
    cpu.im = 1;
    cpu.step(&mut bus);
    bus.bytes.fill(0xfd);
    cpu.set_irq(true, 0xff);
    assert_eq!(cpu.step(&mut bus), 65_536 * 4);
    assert!(cpu.instruction_pending());
    assert_eq!(cpu.ei_delay, 1);
    assert_eq!(cpu.regs.pc, 1);
    bus.bytes[1] = 0x00;
    assert_eq!(cpu.step(&mut bus), 4);
    assert!(!cpu.instruction_pending());
    assert_eq!(cpu.ei_delay, 0);
    assert_eq!(cpu.regs.pc, 2);
    assert_eq!(cpu.step(&mut bus), 13);
    assert_eq!(cpu.regs.pc, 0x38);
}

#[test]
fn im0_prefix_continuation_charges_acknowledge_exactly_once() {
    let (mut cpu, mut bus) = program(&[]);
    bus.bytes.fill(0xdd);
    cpu.iff1 = true;
    cpu.set_irq(true, 0xfd);
    assert_eq!(cpu.step(&mut bus), 65_536 * 4 + 2);
    assert!(cpu.instruction_pending());
    assert_eq!(cpu.regs.pc, 0xffff);
    assert_eq!(cpu.m1_cycles_last_step(), 65_535);
    bus.bytes[0xffff] = 0x21;
    bus.bytes[0] = 0x78;
    bus.bytes[1] = 0x56;
    assert_eq!(cpu.step(&mut bus), 10);
    assert_eq!(cpu.regs.ix, 0x5678); // Last memory DD replaces supplied FD.
    assert_eq!(cpu.regs.iy, 0);
    assert_eq!(cpu.t_states, 65_536 * 4 + 2 + 10);
}

#[test]
fn ld_a_i_race_clears_parity_only_when_an_irq_is_actually_accepted_next() {
    for load in [0x57, 0x5f] {
        let (mut cpu, mut bus) = program(&[0xed, load, 0x00]);
        cpu.iff1 = true;
        cpu.iff2 = true;
        cpu.im = 1;
        cpu.step(&mut bus);
        assert_eq!(cpu.regs.f() & PV, PV);
        cpu.set_irq(true, 0xff);
        assert_eq!(cpu.step(&mut bus), 13);
        assert_eq!(cpu.regs.f() & PV, 0);
        assert_eq!(cpu.regs.q, 0);

        let (mut cpu, mut bus) = program(&[0xed, load, 0x00]);
        cpu.iff2 = true; // IRQ cannot be accepted with IFF1 clear.
        cpu.set_irq(true, 0xff);
        cpu.step(&mut bus);
        assert_eq!(cpu.regs.f() & PV, PV);
        cpu.step(&mut bus);
        assert_eq!(cpu.regs.f() & PV, PV);
        // A later IRQ after a DIFFERENT instruction cannot retroactively
        // trigger the earlier special-load race.
        cpu.iff1 = true;
        cpu.step(&mut bus);
        assert_eq!(cpu.regs.f() & PV, PV);
    }
}

#[test]
fn halt_and_nmi_perform_their_real_ignored_memory_reads() {
    struct SideEffects {
        ram: FlatMemory,
        reads: Vec<u16>,
    }
    impl Bus for SideEffects {
        fn read(&mut self, a: u16) -> u8 {
            self.reads.push(a);
            self.ram.read(a)
        }
        fn write(&mut self, a: u16, v: u8) {
            self.ram.write(a, v);
        }
    }
    let (mut cpu, ram) = program(&[0x76, 0xc7]);
    let mut bus = SideEffects { ram, reads: vec![] };
    cpu.step(&mut bus);
    bus.reads.clear();
    assert_eq!(cpu.step(&mut bus), 4);
    assert_eq!(bus.reads, [1]);
    assert_eq!(cpu.regs.pc, 1);
    assert_eq!(cpu.regs.sp, 0xffff); // C7 was read but not executed.
    bus.reads.clear();
    cpu.request_nmi();
    assert_eq!(cpu.step(&mut bus), 11);
    assert_eq!(bus.reads, [1]);
    assert_eq!(cpu.m1_cycles_last_step(), 0);
}

#[test]
fn nested_nmi_preserves_iff2_instead_of_overwriting_it_with_cleared_iff1() {
    let (mut cpu, mut bus) = program(&[]);
    cpu.iff1 = true;
    cpu.iff2 = true;
    cpu.request_nmi();
    cpu.step(&mut bus);
    assert!(!cpu.iff1);
    assert!(cpu.iff2);
    cpu.request_nmi();
    cpu.step(&mut bus);
    assert!(!cpu.iff1);
    assert!(cpu.iff2);
}
