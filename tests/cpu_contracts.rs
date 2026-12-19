//! Independent instruction and bus contracts; all timing values are bare Z80 T-states.

use sony_msx::bus::Bus;
use sony_msx::cpu::Cpu;
use sony_msx::cpu::registers::{C, H, N, PV, S, X, Y, Z};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Access {
    Read(u16, u8),
    Write(u16, u8),
    Input(u16, u8),
    Output(u16, u8),
}

struct RecordingBus {
    bytes: Box<[u8; 65536]>,
    input: u8,
    events: Vec<Access>,
}

impl Default for RecordingBus {
    fn default() -> Self {
        Self {
            bytes: Box::new([0; 65536]),
            input: 0xff,
            events: Vec::new(),
        }
    }
}

impl RecordingBus {
    fn load(&mut self, address: u16, bytes: &[u8]) {
        for (offset, byte) in bytes.iter().enumerate() {
            self.bytes[address.wrapping_add(offset as u16) as usize] = *byte;
        }
    }
}

impl Bus for RecordingBus {
    fn read(&mut self, address: u16) -> u8 {
        let value = self.bytes[address as usize];
        self.events.push(Access::Read(address, value));
        value
    }
    fn write(&mut self, address: u16, value: u8) {
        self.events.push(Access::Write(address, value));
        self.bytes[address as usize] = value;
    }
    fn input(&mut self, port: u16) -> u8 {
        self.events.push(Access::Input(port, self.input));
        self.input
    }
    fn output(&mut self, port: u16, value: u8) {
        self.events.push(Access::Output(port, value));
    }
}

fn fixture(program: &[u8]) -> (Cpu, RecordingBus) {
    let mut cpu = Cpu::new();
    cpu.regs.bc = 0x8123;
    cpu.regs.de = 0x4567;
    cpu.regs.hl = 0x9000;
    cpu.regs.af = 0x9821;
    cpu.regs.ix = 0x2801;
    cpu.regs.iy = 0x3801;
    cpu.regs.sp = 0xa000;
    cpu.regs.wz = 0x2800;
    let mut bus = RecordingBus::default();
    bus.load(0, program);
    bus.bytes[0x9000] = 0xdb;
    (cpu, bus)
}

fn register(cpu: &Cpu, code: u8) -> u8 {
    match code {
        0 => cpu.regs.b(),
        1 => cpu.regs.c(),
        2 => cpu.regs.d(),
        3 => cpu.regs.e(),
        4 => cpu.regs.h(),
        5 => cpu.regs.l(),
        7 => cpu.regs.a(),
        _ => panic!("code 6 selects memory"),
    }
}

fn parity_flag(byte: u8) -> u8 {
    let bits: u8 = (0..8).map(|bit| (byte >> bit) & 1).sum();
    if bits.is_multiple_of(2) { PV } else { 0 }
}

fn shift_result(op: u8, value: u8, carry: u8) -> (u8, u8) {
    let wide = u16::from(value);
    match op {
        0 => (((wide * 2) % 256 + wide / 128) as u8, value / 128),
        1 => ((value / 2 + value % 2 * 128), value % 2),
        2 => (((wide * 2) % 256 + u16::from(carry)) as u8, value / 128),
        3 => ((value / 2 + carry * 128), value % 2),
        4 => (((wide * 2) % 256) as u8, value / 128),
        5 => ((value / 2 + value / 128 * 128), value % 2),
        6 => (((wide * 2) % 256 + 1) as u8, value / 128),
        7 => (value / 2, value % 2),
        _ => unreachable!(),
    }
}

fn cb_flags(op: u8, input: u8, output: u8, xy_source: u8, carry_out: u8) -> u8 {
    match op >> 6 {
        0 => {
            (output & (S | X | Y))
                | if output == 0 { Z } else { 0 }
                | parity_flag(output)
                | carry_out
        }
        1 => {
            let bit = (op >> 3) & 7;
            let is_set = input & (1 << bit) != 0;
            C | H
                | (xy_source & (X | Y))
                | if !is_set { Z | PV } else { 0 }
                | if bit == 7 && is_set { S } else { 0 }
        }
        _ => 0x21, // RES and SET preserve F, including undocumented bits.
    }
}

