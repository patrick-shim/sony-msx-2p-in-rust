//! S1985 switched-I/O selection, battery RAM and pattern expansion ports.
//! Persistence is an explicit host concern; reset preserves backup contents.
use super::sram::Sram;
pub struct S1985 {
    pub selected_id: u8,
    backup_ram: Sram,
    address: u8,
    pattern: u8,
    colors: [u8; 2],
}
impl Default for S1985 {
    fn default() -> Self {
        Self {
            selected_id: 0,
            backup_ram: Sram::new(16, 0),
            address: 0,
            pattern: 0,
            colors: [0; 2],
        }
    }
}
impl S1985 {
    pub fn backup_ram(&self) -> &[u8] {
        self.backup_ram.bytes()
    }
    pub fn sram(&self) -> &Sram {
        &self.backup_ram
    }
    pub fn sram_mut(&mut self) -> &mut Sram {
        &mut self.backup_ram
    }
    pub fn reset(&mut self) {
        self.selected_id = 0;
        self.address = 0;
        self.pattern = 0;
        self.colors = [0; 2];
    }
    pub fn read(&mut self, port: u8) -> u8 {
        if self.selected_id != 0xfe {
            return 255;
        }
        match port & 15 {
            0 => 1,
            2 => self.backup_ram.read(usize::from(self.address)),
            7 => {
                let color = self.colors[usize::from(self.pattern & 128 != 0)];
                self.pattern = self.pattern.rotate_left(1);
                color
            }
            _ => 255,
        }
    }
    pub fn write(&mut self, port: u8, value: u8) {
        if port & 15 == 0 {
            self.selected_id = value;
            return;
        }
        if self.selected_id != 0xfe {
            return;
        }
        match port & 15 {
            1 => self.address = value & 15,
            2 => {
                self.backup_ram.write(usize::from(self.address), value);
            }
            6 => {
                self.colors[1] = self.colors[0];
                self.colors[0] = value;
            }
            7 => self.pattern = value,
            _ => {}
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manufacturer_selection_masks_backup_address_and_rotates_pattern() {
        let mut chipset = S1985::default();
        assert_eq!(chipset.read(0x40), 255);
        chipset.write(0x42, 0x91);
        assert_eq!(chipset.backup_ram()[0], 0);
        chipset.write(0x40, 0xfe);
        assert_eq!(chipset.read(0x40), 1);
        chipset.write(0x41, 0x35);
        chipset.write(0x42, 0xb7);
        assert_eq!(chipset.backup_ram()[5], 0xb7);
        chipset.write(0x46, 0xaa);
        chipset.write(0x46, 0xbb);
        chipset.write(0x47, 0x80);
        assert_eq!(chipset.read(0x47), 0xaa);
        assert_eq!(chipset.read(0x47), 0xbb);
        chipset.write(0x40, 0);
        assert_eq!(chipset.read(0x42), 255);
        chipset.write(0x40, 0xfe);
        assert_eq!(chipset.read(0x42), 0xb7);
    }
}

mod state;
