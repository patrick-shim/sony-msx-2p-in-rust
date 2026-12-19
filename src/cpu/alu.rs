//! Zilog NMOS arithmetic and flag behavior. Timing and bus accesses live in the decoder.

use super::Cpu;
use super::registers::{C, H, N, PV, S, X, Y, Z};

pub(super) const fn parity(value: u8) -> bool {
    value.count_ones() & 1 == 0
}

pub(super) const fn szxy(value: u8) -> u8 {
    (value & (S | X | Y)) | if value == 0 { Z } else { 0 }
}

pub(super) const fn szpxy(value: u8) -> u8 {
    szxy(value) | if parity(value) { PV } else { 0 }
}

impl Cpu {
    pub(super) fn alu_inc8(&mut self, value: u8) -> u8 {
        let result = value.wrapping_add(1);
        let flags = (self.regs.f() & C)
            | szxy(result)
            | if value & 0x0f == 0x0f { H } else { 0 }
            | if value == 0x7f { PV } else { 0 };
        self.regs.set_f(flags);
        result
    }

    pub(super) fn alu_dec8(&mut self, value: u8) -> u8 {
        let result = value.wrapping_sub(1);
        let flags = (self.regs.f() & C)
            | N
            | szxy(result)
            | if value & 0x0f == 0 { H } else { 0 }
            | if value == 0x80 { PV } else { 0 };
        self.regs.set_f(flags);
        result
    }

    /// Opcode y field: ADD, ADC, SUB, SBC, AND, XOR, OR, CP.
    pub(super) fn alu_apply(&mut self, op: u8, operand: u8) {
        let a = self.regs.a();
        let carry = if op == 1 || op == 3 {
            self.regs.f() & C
        } else {
            0
        };
        let (result, flags) = match op {
            0 | 1 => {
                let sum = u16::from(a)
                    .wrapping_add(u16::from(operand))
                    .wrapping_add(u16::from(carry));
                let result = sum as u8;
                let flags = szxy(result)
                    | ((a ^ operand ^ result) & H)
                    | if (!(a ^ operand) & (a ^ result) & 0x80) != 0 {
                        PV
                    } else {
                        0
                    }
                    | if sum > 0xff { C } else { 0 };
                (result, flags)
            }
            2 | 3 | 7 => {
                let subtrahend = u16::from(operand).wrapping_add(u16::from(carry));
                let result = a.wrapping_sub(operand).wrapping_sub(carry);
                let xy = if op == 7 { operand } else { result } & (X | Y);
                let flags = (szxy(result) & !(X | Y))
                    | xy
                    | N
                    | ((a ^ operand ^ result) & H)
                    | if ((a ^ operand) & (a ^ result) & 0x80) != 0 {
                        PV
                    } else {
                        0
                    }
                    | if u16::from(a) < subtrahend { C } else { 0 };
                (result, flags)
            }
            4 => {
                let result = a & operand;
                (result, szpxy(result) | H)
            }
            5 => {
                let result = a ^ operand;
                (result, szpxy(result))
            }
            6 => {
                let result = a | operand;
                (result, szpxy(result))
            }
            _ => unreachable!("invalid Z80 ALU operation: {op}"),
        };
        if op != 7 {
            self.regs.set_a(result);
        }
        self.regs.set_f(flags);
    }

    pub(super) fn alu_add16(&mut self, base: u16, addend: u16) -> u16 {
        let sum = u32::from(base).wrapping_add(u32::from(addend));
        let result = sum as u16;
        let flags = (self.regs.f() & (S | Z | PV))
            | (((result >> 8) as u8) & (X | Y))
            | if (base ^ addend ^ result) & 0x1000 != 0 {
                H
            } else {
                0
            }
            | if sum > 0xffff { C } else { 0 };
        self.regs.set_f(flags);
        result
    }