#[test]
fn every_cb_opcode_routes_its_operand_and_has_documented_timing() {
    for op in 0..=255u8 {
        let (mut cpu, mut bus) = fixture(&[0xcb, op]);
        cpu.regs.r = 0xfe;
        let code = op & 7;
        let old = if code == 6 {
            bus.bytes[0x9000]
        } else {
            register(&cpu, code)
        };
        let (result, carry) = match op >> 6 {
            0 => shift_result((op >> 3) & 7, old, 1),
            1 => (old, 0),
            2 => (old & !(1 << ((op >> 3) & 7)), 0),
            _ => (old | (1 << ((op >> 3) & 7)), 0),
        };
        let xy = if code == 6 { 0x28 } else { old };
        let cycles = cpu.step(&mut bus);
        assert_eq!(
            cycles,
            if code == 6 {
                if op >> 6 == 1 { 12 } else { 15 }
            } else {
                8
            },
            "CB {op:02X}"
        );
        assert_eq!(cpu.regs.pc, 2);
        assert_eq!(cpu.regs.r, 0x80);
        assert_eq!(cpu.m1_cycles_last_step(), 2);
        assert_eq!(
            cpu.regs.f(),
            cb_flags(op, old, result, xy, carry),
            "CB {op:02X}"
        );
        assert_eq!(
            if code == 6 {
                bus.bytes[0x9000]
            } else {
                register(&cpu, code)
            },
            result,
            "CB {op:02X}"
        );
        if op >> 6 == 1 {
            assert!(
                !bus.events
                    .iter()
                    .any(|event| matches!(event, Access::Write(_, _)))
            );
        }
        assert_eq!(cpu.regs.q, if op >> 6 < 2 { cpu.regs.f() } else { 0 });
    }
}

#[test]
fn every_ddcb_and_fdcb_opcode_uses_displacement_and_real_register_destinations() {
    for prefix in [0xdd, 0xfd] {
        for op in 0..=255u8 {
            let (mut cpu, mut bus) = fixture(&[prefix, 0xcb, 0xfe, op]);
            let index = if prefix == 0xdd {
                cpu.regs.ix
            } else {
                cpu.regs.iy
            };
            let address = index - 2;
            bus.bytes[address as usize] = 0x81;
            let original_hl = cpu.regs.hl;
            let (result, carry) = match op >> 6 {
                0 => shift_result((op >> 3) & 7, 0x81, 1),
                1 => (0x81, 0),
                2 => (0x81 & !(1 << ((op >> 3) & 7)), 0),
                _ => (0x81 | (1 << ((op >> 3) & 7)), 0),
            };
            assert_eq!(
                cpu.step(&mut bus),
                if op >> 6 == 1 { 20 } else { 23 },
                "{prefix:02X} CB FE {op:02X}"
            );
            assert_eq!(cpu.regs.pc, 4);
            assert_eq!(cpu.regs.r, 2);
            assert_eq!(
                cpu.m1_cycles_last_step(),
                2,
                "DD/FD-CB final opcode is not an M1 fetch"
            );
            assert_eq!(cpu.regs.wz, address);
            assert_eq!(bus.bytes[address as usize], result);
            assert_eq!(
                cpu.regs.f(),
                cb_flags(op, 0x81, result, (address >> 8) as u8, carry)
            );
            assert_eq!(
                if prefix == 0xdd {
                    cpu.regs.ix
                } else {
                    cpu.regs.iy
                },
                index
            );
            if op >> 6 == 1 {
                assert_eq!(cpu.regs.hl, original_hl);
                assert!(
                    !bus.events
                        .iter()
                        .any(|event| matches!(event, Access::Write(_, _)))
                );
            } else if op & 7 != 6 {
                assert_eq!(register(&cpu, op & 7), result);
            }
        }
    }
}

