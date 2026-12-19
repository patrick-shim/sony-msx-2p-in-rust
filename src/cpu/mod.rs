//! Z80A execution engine. The CPU owns only CPU state and borrows a bus per step.
//! Returned timings are bare Z80 T-states; an MSX machine adds its M1 waits.

mod alu;
mod extended;
pub mod registers;
#[cfg(test)]
mod tests;

use crate::bus::Bus;
use registers::{C, PV, Registers, S, Z};

#[derive(Debug, Clone, Default)]
pub struct Cpu {
    pub regs: Registers,
    pub iff1: bool,
    pub iff2: bool,
    pub im: u8,
    pub halted: bool,
    pub t_states: u64,
    pub(super) ei_delay: u8,
    pub(super) irq: Option<u8>,
    pub(super) nmi: bool,
    pub(super) q_prev: u8,
    pub(super) m1_cycles: u32,
    // A pathological index-prefix stream may span several bounded host steps.
    pending_index: Option<bool>,
    ld_ir_pending: bool,
}

impl Cpu {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn reset(&mut self) {
        *self = Self::default();
    }
    pub fn set_irq(&mut self, asserted: bool, vector: u8) {
        self.irq = if asserted { Some(vector) } else { None };
    }
    pub fn request_nmi(&mut self) {
        self.nmi = true;
    }
    pub fn m1_cycles_last_step(&self) -> u32 {
        self.m1_cycles
    }

    /// True only when a step yielded inside a run of 65,536 DD/FD prefixes.
    /// The next step resumes that instruction; interrupts, Q and EI boundaries
    /// are preserved. Returned cycles and M1 counts cover each chunk once.
    pub fn instruction_pending(&self) -> bool {
        self.pending_index.is_some()
    }

    pub fn step(&mut self, bus: &mut impl Bus) -> u32 {
        self.m1_cycles = 0;
        let continuing = self.instruction_pending();
        let prior_ld_ir = if continuing {
            false
        } else {
            std::mem::take(&mut self.ld_ir_pending)
        };
        if !continuing {
            self.q_prev = self.regs.q;
            self.regs.q = 0;
        }
        let blocked = self.ei_delay != 0;
        let cycles = if continuing {
            self.execute_stream(bus, None)
        } else if self.nmi {
            self.nmi = false;
            self.halted = false;
            // NMI performs a normal memory M1 read but discards its data.
            // It does not take the S1985 opcode-fetch wait.
            let _ = bus.nmi_read(self.regs.pc);
            self.refresh();
            self.push(bus, self.regs.pc);
            self.iff1 = false;
            self.regs.pc = 0x66;
            self.regs.wz = 0x66;
            11
        } else if !blocked && self.iff1 && self.irq.is_some() {
            // NMOS LD A,I/R race: only an actually accepted IRQ after the
            // special load clears P/V. The machine may assert it between steps.
            if prior_ld_ir {
                self.regs.af &= !(PV as u16);
            }
            let vector = self.irq.take().unwrap();
            self.halted = false;
            self.iff1 = false;
            self.iff2 = false;
            self.refresh();
            match self.im {
                0 => {
                    bus.internal_cycles(6);
                    2 + self.execute_stream(bus, Some(vector))
                }
                2 => {
                    bus.internal_cycles(7);
                    self.push(bus, self.regs.pc);
                    let target = Self::read_word(bus, ((self.regs.i as u16) << 8) | vector as u16);
                    self.regs.pc = target;
                    self.regs.wz = target;
                    19
                }
                _ => {
                    bus.internal_cycles(7);
                    self.push(bus, self.regs.pc);
                    self.regs.pc = 0x38;
                    self.regs.wz = 0x38;
                    13
                }
            }
        } else if self.halted {
            // HALT forces an internal NOP while repeatedly reading the next
            // opcode address. The data is ignored and PC remains stationary.
            let _ = bus.opcode_read(self.regs.pc);
            self.refresh();
            self.m1_cycles = 1;
            4
        } else {
            self.execute_stream(bus, None)
        };
        if !self.instruction_pending() {
            self.ei_delay = self.ei_delay.saturating_sub(1);
        }
        self.t_states = self.t_states.wrapping_add(cycles as u64);
        cycles
    }

