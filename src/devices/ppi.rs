//! Active-low MSX keyboard and the i8255 mode-0 register interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keyboard {
    rows: [u8; 16],
}
impl Default for Keyboard {
    fn default() -> Self {
        Self { rows: [0xff; 16] }
    }
}
impl Keyboard {
    pub fn set_key(&mut self, row: u8, column: u8, pressed: bool) {
        if row < 16 && column < 8 {
            let mask = 1 << column;
            if pressed {
                self.rows[usize::from(row)] &= !mask;
            } else {
                self.rows[usize::from(row)] |= mask;
            }
        }
    }
    pub fn row(&self, row: u8) -> u8 {
        self.rows[usize::from(row & 15)]
    }
    pub fn release_all(&mut self) {
        self.rows.fill(0xff);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ppi {
    primary_slot: u8,
    pub port_b: u8,
    pub port_c: u8,
    pub control: u8,
}
impl Default for Ppi {
    fn default() -> Self {
        Self {
            primary_slot: 0,
            port_b: 0,
            port_c: 0,
            control: 0x9b,
        }
    }
}
impl Ppi {
    /// The MSX-ENGINE's dedicated primary-slot latch starts at slot zero.
    /// It is independent of external 8255 input pull-ups and survives mode/BSR
    /// changes, preserving the integrated S1985 slot-selection contract.
    pub fn port_a_pins(&self) -> u8 {
        self.primary_slot
    }
    pub fn port_c_pins(&self) -> u8 {
        (if self.control & 8 != 0 {
            0xf0
        } else {
            self.port_c & 0xf0
        }) | if self.control & 1 != 0 {
            0x0f
        } else {
            self.port_c & 0x0f
        }
    }
    pub fn selected_row(&self) -> u8 {
        self.port_c_pins() & 15
    }
    pub fn mode_supported(&self) -> bool {
        self.control & 0x64 == 0
    }
    pub fn reset(&mut self) {
        *self = Self::default();
    }
    pub fn read(&self, port: u8, primary: u8, keyboard: &Keyboard) -> u8 {
        match port & 3 {
            0 => primary,
            1 => {
                if self.control & 2 != 0 {
                    keyboard.row(self.selected_row())
                } else {
                    self.port_b
                }
            }
            2 => self.port_c_pins(),
            _ => self.control,
        }
    }
    pub fn write(&mut self, port: u8, value: u8) {
        match port & 3 {
            0 => self.primary_slot = value,
            1 => self.port_b = value,
            2 => self.port_c = value,
            3 => {
                if value & 0x80 != 0 {
                    self.control = value;
                    // Intel 8255A: every mode-set clears output/status latches.
                    // The integrated MSX primary-slot latch is separate.
                    self.port_b = 0;
                    self.port_c = 0;
                } else {
                    let bit = 1 << ((value >> 1) & 7);
                    if value & 1 != 0 {
                        self.port_c |= bit;
                    } else {
                        self.port_c &= !bit;
                    }
                }
            }
            _ => {}
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keyboard_selection_and_bit_control_do_not_change_other_bits() {
        let mut ppi = Ppi::default();
        let mut keyboard = Keyboard::default();
        keyboard.set_key(8, 0, true);
        ppi.write(3, 0x82);
        ppi.write(2, 0xa8);
        assert_eq!(ppi.read(1, 0, &keyboard), 0xfe);
        ppi.write(3, 0x0c);
        assert_eq!(ppi.port_c, 0xa8 & !0x40);
        ppi.write(3, 0x0d);
        assert_eq!(ppi.port_c, 0xe8);
        keyboard.set_key(8, 0, false);
        assert_eq!(ppi.read(1, 0, &keyboard), 255);
    }
}

mod state;