#[test]
fn every_ed_opcode_has_a_defined_timing_including_aliases_and_holes() {
    let mut timing = [8u32; 256];
    for op in [
        0x40, 0x48, 0x50, 0x58, 0x60, 0x68, 0x70, 0x78, 0x41, 0x49, 0x51, 0x59, 0x61, 0x69, 0x71,
        0x79,
    ] {
        timing[op] = 12;
    }
    for op in [0x42, 0x4a, 0x52, 0x5a, 0x62, 0x6a, 0x72, 0x7a] {
        timing[op] = 15;
    }
    for op in [0x43, 0x4b, 0x53, 0x5b, 0x63, 0x6b, 0x73, 0x7b] {
        timing[op] = 20;
    }
    for op in [0x45, 0x4d, 0x55, 0x5d, 0x65, 0x6d, 0x75, 0x7d] {
        timing[op] = 14;
    }
    for op in [0x47, 0x4f, 0x57, 0x5f] {
        timing[op] = 9;
    }
    for op in [0x67, 0x6f] {
        timing[op] = 18;
    }
    for op in [
        0xa0, 0xa1, 0xa2, 0xa3, 0xa8, 0xa9, 0xaa, 0xab, 0xb2, 0xb3, 0xba, 0xbb,
    ] {
        timing[op] = 16;
    }
    for op in [0xb0, 0xb1, 0xb8, 0xb9] {
        timing[op] = 21;
    }
    for op in 0..=255u8 {
        let (mut cpu, mut bus) = fixture(&[0xed, op, 0x00, 0x80]);
        cpu.regs.bc = 0x0101; // I/O ends; transfer/compare repeat once.
        bus.bytes[0x9000] = 0x11;
        assert_eq!(cpu.step(&mut bus), timing[op as usize], "ED {op:02X}");
        assert_eq!(cpu.m1_cycles_last_step(), 2, "ED {op:02X}");
        // LD R,A intentionally replaces R after its two opcode fetches.
        if op != 0x4f {
            assert_eq!(cpu.regs.r, 2, "ED {op:02X}");
        }
    }
}

#[test]
fn repeated_index_prefixes_charge_every_fetch_but_only_the_last_selects_index() {
    let (mut cpu, mut bus) = fixture(&[0xdd, 0xfd, 0xdd, 0xfd, 0x21, 0x34, 0x12]);
    assert_eq!(cpu.step(&mut bus), 26);
    assert_eq!(cpu.regs.iy, 0x1234);
    assert_eq!(cpu.regs.ix, 0x2801);
    assert_eq!(cpu.regs.hl, 0x9000);
    assert_eq!(cpu.regs.r, 5);
    assert_eq!(cpu.regs.pc, 7);
    assert_eq!(cpu.m1_cycles_last_step(), 5);
}

#[test]
fn index_prefixes_are_ignored_by_ed_and_exchange_de_hl() {
    let (mut cpu, mut bus) = fixture(&[0xdd, 0xeb, 0xfd, 0xed, 0x4b, 0x00, 0x80]);
    assert_eq!(cpu.step(&mut bus), 8);
    assert_eq!(
        (cpu.regs.de, cpu.regs.hl, cpu.regs.ix),
        (0x9000, 0x4567, 0x2801)
    );
    bus.bytes[0x8000] = 0xcd;
    bus.bytes[0x8001] = 0xab;
    assert_eq!(cpu.step(&mut bus), 24);
    assert_eq!(cpu.regs.bc, 0xabcd);
    assert_eq!(cpu.regs.iy, 0x3801);
    assert_eq!(cpu.m1_cycles_last_step(), 3);
}

