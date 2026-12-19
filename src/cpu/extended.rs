use super::alu::{parity, szpxy, szxy};
use super::registers::{C, H, N, PV, S, X, Z};
use super::{Bus, Cpu};

impl Cpu {
    pub(super) fn execute_cb(&mut self, bus: &mut impl Bus, op: u8, indexed: Option<u16>) -> u32 {
        let x = op >> 6;
        let y = (op >> 3) & 7;
        let z = op & 7;
        let address = indexed.or(if z == 6 { Some(self.regs.hl) } else { None });
        let value = if let Some(a) = address {
            bus.read(a)
        } else {
            self.register(z, None)
        };
        if address.is_some() {
            bus.internal_cycles(1);
        }
        if x == 1 {
            let xy = if address.is_some() {
                (self.regs.wz >> 8) as u8
            } else {
                value
            };
            self.alu_bit(y, value, xy);
        } else {
            let result = match x {
                0 => self.alu_shift_rotate(y, value),
                2 => value & !(1 << y),
                _ => value | (1 << y),
            };
            if let Some(a) = address {
                bus.write(a, result);
            }
            if z != 6 {
                self.set_register(z, None, result);
            }
        }
        if indexed.is_some() {
            if x == 1 { 16 } else { 19 }
        } else if z == 6 {
            if x == 1 { 12 } else { 15 }
        } else {
            8
        }
    }

    pub(super) fn execute_ed(&mut self, bus: &mut impl Bus, op: u8) -> u32 {
        let x = op >> 6;
        let y = (op >> 3) & 7;
        let z = op & 7;
        let p = y >> 1;
        let q = y & 1;
        if x == 1 {
            return match z {
                0 => {
                    self.regs.wz = self.regs.bc.wrapping_add(1);
                    let value = bus.input(self.regs.bc);
                    self.io_in_flags(value);
                    if y != 6 {
                        self.set_register(y, None, value);
                    }
                    12
                }
                1 => {
                    self.regs.wz = self.regs.bc.wrapping_add(1);
                    let value = if y == 6 { 0 } else { self.register(y, None) };
                    bus.output(self.regs.bc, value);
                    12
                }
                2 => {
                    self.regs.wz = self.regs.hl.wrapping_add(1);
                    let value = self.pair(p, None, false);
                    self.regs.hl = if q == 0 {
                        self.alu_sbc16(value)
                    } else {
                        self.alu_adc16(value)
                    };
                    15
                }
                3 => {
                    let address = self.immediate_word(bus);
                    self.regs.wz = address.wrapping_add(1);
                    if q == 0 {
                        Self::write_word(bus, address, self.pair(p, None, false));
                    } else {
                        let value = Self::read_word(bus, address);
                        self.set_pair(p, None, false, value);
                    }
                    20
                }
                4 => {
                    self.alu_neg();
                    8
                }
                5 => {
                    self.regs.pc = self.pop(bus);
                    self.regs.wz = self.regs.pc;
                    self.iff1 = self.iff2;
                    14
                }
                6 => {
                    self.im = [0, 0, 1, 2, 0, 0, 1, 2][y as usize];
                    8
                }
                _ => match y {
                    0 => {
                        self.regs.i = self.regs.a();
                        9
                    }
                    1 => {
                        self.regs.r = self.regs.a();
                        9
                    }
                    2 => {
                        self.ld_a_ir(self.regs.i);
                        self.ld_ir_pending = true;
                        9
                    }
                    3 => {
                        self.ld_a_ir(self.regs.r);
                        self.ld_ir_pending = true;
                        9
                    }
                    4 | 5 => {
                        let value = bus.read(self.regs.hl);
                        let a = self.regs.a();
                        let (out, result) = if y == 4 {
                            ((a << 4) | (value >> 4), (a & 0xf0) | (value & 0x0f))
                        } else {
                            ((value << 4) | (a & 0x0f), (a & 0xf0) | (value >> 4))
                        };
                        bus.internal_cycles(4);
                        bus.write(self.regs.hl, out);
                        self.regs.set_a(result);
                        self.regs.set_f((self.regs.f() & C) | szpxy(result));
                        self.regs.wz = self.regs.hl.wrapping_add(1);
                        18
                    }
                    _ => 8,
                },
            };
        }
        if x == 2 && y >= 4 && z < 4 {
            let delta: i16 = if y & 1 == 0 { 1 } else { -1 };
            let repeat = y >= 6;
            return match z {
                0 => self.block_transfer(bus, delta, repeat),
                1 => self.block_compare(bus, delta, repeat),
                2 => self.block_input(bus, delta, repeat),
                _ => self.block_output(bus, delta, repeat),
            };
        }
        8 // The silicon decodes unused ED opcodes as two-byte NOPs.
    }