    // Prefixes are iterative, avoiding host-stack growth on repeated DD/FD.
    fn execute_stream(&mut self, bus: &mut impl Bus, supplied: Option<u8>) -> u32 {
        let mut first = supplied;
        let mut index = self.pending_index.take();
        let mut prefix_cycles = 0;
        let mut prefixes = 0;
        loop {
            let op = first.take().unwrap_or_else(|| self.fetch(bus));
            match op {
                0xdd | 0xfd => {
                    index = Some(op == 0xfd);
                    prefix_cycles += 4;
                    prefixes += 1;
                    if prefixes == 65_536 {
                        self.pending_index = index;
                        return prefix_cycles;
                    }
                }
                0xed => {
                    let sub = self.fetch(bus);
                    return prefix_cycles + self.execute_ed(bus, sub);
                }
                0xcb => {
                    return prefix_cycles
                        + if let Some(iy) = index {
                            let address = self.displaced(bus, iy);
                            let sub = self.immediate(bus);
                            bus.internal_cycles(2);
                            self.execute_cb(bus, sub, Some(address))
                        } else {
                            let sub = self.fetch(bus);
                            self.execute_cb(bus, sub, None)
                        };
                }
                _ => return prefix_cycles + self.execute_base(bus, op, index),
            }
        }
    }

    fn refresh(&mut self) {
        self.regs.r = (self.regs.r & 0x80) | (self.regs.r.wrapping_add(1) & 0x7f);
    }
    fn fetch(&mut self, bus: &mut impl Bus) -> u8 {
        self.refresh();
        self.m1_cycles += 1;
        let address = self.regs.pc;
        self.regs.pc = address.wrapping_add(1);
        bus.opcode_read(address)
    }
    fn immediate(&mut self, bus: &mut impl Bus) -> u8 {
        let address = self.regs.pc;
        self.regs.pc = address.wrapping_add(1);
        bus.read(address)
    }
    fn immediate_word(&mut self, bus: &mut impl Bus) -> u16 {
        let low = self.immediate(bus);
        u16::from_le_bytes([low, self.immediate(bus)])
    }
    fn read_word(bus: &mut impl Bus, address: u16) -> u16 {
        let low = bus.read(address);
        u16::from_le_bytes([low, bus.read(address.wrapping_add(1))])
    }
    fn write_word(bus: &mut impl Bus, address: u16, value: u16) {
        let [low, high] = value.to_le_bytes();
        bus.write(address, low);
        bus.write(address.wrapping_add(1), high);
    }
    fn push(&mut self, bus: &mut impl Bus, value: u16) {
        let [low, high] = value.to_le_bytes();
        self.regs.sp = self.regs.sp.wrapping_sub(1);
        bus.write(self.regs.sp, high);
        self.regs.sp = self.regs.sp.wrapping_sub(1);
        bus.write(self.regs.sp, low);
    }
    fn pop(&mut self, bus: &mut impl Bus) -> u16 {
        let value = Self::read_word(bus, self.regs.sp);
        self.regs.sp = self.regs.sp.wrapping_add(2);
        value
    }
    fn index(&self, index: Option<bool>) -> u16 {
        match index {
            Some(false) => self.regs.ix,
            Some(true) => self.regs.iy,
            None => self.regs.hl,
        }
    }
    fn set_index(&mut self, index: Option<bool>, value: u16) {
        match index {
            Some(false) => self.regs.ix = value,
            Some(true) => self.regs.iy = value,
            None => self.regs.hl = value,
        }
    }
    fn displaced(&mut self, bus: &mut impl Bus, iy: bool) -> u16 {
        let displacement = self.immediate(bus) as i8;
        let address = self
            .index(Some(iy))
            .wrapping_add_signed(displacement as i16);
        self.regs.wz = address;
        address
    }
    fn operand_address(&mut self, bus: &mut impl Bus, index: Option<bool>) -> u16 {
        if let Some(iy) = index {
            self.displaced(bus, iy)
        } else {
            self.regs.hl
        }
    }
    fn pair(&self, p: u8, index: Option<bool>, af: bool) -> u16 {
        match p {
            0 => self.regs.bc,
            1 => self.regs.de,
            2 => self.index(index),
            _ if af => self.regs.af,
            _ => self.regs.sp,
        }
    }
    fn set_pair(&mut self, p: u8, index: Option<bool>, af: bool, value: u16) {
        match p {
            0 => self.regs.bc = value,
            1 => self.regs.de = value,
            2 => self.set_index(index, value),
            _ if af => self.regs.af = value,
            _ => self.regs.sp = value,
        }
    }
    fn register(&self, r: u8, index: Option<bool>) -> u8 {
        match r {
            0 => self.regs.b(),
            1 => self.regs.c(),
            2 => self.regs.d(),
            3 => self.regs.e(),
            4 => (self.index(index) >> 8) as u8,
            5 => self.index(index) as u8,
            7 => self.regs.a(),
            _ => unreachable!("memory is handled by the decoder"),
        }
    }
    fn set_register(&mut self, r: u8, index: Option<bool>, value: u8) {
        match r {
            0 => self.regs.set_b(value),
            1 => self.regs.set_c(value),
            2 => self.regs.set_d(value),
            3 => self.regs.set_e(value),
            4 => self.set_index(index, (self.index(index) & 0xff) | ((value as u16) << 8)),
            5 => self.set_index(index, (self.index(index) & 0xff00) | value as u16),
            7 => self.regs.set_a(value),
            _ => unreachable!("memory is handled by the decoder"),
        }
    }
    fn condition(&self, cc: u8) -> bool {
        let flag = [Z, Z, C, C, PV, PV, S, S][cc as usize];
        (self.regs.f() & flag != 0) == (cc & 1 != 0)
    }
    fn jump_relative(&mut self, displacement: u8) {
        self.regs.pc = self.regs.pc.wrapping_add_signed(displacement as i8 as i16);
        self.regs.wz = self.regs.pc;
    }