#[test]
fn indexed_memory_ld_h_l_use_real_h_l_but_register_only_forms_use_index_halves() {
    for prefix in [0xdd, 0xfd] {
        let (mut cpu, mut bus) = fixture(&[prefix, 0x66, 0xff, prefix, 0x75, 0x01, prefix, 0x65]);
        let index = if prefix == 0xdd {
            cpu.regs.ix
        } else {
            cpu.regs.iy
        };
        bus.bytes[(index - 1) as usize] = 0xab;
        assert_eq!(cpu.step(&mut bus), 19); // LD H,(IX/IY-1)
        assert_eq!(cpu.regs.hl, 0xab00);
        assert_eq!(
            if prefix == 0xdd {
                cpu.regs.ix
            } else {
                cpu.regs.iy
            },
            index
        );
        assert_eq!(cpu.step(&mut bus), 19); // LD (IX/IY+1),L
        assert_eq!(bus.bytes[(index + 1) as usize], 0);
        assert_eq!(cpu.step(&mut bus), 8); // LD IXH,IXL / IYH,IYL
        assert_eq!(
            if prefix == 0xdd {
                cpu.regs.ix
            } else {
                cpu.regs.iy
            },
            0x0101
        );
        assert_eq!(cpu.regs.hl, 0xab00);
    }
}

#[test]
fn opcode_immediate_and_index_displacements_wrap_at_address_space_end() {
    let (mut cpu, mut bus) = fixture(&[]);
    cpu.regs.pc = 0xffff;
    bus.load(0xffff, &[0xdd, 0x36, 0xff, 0x5a]);
    cpu.regs.ix = 0;
    assert_eq!(cpu.step(&mut bus), 19);
    assert_eq!(cpu.regs.pc, 3);
    assert_eq!(cpu.regs.wz, 0xffff);
    assert_eq!(bus.bytes[0xffff], 0x5a);
    assert_eq!(
        bus.events,
        vec![
            Access::Read(0xffff, 0xdd),
            Access::Read(0, 0x36),
            Access::Read(1, 0xff),
            Access::Read(2, 0x5a),
            Access::Write(0xffff, 0x5a)
        ]
    );
}

#[test]
fn calls_push_high_then_low_and_returns_pop_low_then_high_with_wrapping_sp() {
    let (mut cpu, mut bus) = fixture(&[0xcd, 0x34, 0x12]);
    cpu.regs.sp = 0;
    assert_eq!(cpu.step(&mut bus), 17);
    assert_eq!(
        bus.events,
        vec![
            Access::Read(0, 0xcd),
            Access::Read(1, 0x34),
            Access::Read(2, 0x12),
            Access::Write(0xffff, 0),
            Access::Write(0xfffe, 3)
        ]
    );
    assert_eq!(
        (cpu.regs.pc, cpu.regs.sp, cpu.regs.wz),
        (0x1234, 0xfffe, 0x1234)
    );
    bus.events.clear();
    bus.bytes[0x1234] = 0xc9;
    assert_eq!(cpu.step(&mut bus), 10);
    assert_eq!(
        bus.events,
        vec![
            Access::Read(0x1234, 0xc9),
            Access::Read(0xfffe, 3),
            Access::Read(0xffff, 0)
        ]
    );
    assert_eq!((cpu.regs.pc, cpu.regs.sp, cpu.regs.wz), (3, 0, 3));
}

#[test]
fn exchange_stack_reads_low_high_then_writes_high_low_even_across_wrap() {
    for prefix in [None, Some(0xdd), Some(0xfd)] {
        let (mut cpu, mut bus) = fixture(&[]);
        cpu.regs.pc = 0x2000;
        cpu.regs.sp = 0xffff;
        cpu.regs.hl = 0x1234;
        cpu.regs.ix = 0x1234;
        cpu.regs.iy = 0x1234;
        let mut expected = Vec::new();
        if let Some(prefix) = prefix {
            bus.load(0x2000, &[prefix, 0xe3]);
            expected.extend([Access::Read(0x2000, prefix), Access::Read(0x2001, 0xe3)]);
        } else {
            bus.load(0x2000, &[0xe3]);
            expected.push(Access::Read(0x2000, 0xe3));
        }
        bus.bytes[0xffff] = 0x78;
        bus.bytes[0] = 0x56;
        expected.extend([
            Access::Read(0xffff, 0x78),
            Access::Read(0, 0x56),
            Access::Write(0, 0x12),
            Access::Write(0xffff, 0x34),
        ]);
        assert_eq!(cpu.step(&mut bus), if prefix.is_some() { 23 } else { 19 });
        assert_eq!(bus.events, expected);
        assert_eq!(cpu.regs.sp, 0xffff);
        assert_eq!(cpu.regs.wz, 0x5678);
        assert_eq!(
            match prefix {
                None => cpu.regs.hl,
                Some(0xdd) => cpu.regs.ix,
                _ => cpu.regs.iy,
            },
            0x5678
        );
    }
}

