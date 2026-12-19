//! Sony/Philips memory-window wiring. This glue owns only its two latches;
//! controller lines and the owned mechanism are supplied explicitly per access.
use super::drive::Drive;

#[derive(Default)]
pub struct SonyGlue {
    side: u8,
    drive: u8,
}
impl SonyGlue {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn side_latch(&self) -> u8 {
        self.side
    }
    pub fn drive_latch(&self) -> u8 {
        self.drive
    }
    pub fn reset(&mut self, mechanism: &mut Drive, now: u64) {
        self.side = 0;
        self.drive = 0;
        mechanism.set_side(0);
        mechanism.set_available(true);
        mechanism.set_motor(false, now);
    }
    pub fn peek(&self, register: u8, mechanism: &Drive, irq: bool, drq: bool) -> u8 {
        match register & 7 {
            4 => self.side,
            5 => {
                (self.drive & !4)
                    | if mechanism.available() && mechanism.disk_changed() {
                        0
                    } else {
                        4
                    }
            }
            7 => (if irq { !0x40 } else { 255 }) & if drq { !0x80 } else { 255 },
            _ => 255,
        }
    }
    pub fn read(&mut self, register: u8, mechanism: &mut Drive, irq: bool, drq: bool) -> u8 {
        let value = self.peek(register, mechanism, irq, drq);
        if register & 7 == 5 && mechanism.available() {
            mechanism.take_disk_changed();
        }
        value
    }
    pub fn write(&mut self, register: u8, value: u8, mechanism: &mut Drive, now: u64) {
        match register & 7 {
            4 => {
                self.side = value;
                mechanism.set_side(value);
            }
            5 => {
                self.drive = value;
                mechanism.set_available(matches!(value & 3, 0 | 2));
                mechanism.set_motor(value & 0x80 != 0, now);
            }
            _ => {}
        }
    }
}
pub type Sony = SonyGlue;

mod state;