    pub(super) fn alu_rotate_accumulator(&mut self, op: u8) {
        let a = self.regs.a();
        let carry = self.regs.f() & C;
        let (result, carry_out) = match op {
            0 => (a.rotate_left(1), a >> 7),
            1 => (a.rotate_right(1), a & 1),
            2 => (a.wrapping_shl(1) | carry, a >> 7),
            3 => ((a >> 1) | (carry << 7), a & 1),
            _ => unreachable!("invalid accumulator rotation: {op}"),
        };
        let flags = (self.regs.f() & (S | Z | PV)) | (result & (X | Y)) | carry_out;
        self.regs.set_a(result);
        self.regs.set_f(flags);
    }

    pub(super) fn alu_daa(&mut self) {
        let a = self.regs.a();
        let old_flags = self.regs.f();
        // NMOS behavior is defined for all A/N/H/C inputs, including invalid BCD.
        let correction = if old_flags & H != 0 || a & 0x0f > 9 {
            0x06
        } else {
            0
        } | if old_flags & C != 0 || a > 0x99 {
            0x60
        } else {
            0
        };
        let result = if old_flags & N != 0 {
            a.wrapping_sub(correction)
        } else {
            a.wrapping_add(correction)
        };
        let flags = szpxy(result)
            | (old_flags & N)
            | ((a ^ result) & H)
            | if old_flags & C != 0 || a > 0x99 { C } else { 0 };
        self.regs.set_a(result);
        self.regs.set_f(flags);
    }

    pub(super) fn alu_cpl(&mut self) {
        let result = !self.regs.a();
        let flags = (self.regs.f() & (S | Z | PV | C)) | (result & (X | Y)) | H | N;
        self.regs.set_a(result);
        self.regs.set_f(flags);
    }

    pub(super) fn alu_scf(&mut self) {
        let old_flags = self.regs.f();
        let xy = ((self.q_prev ^ old_flags) | self.regs.a()) & (X | Y);
        self.regs.set_f((old_flags & (S | Z | PV)) | xy | C);
    }

    pub(super) fn alu_ccf(&mut self) {
        let old_flags = self.regs.f();
        let xy = ((self.q_prev ^ old_flags) | self.regs.a()) & (X | Y);
        let carry_half = if old_flags & C != 0 { H } else { C };
        self.regs
            .set_f((old_flags & (S | Z | PV)) | xy | carry_half);
    }

    /// CB y field, including the undocumented SLL operation.
    pub(super) fn alu_shift_rotate(&mut self, op: u8, value: u8) -> u8 {
        let carry = self.regs.f() & C;
        let (result, carry_out) = match op {
            0 => (value.rotate_left(1), value >> 7),
            1 => (value.rotate_right(1), value & 1),
            2 => (value.wrapping_shl(1) | carry, value >> 7),
            3 => ((value >> 1) | (carry << 7), value & 1),
            4 => (value.wrapping_shl(1), value >> 7),
            5 => ((value >> 1) | (value & 0x80), value & 1),
            6 => (value.wrapping_shl(1) | 1, value >> 7),
            7 => (value >> 1, value & 1),
            _ => unreachable!("invalid CB shift/rotation: {op}"),
        };
        self.regs.set_f(szpxy(result) | carry_out);
        result
    }

    /// The decoder supplies the operand or WZ high byte for undocumented X/Y.
    pub(super) fn alu_bit(&mut self, bit: u8, value: u8, undoc_source: u8) {
        debug_assert!(bit < 8);
        let is_set = value & (1u8 << bit) != 0;
        let flags = (self.regs.f() & C)
            | H
            | (undoc_source & (X | Y))
            | if !is_set { Z | PV } else { 0 }
            | if bit == 7 && is_set { S } else { 0 };
        self.regs.set_f(flags);
    }

    pub(super) fn alu_adc16(&mut self, addend: u16) -> u16 {
        let hl = self.regs.hl;
        let carry = u32::from(self.regs.f() & C);
        let sum = u32::from(hl)
            .wrapping_add(u32::from(addend))
            .wrapping_add(carry);
        let result = sum as u16;
        let flags = (((result >> 8) as u8) & (S | X | Y))
            | if result == 0 { Z } else { 0 }
            | if (hl ^ addend ^ result) & 0x1000 != 0 {
                H
            } else {
                0
            }
            | if (!(hl ^ addend) & (hl ^ result) & 0x8000) != 0 {
                PV
            } else {
                0
            }
            | if sum > 0xffff { C } else { 0 };
        self.regs.set_f(flags);
        result
    }