#[test]
fn im2_pushes_pc_before_reading_a_vector_that_aliases_the_stack() {
    let (mut cpu, mut bus) = fixture(&[]);
    cpu.regs.pc = 0x1234;
    cpu.regs.sp = 0x2002;
    cpu.regs.i = 0x20;
    cpu.regs.r = 0xff;
    cpu.im = 2;
    cpu.iff1 = true;
    cpu.iff2 = true;
    bus.load(0x2000, &[0xcd, 0xab]);
    cpu.set_irq(true, 0);
    assert_eq!(cpu.step(&mut bus), 19);
    assert_eq!(
        bus.events,
        vec![
            Access::Write(0x2001, 0x12),
            Access::Write(0x2000, 0x34),
            Access::Read(0x2000, 0x34),
            Access::Read(0x2001, 0x12)
        ]
    );
    assert_eq!(
        (cpu.regs.pc, cpu.regs.wz, cpu.regs.sp),
        (0x1234, 0x1234, 0x2000)
    );
    assert_eq!(cpu.regs.r, 0x80);
    assert_eq!(
        cpu.m1_cycles_last_step(),
        0,
        "acknowledge refresh does not incur the MSX opcode-fetch wait"
    );
    assert!(!cpu.iff1 && !cpu.iff2);
}

#[test]
fn im2_vector_high_byte_wraps_from_ffff_to_zero() {
    let (mut cpu, mut bus) = fixture(&[]);
    cpu.regs.pc = 0x1234;
    cpu.regs.sp = 0x9000;
    cpu.regs.i = 0xff;
    cpu.im = 2;
    cpu.iff1 = true;
    bus.bytes[0xffff] = 0x78;
    bus.bytes[0] = 0x56;
    cpu.set_irq(true, 0xff);
    assert_eq!(cpu.step(&mut bus), 19);
    assert_eq!((cpu.regs.pc, cpu.regs.wz), (0x5678, 0x5678));
    assert_eq!(
        bus.events,
        vec![
            Access::Write(0x8fff, 0x12),
            Access::Write(0x8ffe, 0x34),
            Access::Read(0xffff, 0x78),
            Access::Read(0, 0x56)
        ]
    );
}

#[test]
fn im0_supplied_opcode_does_not_fetch_or_advance_pc_for_the_acknowledge_byte() {
    let (mut cpu, mut bus) = fixture(&[]);
    cpu.regs.pc = 0x2000;
    cpu.regs.r = 0x7f;
    cpu.im = 0;
    cpu.iff1 = true;
    bus.load(0x2000, &[0x34, 0x12]);
    cpu.set_irq(true, 0xc3); // Device supplies JP, memory supplies its operands.
    assert_eq!(cpu.step(&mut bus), 12);
    assert_eq!(cpu.regs.pc, 0x1234);
    assert_eq!(cpu.regs.r, 0);
    assert_eq!(cpu.m1_cycles_last_step(), 0);
    assert_eq!(
        bus.events,
        vec![Access::Read(0x2000, 0x34), Access::Read(0x2001, 0x12)]
    );
}

