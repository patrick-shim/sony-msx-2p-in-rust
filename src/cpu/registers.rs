//! Z80 registers, including the undocumented WZ and Q state used by flags.

pub const S: u8 = 0x80;
pub const Z: u8 = 0x40;
pub const Y: u8 = 0x20;
pub const H: u8 = 0x10;
pub const X: u8 = 0x08;
pub const PV: u8 = 0x04;
pub const N: u8 = 0x02;
pub const C: u8 = 0x01;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Registers {
    pub af: u16,
    pub bc: u16,
    pub de: u16,
    pub hl: u16,
    pub af_alt: u16,
    pub bc_alt: u16,
    pub de_alt: u16,
    pub hl_alt: u16,
    pub ix: u16,
    pub iy: u16,
    pub sp: u16,
    pub pc: u16,
    pub i: u8,
    pub r: u8,
    pub wz: u16,
    pub q: u8,
}

impl Default for Registers {
    fn default() -> Self {
        Self {
            af: 0,
            bc: 0,
            de: 0,
            hl: 0,
            af_alt: 0,
            bc_alt: 0,
            de_alt: 0,
            hl_alt: 0,
            ix: 0,
            iy: 0,
            sp: 0xffff,
            pc: 0,
            i: 0,
            r: 0,
            wz: 0,
            q: 0,
        }
    }
}

impl Registers {
    pub fn a(&self) -> u8 {
        (self.af >> 8) as u8
    }
    pub fn f(&self) -> u8 {
        self.af as u8
    }
    pub fn b(&self) -> u8 {
        (self.bc >> 8) as u8
    }
    pub fn c(&self) -> u8 {
        self.bc as u8
    }
    pub fn d(&self) -> u8 {
        (self.de >> 8) as u8
    }
    pub fn e(&self) -> u8 {
        self.de as u8
    }
    pub fn h(&self) -> u8 {
        (self.hl >> 8) as u8
    }
    pub fn l(&self) -> u8 {
        self.hl as u8
    }
    pub fn set_a(&mut self, value: u8) {
        self.af = (self.af & 0xff) | ((value as u16) << 8);
    }
    pub fn set_f(&mut self, value: u8) {
        self.af = (self.af & 0xff00) | value as u16;
        self.q = value;
    }
    pub fn set_b(&mut self, value: u8) {
        self.bc = (self.bc & 0xff) | ((value as u16) << 8);
    }
    pub fn set_c(&mut self, value: u8) {
        self.bc = (self.bc & 0xff00) | value as u16;
    }
    pub fn set_d(&mut self, value: u8) {
        self.de = (self.de & 0xff) | ((value as u16) << 8);
    }
    pub fn set_e(&mut self, value: u8) {
        self.de = (self.de & 0xff00) | value as u16;
    }
    pub fn set_h(&mut self, value: u8) {
        self.hl = (self.hl & 0xff) | ((value as u16) << 8);
    }
    pub fn set_l(&mut self, value: u8) {
        self.hl = (self.hl & 0xff00) | value as u16;
    }
}

mod state;