    pub(super) fn alu_sbc16(&mut self, subtrahend: u16) -> u16 {
        let hl = self.regs.hl;
        let carry = self.regs.f() & C;
        let result = hl.wrapping_sub(subtrahend).wrapping_sub(u16::from(carry));
        let rhs = u32::from(subtrahend).wrapping_add(u32::from(carry));
        let flags = (((result >> 8) as u8) & (S | X | Y))
            | N
            | if result == 0 { Z } else { 0 }
            | if (hl ^ subtrahend ^ result) & 0x1000 != 0 {
                H
            } else {
                0
            }
            | if ((hl ^ subtrahend) & (hl ^ result) & 0x8000) != 0 {
                PV
            } else {
                0
            }
            | if u32::from(hl) < rhs { C } else { 0 };
        self.regs.set_f(flags);
        result
    }

    pub(super) fn alu_neg(&mut self) {
        let a = self.regs.a();
        let result = 0u8.wrapping_sub(a);
        let flags = szxy(result)
            | N
            | if a & 0x0f != 0 { H } else { 0 }
            | if a == 0x80 { PV } else { 0 }
            | if a != 0 { C } else { 0 };
        self.regs.set_a(result);
        self.regs.set_f(flags);
    }

    pub(super) fn ld_a_ir(&mut self, value: u8) {
        self.regs.set_a(value);
        let flags = (self.regs.f() & C)
            | szxy(value)
            // IRQ acceptance owns the NMOS race fixup; a pending IRQ alone
            // must not change the flags of an instruction that completes.
            | if self.iff2 { PV } else { 0 };
        self.regs.set_f(flags);
    }