#[test]
fn each_ei_defers_irq_through_its_following_instruction_and_halt_can_be_that_instruction() {
    let (mut cpu, mut bus) = fixture(&[0xfb, 0xfb, 0x00]);
    cpu.im = 1;
    cpu.set_irq(true, 0xff);
    assert_eq!(cpu.step(&mut bus), 4);
    assert_eq!(cpu.step(&mut bus), 4);
    assert_eq!(cpu.regs.pc, 2);
    assert_eq!(cpu.step(&mut bus), 4);
    assert_eq!(cpu.regs.pc, 3);
    assert_eq!(cpu.step(&mut bus), 13);
    assert_eq!(cpu.regs.pc, 0x38);

    let (mut cpu, mut bus) = fixture(&[0xfb, 0x76]);
    cpu.im = 1;
    cpu.set_irq(true, 0xff);
    assert_eq!(cpu.step(&mut bus), 4);
    assert_eq!(cpu.step(&mut bus), 4);
    assert!(cpu.halted);
    assert_eq!(cpu.regs.pc, 2);
    assert_eq!(cpu.step(&mut bus), 13);
    assert!(!cpu.halted);
    assert_eq!(cpu.regs.pc, 0x38);
    assert_eq!(bus.bytes[cpu.regs.sp as usize], 2);
}

#[test]
fn di_in_the_ei_delay_slot_cancels_maskable_acceptance() {
    let (mut cpu, mut bus) = fixture(&[0xfb, 0xf3, 0x00]);
    cpu.set_irq(true, 0xff);
    for expected_pc in [1, 2, 3] {
        assert_eq!(cpu.step(&mut bus), 4);
        assert_eq!(cpu.regs.pc, expected_pc);
    }
    assert!(!cpu.iff1 && !cpu.iff2);
}

#[test]
fn nmi_has_priority_preserves_iff2_and_ticks_refresh_without_an_opcode_wait() {
    let (mut cpu, mut bus) = fixture(&[]);
    cpu.regs.pc = 0x1234;
    cpu.regs.r = 0xff;
    cpu.regs.wz = 0x5678;
    cpu.iff1 = true;
    cpu.iff2 = true;
    cpu.im = 1;
    cpu.set_irq(true, 0xff);
    cpu.request_nmi();
    assert_eq!(cpu.step(&mut bus), 11);
    assert_eq!(cpu.regs.pc, 0x66);
    assert_eq!(cpu.regs.r, 0x80);
    assert_eq!(cpu.regs.wz, 0x0066);
    assert_eq!(cpu.m1_cycles_last_step(), 0);
    assert!(!cpu.iff1 && cpu.iff2);
    assert_eq!(
        bus.events,
        vec![
            Access::Read(0x1234, 0),
            Access::Write(0x9fff, 0x12),
            Access::Write(0x9ffe, 0x34),
        ]
    );
    bus.load(0x66, &[0xed, 0x45]); // RETN restores IFF1 from IFF2.
    assert_eq!(cpu.step(&mut bus), 14);
    assert_eq!(cpu.regs.pc, 0x1234);
    assert!(cpu.iff1 && cpu.iff2);
}

#[test]
fn halt_idle_cycles_keep_pc_stationary_and_preserve_the_high_refresh_bit() {
    let (mut cpu, mut bus) = fixture(&[0x76]);
    cpu.regs.r = 0xfe;
    assert_eq!(cpu.step(&mut bus), 4);
    assert_eq!(cpu.regs.r, 0xff);
    assert!(cpu.halted);
    assert_eq!(cpu.regs.pc, 1);
    assert_eq!(cpu.step(&mut bus), 4);
    assert_eq!(cpu.regs.r, 0x80);
    assert_eq!(cpu.regs.pc, 1);
    assert_eq!(cpu.m1_cycles_last_step(), 1);
    assert_eq!(cpu.t_states, 8);
}

#[test]
fn q_latch_distinguishes_a_flag_write_from_an_intervening_nop() {
    let (mut cpu, mut bus) = fixture(&[0x37, 0x00, 0x37, 0x37]);
    cpu.regs.af = 0x0028;
    cpu.regs.q = 0;
    assert_eq!(cpu.step(&mut bus), 4);
    assert_eq!((cpu.regs.f(), cpu.regs.q), (0x29, 0x29));
    assert_eq!(cpu.step(&mut bus), 4);
    assert_eq!((cpu.regs.f(), cpu.regs.q), (0x29, 0));
    assert_eq!(cpu.step(&mut bus), 4);
    assert_eq!((cpu.regs.f(), cpu.regs.q), (0x29, 0x29));
    assert_eq!(cpu.step(&mut bus), 4);
    assert_eq!((cpu.regs.f(), cpu.regs.q), (C, C));
}