    fn repeat_block(&mut self, active: bool) -> u32 {
        if active {
            self.regs.pc = self.regs.pc.wrapping_sub(2);
            21
        } else {
            16
        }
    }
    fn block_transfer(&mut self, bus: &mut impl Bus, delta: i16, repeat: bool) -> u32 {
        let value = bus.read(self.regs.hl);
        bus.write(self.regs.de, value);
        self.regs.hl = self.regs.hl.wrapping_add_signed(delta);
        self.regs.de = self.regs.de.wrapping_add_signed(delta);
        self.regs.bc = self.regs.bc.wrapping_sub(1);
        let sum = value.wrapping_add(self.regs.a());
        let flags = (self.regs.f() & (S | Z | C))
            | if self.regs.bc != 0 { PV } else { 0 }
            | (sum & X)
            | ((sum & 2) << 4);
        self.regs.set_f(flags);
        let active = repeat && self.regs.bc != 0;
        let cycles = self.repeat_block(active);
        if active {
            self.regs.wz = self.regs.pc.wrapping_add(1);
        }
        cycles
    }
    fn block_compare(&mut self, bus: &mut impl Bus, delta: i16, repeat: bool) -> u32 {
        self.regs.wz = self.regs.wz.wrapping_add_signed(delta);
        let a = self.regs.a();
        let value = bus.read(self.regs.hl);
        let result = a.wrapping_sub(value);
        let half = (a & 15) < (value & 15);
        self.regs.hl = self.regs.hl.wrapping_add_signed(delta);
        self.regs.bc = self.regs.bc.wrapping_sub(1);
        let adjusted = result.wrapping_sub(u8::from(half));
        let flags = (self.regs.f() & C)
            | N
            | (result & S)
            | if result == 0 { Z } else { 0 }
            | if half { H } else { 0 }
            | if self.regs.bc != 0 { PV } else { 0 }
            | (adjusted & X)
            | ((adjusted & 2) << 4);
        self.regs.set_f(flags);
        let active = repeat && self.regs.bc != 0 && result != 0;
        let cycles = self.repeat_block(active);
        if active {
            self.regs.wz = self.regs.pc.wrapping_add(1);
        }
        cycles
    }
    fn block_io_flags(&mut self, value: u8, sum: u16) {
        let b = self.regs.b();
        self.regs.set_f(
            szxy(b)
                | if value & 0x80 != 0 { N } else { 0 }
                | if sum > 0xff { H | C } else { 0 }
                | if parity(((sum as u8) & 7) ^ b) { PV } else { 0 },
        );
    }
    fn block_input(&mut self, bus: &mut impl Bus, delta: i16, repeat: bool) -> u32 {
        bus.internal_cycles(1);
        self.regs.wz = self.regs.bc.wrapping_add_signed(delta);
        let value = bus.input(self.regs.bc);
        bus.write(self.regs.hl, value);
        self.regs.set_b(self.regs.b().wrapping_sub(1));
        self.regs.hl = self.regs.hl.wrapping_add_signed(delta);
        let adjusted_c = self.regs.c().wrapping_add(delta as u8);
        self.block_io_flags(value, value as u16 + adjusted_c as u16);
        self.repeat_block(repeat && self.regs.b() != 0)
    }
    fn block_output(&mut self, bus: &mut impl Bus, delta: i16, repeat: bool) -> u32 {
        bus.internal_cycles(1);
        let value = bus.read(self.regs.hl);
        self.regs.set_b(self.regs.b().wrapping_sub(1));
        // OUTI/OUTD put the decremented B on the upper I/O address lines.
        bus.output(self.regs.bc, value);
        self.regs.hl = self.regs.hl.wrapping_add_signed(delta);
        self.regs.wz = self.regs.bc.wrapping_add_signed(delta);
        self.block_io_flags(value, value as u16 + self.regs.l() as u16);
        self.repeat_block(repeat && self.regs.b() != 0)
    }
}