    pub(super) fn io_in_flags(&mut self, data: u8) {
        self.regs.set_f((self.regs.f() & C) | szpxy(data));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expected_szxy(value: u8) -> u8 {
        let mut flags = value & 0xa8;
        if value == 0 {
            flags |= 0x40;
        }
        flags
    }

    fn expected_parity(value: u8) -> u8 {
        let mut ones = 0;
        for bit in 0..8 {
            ones += (value >> bit) & 1;
        }
        if ones % 2 == 0 { 0x04 } else { 0 }
    }

    #[test]
    fn all_binary_arithmetic_inputs_match_signed_and_nibble_arithmetic() {
        let mut cpu = Cpu::default();
        for op in [0, 1, 2, 3, 7] {
            for a in 0..=255u16 {
                for operand in 0..=255u16 {
                    for old_carry in 0..=1u8 {
                        let carry = if op == 1 || op == 3 {
                            i32::from(old_carry)
                        } else {
                            0
                        };
                        let subtract = op == 2 || op == 3 || op == 7;
                        let binary = if subtract {
                            i32::from(a) - i32::from(operand) - carry
                        } else {
                            i32::from(a) + i32::from(operand) + carry
                        };
                        let signed_a = i32::from(a as u8 as i8);
                        let signed_b = i32::from(operand as u8 as i8);
                        let signed = if subtract {
                            signed_a - signed_b - carry
                        } else {
                            signed_a + signed_b + carry
                        };
                        let nibble = if subtract {
                            i32::from(a & 15) - i32::from(operand & 15) - carry
                        } else {
                            i32::from(a & 15) + i32::from(operand & 15) + carry
                        };
                        let result = binary as u8;
                        let mut flags = expected_szxy(result);
                        if op == 7 {
                            flags = (flags & !(X | Y)) | (operand as u8 & (X | Y));
                        }
                        if subtract {
                            flags |= N;
                        }
                        if !(0..=15).contains(&nibble) {
                            flags |= H;
                        }
                        if !(-128..=127).contains(&signed) {
                            flags |= PV;
                        }
                        if !(0..=255).contains(&binary) {
                            flags |= C;
                        }
                        cpu.regs.set_a(a as u8);
                        cpu.regs.set_f(0xfe | old_carry);
                        cpu.alu_apply(op, operand as u8);
                        assert_eq!(
                            cpu.regs.a(),
                            if op == 7 { a as u8 } else { result },
                            "op={op}, a={a}, b={operand}, c={old_carry}"
                        );
                        assert_eq!(
                            cpu.regs.f(),
                            flags,
                            "op={op}, a={a}, b={operand}, c={old_carry}"
                        );
                        assert_eq!(cpu.regs.q, flags);
                    }
                }
            }
        }
    }

    #[test]
    fn all_logical_inputs_have_result_parity_and_and_half_carry() {
        let mut cpu = Cpu::default();
        for a in 0..=255u16 {
            for b in 0..=255u16 {
                for op in 4..=6 {
                    let result = match op {
                        4 => a & b,
                        5 => a ^ b,
                        _ => a | b,
                    } as u8;
                    cpu.regs.set_a(a as u8);
                    cpu.regs.set_f(0xff);
                    cpu.alu_apply(op, b as u8);
                    assert_eq!(cpu.regs.a(), result);
                    assert_eq!(
                        cpu.regs.f(),
                        expected_szxy(result)
                            | expected_parity(result)
                            | if op == 4 { H } else { 0 }
                    );
                }
            }
        }
    }

    #[test]
    fn increment_decrement_and_negate_cover_every_byte() {
        let mut cpu = Cpu::default();
        for value in 0..=255u16 {
            for carry in [0, C] {
                cpu.regs.set_f(0xfe | carry);
                let inc = cpu.alu_inc8(value as u8);
                assert_eq!(u16::from(inc), (value + 1) % 256);
                assert_eq!(
                    cpu.regs.f(),
                    expected_szxy(inc)
                        | carry
                        | if value % 16 == 15 { H } else { 0 }
                        | if value == 127 { PV } else { 0 }
                );
                cpu.regs.set_f(0xfe | carry);
                let dec = cpu.alu_dec8(value as u8);
                assert_eq!(i32::from(dec), (i32::from(value) + 255) % 256);
                assert_eq!(
                    cpu.regs.f(),
                    expected_szxy(dec)
                        | carry
                        | N
                        | if value % 16 == 0 { H } else { 0 }
                        | if value == 128 { PV } else { 0 }
                );
            }
            cpu.regs.set_a(value as u8);
            cpu.regs.set_f(0xff);
            cpu.alu_neg();
            let neg = ((256 - value) % 256) as u8;
            assert_eq!(cpu.regs.a(), neg);
            assert_eq!(
                cpu.regs.f(),
                expected_szxy(neg)
                    | N
                    | if value % 16 != 0 { H } else { 0 }
                    | if value == 128 { PV } else { 0 }
                    | if value != 0 { C } else { 0 }
            );
        }
    }

    fn packed_bcd(value: u16) -> u8 {
        ((value / 10) * 16 + value % 10) as u8
    }

    #[test]
    fn decimal_adjust_addition_and_subtraction_cover_valid_bcd_pairs() {
        let mut cpu = Cpu::default();
        for lhs in 0..100u16 {
            for rhs in 0..100u16 {
                for carry in 0..=1i32 {
                    for subtract in [false, true] {
                        let a = i32::from(packed_bcd(lhs));
                        let b = i32::from(packed_bcd(rhs));
                        let raw = if subtract {
                            a - b - carry
                        } else {
                            a + b + carry
                        };
                        let decimal = if subtract {
                            i32::from(lhs) - i32::from(rhs) - carry
                        } else {
                            i32::from(lhs) + i32::from(rhs) + carry
                        };
                        let nibble = if subtract {
                            (a & 15) - (b & 15) - carry
                        } else {
                            (a & 15) + (b & 15) + carry
                        };
                        let old_flags = if subtract { N } else { 0 }
                            | if !(0..=15).contains(&nibble) { H } else { 0 }
                            | if !(0..=255).contains(&raw) { C } else { 0 };
                        cpu.regs.set_a(raw as u8);
                        cpu.regs.set_f(old_flags);
                        cpu.alu_daa();
                        let result = packed_bcd(decimal.rem_euclid(100) as u16);
                        let flags = expected_szxy(result)
                            | expected_parity(result)
                            | if subtract { N } else { 0 }
                            | (((raw as u8) ^ result) & H)
                            | if !(0..=99).contains(&decimal) { C } else { 0 };
                        assert_eq!(
                            (cpu.regs.a(), cpu.regs.f()),
                            (result, flags),
                            "{lhs} {} {rhs}, carry={carry}",
                            if subtract { '-' } else { '+' }
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn decimal_adjust_handles_nmos_invalid_bcd_inputs() {
        let mut cpu = Cpu::default();
        // These include subtract cases whose original low nibble is not BCD.
        for (a, flags, result, expected_flags) in [
            (0x9a, 0, 0x00, Z | H | PV | C),
            (0xa0, N, 0x40, N | C),
            (0x0a, N, 0x04, N),
            (0x00, N | H | C, 0x9a, S | X | H | N | PV | C),
            (0x15, H, 0x1b, X | PV),
        ] {
            cpu.regs.set_a(a);
            cpu.regs.set_f(flags);
            cpu.alu_daa();
            assert_eq!(
                (cpu.regs.a(), cpu.regs.f()),
                (result, expected_flags),
                "a={a:02x}, f={flags:02x}"
            );
        }
    }

    #[test]
    fn sixteen_bit_add_adc_sbc_cover_boundaries() {
        let mut cpu = Cpu::default();
        let values = [
            0u16, 1, 0x7ff, 0xfff, 0x1000, 0x27ff, 0x7ffe, 0x7fff, 0x8000, 0x8001, 0xefff, 0xfffe,
            0xffff,
        ];
        for lhs in values {
            for rhs in values {
                for carry in 0..=1i64 {
                    for subtract in [false, true] {
                        cpu.regs.hl = lhs;
                        cpu.regs.set_f(0xfe | carry as u8);
                        let binary = if subtract {
                            i64::from(lhs) - i64::from(rhs) - carry
                        } else {
                            i64::from(lhs) + i64::from(rhs) + carry
                        };
                        let signed = if subtract {
                            i64::from(lhs as i16) - i64::from(rhs as i16) - carry
                        } else {
                            i64::from(lhs as i16) + i64::from(rhs as i16) + carry
                        };
                        let nibble = if subtract {
                            i64::from(lhs & 0xfff) - i64::from(rhs & 0xfff) - carry
                        } else {
                            i64::from(lhs & 0xfff) + i64::from(rhs & 0xfff) + carry
                        };
                        let result = binary as u16;
                        let flags = ((result >> 8) as u8 & (S | X | Y))
                            | if result == 0 { Z } else { 0 }
                            | if subtract { N } else { 0 }
                            | if !(0..=0xfff).contains(&nibble) { H } else { 0 }
                            | if !(-32768..=32767).contains(&signed) {
                                PV
                            } else {
                                0
                            }
                            | if !(0..=65535).contains(&binary) { C } else { 0 };
                        let actual = if subtract {
                            cpu.alu_sbc16(rhs)
                        } else {
                            cpu.alu_adc16(rhs)
                        };
                        assert_eq!(
                            (actual, cpu.regs.f()),
                            (result, flags),
                            "lhs={lhs:04x}, rhs={rhs:04x}, carry={carry}, subtract={subtract}"
                        );
                    }
                }
                cpu.regs.set_f(0xff);
                let result = cpu.alu_add16(lhs, rhs);
                let sum = u32::from(lhs) + u32::from(rhs);
                assert_eq!(result, sum as u16);
                assert_eq!(
                    cpu.regs.f(),
                    S | Z
                        | PV
                        | ((result >> 8) as u8 & (X | Y))
                        | if u32::from(lhs & 0xfff) + u32::from(rhs & 0xfff) > 0xfff {
                            H
                        } else {
                            0
                        }
                        | if sum > 0xffff { C } else { 0 }
                );
            }
        }
    }

    #[test]
    fn shifts_rotates_and_bit_flags_cover_all_values() {
        let mut cpu = Cpu::default();
        for value in 0..=255u16 {
            for carry in 0..=1u16 {
                for op in 0..8 {
                    cpu.regs.set_f(0xfe | carry as u8);
                    let (result, out) = match op {
                        0 => (((value * 2) % 256 + value / 128) as u8, value / 128),
                        1 => ((value / 2 + (value % 2) * 128) as u8, value % 2),
                        2 => (((value * 2) % 256 + carry) as u8, value / 128),
                        3 => ((value / 2 + carry * 128) as u8, value % 2),
                        4 => (((value * 2) % 256) as u8, value / 128),
                        5 => ((value / 2 + (value / 128) * 128) as u8, value % 2),
                        6 => (((value * 2) % 256 + 1) as u8, value / 128),
                        _ => ((value / 2) as u8, value % 2),
                    };
                    assert_eq!(cpu.alu_shift_rotate(op, value as u8), result);
                    assert_eq!(
                        cpu.regs.f(),
                        expected_szxy(result) | expected_parity(result) | out as u8
                    );
                    if op < 4 {
                        cpu.regs.set_a(value as u8);
                        cpu.regs.set_f(0xfe | carry as u8);
                        cpu.alu_rotate_accumulator(op);
                        assert_eq!(cpu.regs.a(), result);
                        assert_eq!(cpu.regs.f(), S | Z | PV | (result & (X | Y)) | out as u8);
                    }
                }
                for bit in 0..8 {
                    for xy_source in [0, X, Y, X | Y] {
                        cpu.regs.set_f(0xfe | carry as u8);
                        cpu.alu_bit(bit, value as u8, xy_source);
                        let is_set = value & (1 << bit) != 0;
                        let expected = H
                            | carry as u8
                            | xy_source
                            | if !is_set { Z | PV } else { 0 }
                            | if bit == 7 && is_set { S } else { 0 };
                        assert_eq!(cpu.regs.f(), expected);
                    }
                }
            }
        }
    }

    #[test]
    fn carry_operations_observe_previous_instruction_q_latch() {
        let mut cpu = Cpu::default();
        for (q, a, f, expected_xy) in [
            (X | Y, 0, X | Y, 0),
            (0, 0, X | Y, X | Y),
            (X | Y, X, X | Y, X),
            (X, 0, Y, X | Y),
        ] {
            for carry in [0, C] {
                cpu.q_prev = q;
                cpu.regs.set_a(a);
                cpu.regs.set_f(f | S | Z | PV | H | N | carry);
                cpu.alu_scf();
                assert_eq!(cpu.regs.f(), S | Z | PV | expected_xy | C);
                cpu.regs.set_f(f | S | Z | PV | H | N | carry);
                cpu.alu_ccf();
                assert_eq!(
                    cpu.regs.f(),
                    S | Z | PV | expected_xy | if carry != 0 { H } else { C }
                );
            }
        }
    }

    #[test]
    fn complement_input_and_special_load_flags() {
        let mut cpu = Cpu::default();
        for value in 0..=255u16 {
            cpu.regs.set_a(value as u8);
            cpu.regs.set_f(0xff);
            cpu.alu_cpl();
            assert_eq!(cpu.regs.a(), !(value as u8));
            assert_eq!(
                cpu.regs.f(),
                S | Z | PV | C | H | N | (!(value as u8) & (X | Y))
            );
            for carry in [0, C] {
                cpu.regs.set_f(0xfe | carry);
                cpu.io_in_flags(value as u8);
                assert_eq!(
                    cpu.regs.f(),
                    expected_szxy(value as u8) | expected_parity(value as u8) | carry
                );
                for iff2 in [false, true] {
                    cpu.iff2 = iff2;
                    cpu.iff1 = true;
                    for irq in [None, Some(0xff)] {
                        cpu.irq = irq;
                        cpu.regs.set_f(0xfe | carry);
                        cpu.ld_a_ir(value as u8);
                        assert_eq!(cpu.regs.a(), value as u8);
                        assert_eq!(
                            cpu.regs.f(),
                            expected_szxy(value as u8) | carry | if iff2 { PV } else { 0 }
                        );
                    }
                    // IFF1 and IRQ line state do not replace the IFF2 source.
                    cpu.iff1 = false;
                    cpu.regs.set_f(carry);
                    cpu.ld_a_ir(value as u8);
                    assert_eq!(
                        cpu.regs.f(),
                        expected_szxy(value as u8) | carry | if iff2 { PV } else { 0 }
                    );
                }
            }
        }
    }
}