#[test]
fn immediate_io_uses_old_a_for_port_high_byte_and_distinct_wz_wrap_rules() {
    let (mut cpu, mut bus) = fixture(&[0xd3, 0xff, 0xdb, 0xff]);
    cpu.regs.af = 0x12a5;
    bus.input = 0x34;
    assert_eq!(cpu.step(&mut bus), 11);
    assert_eq!(cpu.regs.wz, 0x1200);
    assert_eq!(bus.events.last(), Some(&Access::Output(0x12ff, 0x12)));
    assert_eq!(cpu.step(&mut bus), 11);
    assert_eq!(cpu.regs.a(), 0x34);
    assert_eq!(cpu.regs.f(), 0xa5, "IN A,(n) leaves every flag unchanged");
    assert_eq!(cpu.regs.wz, 0x1300);
    assert_eq!(bus.events.last(), Some(&Access::Input(0x12ff, 0x34)));
}

#[test]
fn block_io_uses_original_b_for_input_and_decremented_b_for_output() {
    let (mut cpu, mut bus) = fixture(&[0xed, 0xa2, 0xed, 0xa3]); // INI ; OUTI
    cpu.regs.bc = 0x0298;
    cpu.regs.hl = 0x9000;
    bus.input = 0x5a;
    assert_eq!(cpu.step(&mut bus), 16);
    assert!(bus.events.contains(&Access::Input(0x0298, 0x5a)));
    assert_eq!(cpu.regs.bc, 0x0198);
    assert_eq!(bus.bytes[0x9000], 0x5a);
    assert_eq!(cpu.regs.hl, 0x9001);
    bus.bytes[0x9001] = 0xa5;
    bus.events.clear();
    assert_eq!(cpu.step(&mut bus), 16);
    assert_eq!(
        bus.events,
        vec![
            Access::Read(2, 0xed),
            Access::Read(3, 0xa3),
            Access::Read(0x9001, 0xa5),
            Access::Output(0x0098, 0xa5)
        ]
    );
    assert_eq!(cpu.regs.bc, 0x0098);
    assert_eq!(cpu.regs.hl, 0x9002);
}

#[test]
fn ldir_repeats_one_transfer_per_step_and_terminates_at_the_next_instruction() {
    let (mut cpu, mut bus) = fixture(&[0xed, 0xb0, 0x00]);
    cpu.regs.bc = 2;
    cpu.regs.hl = 0x9000;
    cpu.regs.de = 0x8000;
    bus.load(0x9000, &[0x12, 0x34]);
    assert_eq!(cpu.step(&mut bus), 21);
    assert_eq!((cpu.regs.pc, cpu.regs.bc, cpu.regs.wz), (0, 1, 1));
    assert_eq!(bus.bytes[0x8000], 0x12);
    assert_eq!(cpu.step(&mut bus), 16);
    assert_eq!(
        (cpu.regs.pc, cpu.regs.bc, cpu.regs.hl, cpu.regs.de),
        (2, 0, 0x9002, 0x8002)
    );
    assert_eq!(bus.bytes[0x8001], 0x34);
    assert_eq!(cpu.regs.r, 4);
    assert_eq!(cpu.regs.f() & (H | N | PV), 0);
}

#[test]
fn conditional_calls_and_jumps_update_wz_even_when_the_branch_is_not_taken() {
    let (mut cpu, mut bus) = fixture(&[0xcc, 0x34, 0x12, 0xca, 0x78, 0x56]);
    cpu.regs.set_f(0); // CALL Z and JP Z both fail their condition.
    let sp = cpu.regs.sp;
    assert_eq!(cpu.step(&mut bus), 10);
    assert_eq!((cpu.regs.pc, cpu.regs.sp, cpu.regs.wz), (3, sp, 0x1234));
    assert_eq!(cpu.step(&mut bus), 10);
    assert_eq!((cpu.regs.pc, cpu.regs.sp, cpu.regs.wz), (6, sp, 0x5678));
    assert!(
        !bus.events
            .iter()
            .any(|event| matches!(event, Access::Write(_, _)))
    );
}