    fn execute_base(&mut self, bus: &mut impl Bus, op: u8, index: Option<bool>) -> u32 {
        let x = op >> 6;
        let y = (op >> 3) & 7;
        let z = op & 7;
        let p = y >> 1;
        let q = y & 1;
        match x {
            0 => match z {
                0 => match y {
                    0 => 4,
                    1 => {
                        std::mem::swap(&mut self.regs.af, &mut self.regs.af_alt);
                        4
                    }
                    2 => {
                        bus.internal_cycles(1);
                        let d = self.immediate(bus);
                        self.regs.set_b(self.regs.b().wrapping_sub(1));
                        if self.regs.b() != 0 {
                            self.jump_relative(d);
                            13
                        } else {
                            8
                        }
                    }
                    3 => {
                        let d = self.immediate(bus);
                        self.jump_relative(d);
                        12
                    }
                    _ => {
                        let d = self.immediate(bus);
                        if self.condition(y - 4) {
                            self.jump_relative(d);
                            12
                        } else {
                            7
                        }
                    }
                },
                1 if q == 0 => {
                    let value = self.immediate_word(bus);
                    self.set_pair(p, index, false, value);
                    10
                }
                1 => {
                    let base = self.index(index);
                    let add = self.pair(p, index, false);
                    self.regs.wz = base.wrapping_add(1);
                    let result = self.alu_add16(base, add);
                    self.set_index(index, result);
                    11
                }
                2 => {
                    let address = match p {
                        0 => self.regs.bc,
                        1 => self.regs.de,
                        _ => self.immediate_word(bus),
                    };
                    if p == 2 {
                        self.regs.wz = address.wrapping_add(1);
                        if q == 0 {
                            Self::write_word(bus, address, self.index(index));
                        } else {
                            let value = Self::read_word(bus, address);
                            self.set_index(index, value);
                        }
                        16
                    } else {
                        if q == 0 {
                            self.regs.wz =
                                ((self.regs.a() as u16) << 8) | (address.wrapping_add(1) & 0xff);
                            bus.write(address, self.regs.a());
                        } else {
                            self.regs.wz = address.wrapping_add(1);
                            let value = bus.read(address);
                            self.regs.set_a(value);
                        }
                        if p == 3 { 13 } else { 7 }
                    }
                }
                3 => {
                    let value =
                        self.pair(p, index, false)
                            .wrapping_add(if q == 0 { 1 } else { 0xffff });
                    self.set_pair(p, index, false, value);
                    6
                }
                4 | 5 => {
                    let address = if y == 6 {
                        Some(self.operand_address(bus, index))
                    } else {
                        None
                    };
                    let value = if let Some(a) = address {
                        if index.is_some() {
                            bus.internal_cycles(5);
                        }
                        bus.read(a)
                    } else {
                        self.register(y, index)
                    };
                    let result = if z == 4 {
                        self.alu_inc8(value)
                    } else {
                        self.alu_dec8(value)
                    };
                    if let Some(a) = address {
                        bus.internal_cycles(1);
                        bus.write(a, result);
                    } else {
                        self.set_register(y, index, result);
                    }
                    if y == 6 {
                        if index.is_some() { 19 } else { 11 }
                    } else {
                        4
                    }
                }
                6 => {
                    let address = if y == 6 {
                        Some(self.operand_address(bus, index))
                    } else {
                        None
                    };
                    let value = self.immediate(bus);
                    if let Some(a) = address {
                        if index.is_some() {
                            bus.internal_cycles(2);
                        }
                        bus.write(a, value);
                    } else {
                        self.set_register(y, index, value);
                    }
                    if y == 6 {
                        if index.is_some() { 15 } else { 10 }
                    } else {
                        7
                    }
                }
                _ => {
                    match y {
                        0..=3 => self.alu_rotate_accumulator(y),
                        4 => self.alu_daa(),
                        5 => self.alu_cpl(),
                        6 => self.alu_scf(),
                        _ => self.alu_ccf(),
                    }
                    4
                }
            },
            1 => {
                if y == 6 && z == 6 {
                    self.halted = true;
                    return 4;
                }
                if y == 6 || z == 6 {
                    let address = self.operand_address(bus, index);
                    if index.is_some() {
                        bus.internal_cycles(5);
                    }
                    // H/L stay real registers when the other operand is (IX/IY+d).
                    if y == 6 {
                        bus.write(address, self.register(z, None));
                    } else {
                        let value = bus.read(address);
                        self.set_register(y, None, value);
                    }
                    if index.is_some() { 15 } else { 7 }
                } else {
                    let value = self.register(z, index);
                    self.set_register(y, index, value);
                    4
                }
            }
            2 => {
                let value = if z == 6 {
                    let address = self.operand_address(bus, index);
                    if index.is_some() {
                        bus.internal_cycles(5);
                    }
                    bus.read(address)
                } else {
                    self.register(z, index)
                };
                self.alu_apply(y, value);
                if z == 6 {
                    if index.is_some() { 15 } else { 7 }
                } else {
                    4
                }
            }
            _ => match z {
                0 => {
                    bus.internal_cycles(1);
                    if self.condition(y) {
                        self.regs.pc = self.pop(bus);
                        self.regs.wz = self.regs.pc;
                        11
                    } else {
                        5
                    }
                }
                1 if q == 0 => {
                    let value = self.pop(bus);
                    self.set_pair(p, index, true, value);
                    10
                }
                1 => match p {
                    0 => {
                        self.regs.pc = self.pop(bus);
                        self.regs.wz = self.regs.pc;
                        10
                    }
                    1 => {
                        std::mem::swap(&mut self.regs.bc, &mut self.regs.bc_alt);
                        std::mem::swap(&mut self.regs.de, &mut self.regs.de_alt);
                        std::mem::swap(&mut self.regs.hl, &mut self.regs.hl_alt);
                        4
                    }
                    2 => {
                        self.regs.pc = self.index(index);
                        4
                    }
                    _ => {
                        self.regs.sp = self.index(index);
                        6
                    }
                },
                2 => {
                    let address = self.immediate_word(bus);
                    self.regs.wz = address;
                    if self.condition(y) {
                        self.regs.pc = address;
                    }
                    10
                }
                3 => match y {
                    0 => {
                        self.regs.pc = self.immediate_word(bus);
                        self.regs.wz = self.regs.pc;
                        10
                    }
                    2 => {
                        let n = self.immediate(bus);
                        let a = self.regs.a();
                        self.regs.wz = ((a as u16) << 8) | n.wrapping_add(1) as u16;
                        bus.output(((a as u16) << 8) | n as u16, a);
                        11
                    }
                    3 => {
                        let n = self.immediate(bus);
                        let port = ((self.regs.a() as u16) << 8) | n as u16;
                        self.regs.wz = port.wrapping_add(1);
                        let value = bus.input(port);
                        self.regs.set_a(value);
                        11
                    }
                    4 => {
                        let value = Self::read_word(bus, self.regs.sp);
                        let [low, high] = self.index(index).to_le_bytes();
                        bus.internal_cycles(1);
                        bus.write(self.regs.sp.wrapping_add(1), high);
                        bus.write(self.regs.sp, low);
                        self.set_index(index, value);
                        self.regs.wz = value;
                        19
                    }
                    5 => {
                        std::mem::swap(&mut self.regs.de, &mut self.regs.hl);
                        4
                    }
                    6 => {
                        self.iff1 = false;
                        self.iff2 = false;
                        self.ei_delay = 0;
                        4
                    }
                    7 => {
                        self.iff1 = true;
                        self.iff2 = true;
                        self.ei_delay = 2;
                        4
                    }
                    _ => unreachable!("CB is handled by prefix dispatch"),
                },
                4 => {
                    let address = self.immediate_word(bus);
                    self.regs.wz = address;
                    if self.condition(y) {
                        bus.internal_cycles(1);
                        self.push(bus, self.regs.pc);
                        self.regs.pc = address;
                        17
                    } else {
                        10
                    }
                }
                5 if q == 0 => {
                    bus.internal_cycles(1);
                    self.push(bus, self.pair(p, index, true));
                    11
                }
                5 => {
                    debug_assert_eq!(p, 0);
                    let address = self.immediate_word(bus);
                    self.regs.wz = address;
                    bus.internal_cycles(1);
                    self.push(bus, self.regs.pc);
                    self.regs.pc = address;
                    17
                }
                6 => {
                    let value = self.immediate(bus);
                    self.alu_apply(y, value);
                    7
                }
                _ => {
                    bus.internal_cycles(1);
                    self.push(bus, self.regs.pc);
                    self.regs.pc = y as u16 * 8;
                    self.regs.wz = self.regs.pc;
                    11
                }
            },
        }
    }
}

mod state;