#[test]
fn nmos_ld_a_ir_loses_parity_only_when_the_following_boundary_accepts_irq() {
    for load in [0x57, 0x5f] {
        let (mut cpu, mut bus) = fixture(&[0xed, load, 0x00]);
        cpu.regs.i = 0x28;
        cpu.iff1 = true;
        cpu.iff2 = true;
        cpu.im = 1;
        assert_eq!(cpu.step(&mut bus), 9);
        assert_ne!(cpu.regs.f() & PV, 0);
        let before_irq = cpu.regs.f();
        // A device asserts IRQ after the load executed, before the next step.
        cpu.set_irq(true, 0xff);
        assert_eq!(cpu.step(&mut bus), 13);
        assert_eq!(cpu.regs.f(), before_irq & !PV);
        assert_eq!(cpu.regs.q, 0);

        let (mut cpu, mut bus) = fixture(&[0xed, load, 0x00]);
        cpu.iff1 = false;
        cpu.iff2 = true;
        cpu.im = 1;
        cpu.set_irq(true, 0xff);
        assert_eq!(cpu.step(&mut bus), 9);
        assert_ne!(
            cpu.regs.f() & PV,
            0,
            "pending but disabled IRQ cannot clear IFF2-derived P/V"
        );
        assert_eq!(cpu.step(&mut bus), 4); // NOP retires before interrupts become enabled.
        cpu.iff1 = true;
        assert_eq!(cpu.step(&mut bus), 13);
        assert_ne!(
            cpu.regs.f() & PV,
            0,
            "an intervening instruction ends the special-load race"
        );
    }
}

#[test]
fn bounded_prefix_chunks_preserve_q_and_defer_interrupts_until_the_opcode_retires() {
    let (mut cpu, mut bus) = fixture(&[]);
    bus.bytes.fill(0xdd);
    cpu.regs.af = 0x0028;
    cpu.regs.q = 0x28;
    assert_eq!(cpu.step(&mut bus), 262_144);
    assert!(cpu.instruction_pending());
    assert_eq!(cpu.regs.pc, 0);
    assert_eq!(cpu.m1_cycles_last_step(), 65_536);
    assert_eq!(cpu.regs.r, 0);
    cpu.iff1 = true;
    cpu.iff2 = true;
    cpu.im = 1;
    cpu.set_irq(true, 0xff);
    cpu.request_nmi();
    bus.bytes[0] = 0x37; // SCF belongs to the still-pending prefixed instruction.
    assert_eq!(cpu.step(&mut bus), 4);
    assert!(!cpu.instruction_pending());
    assert_eq!(cpu.regs.pc, 1);
    assert_eq!(
        cpu.regs.f(),
        C,
        "prefix chunks must not replace the previous instruction's Q latch"
    );
    assert_eq!(cpu.step(&mut bus), 11);
    assert_eq!(cpu.regs.pc, 0x66);
}

#[test]
fn prefix_chunk_scheduling_does_not_consume_an_ei_delay_slot() {
    let (mut cpu, mut bus) = fixture(&[0xfb]);
    cpu.im = 1;
    assert_eq!(cpu.step(&mut bus), 4);
    bus.bytes.fill(0xfd);
    cpu.set_irq(true, 0xff);
    assert_eq!(cpu.step(&mut bus), 262_144);
    assert!(cpu.instruction_pending());
    assert_eq!(cpu.regs.pc, 1);
    bus.bytes[1] = 0x00;
    assert_eq!(cpu.step(&mut bus), 4);
    assert!(!cpu.instruction_pending());
    assert_eq!(cpu.regs.pc, 2);
    assert_eq!(cpu.step(&mut bus), 13);
    assert_eq!(cpu.regs.pc, 0x38);
}
