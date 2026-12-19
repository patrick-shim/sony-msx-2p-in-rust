//! MSX-JE (Halnote) firmware bank decoder and Kanji font port addressing.
use super::sram::Sram;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FirmwareSnapshot {
    pub banks: [u8; 4],
    pub subbanks: [u8; 2],
    pub sram_enabled: bool,
    pub submapper: bool,
}
pub struct Firmware {
    image: Vec<u8>,
    banks: [u8; 4],
    subbanks: [u8; 2],
    sram: Sram,
    sram_enabled: bool,
    submapper: bool,
}
impl Firmware {
    pub fn image(&self) -> &[u8] {
        &self.image
    }
    pub fn new(image: Vec<u8>) -> Self {
        Self {
            image,
            banks: [0; 4],
            subbanks: [0; 2],
            sram: Sram::new(16384, 0),
            sram_enabled: false,
            submapper: false,
        }
    }
    pub fn sram(&self) -> &Sram {
        &self.sram
    }
    pub fn sram_mut(&mut self) -> &mut Sram {
        &mut self.sram
    }
    /// Reset address decoding without erasing a battery-backed store.
    pub fn reset(&mut self) {
        self.banks = [0; 4];
        self.subbanks = [0; 2];
        self.sram_enabled = false;
        self.submapper = false;
    }
    pub fn snapshot(&self) -> FirmwareSnapshot {
        FirmwareSnapshot {
            banks: self.banks,
            subbanks: self.subbanks,
            sram_enabled: self.sram_enabled,
            submapper: self.submapper,
        }
    }
    pub fn read(&self, address: u16) -> u8 {
        let offset = usize::from(address);
        if address < 0x4000 {
            return if self.sram_enabled {
                self.sram.read(offset)
            } else {
                255
            };
        }
        if address >= 0xc000 {
            return 255;
        }
        let index = if self.submapper && (0x7000..0x8000).contains(&address) {
            0x80000
                + usize::from(self.subbanks[usize::from(address >= 0x7800)]) * 0x800
                + (offset & 0x7ff)
        } else {
            usize::from(self.banks[(offset >> 13) - 2] & 127) * 8192 + (offset & 8191)
        };
        self.image.get(index).copied().unwrap_or(255)
    }
    pub fn write(&mut self, address: u16, value: u8) {
        if address < 0x4000 {
            if self.sram_enabled {
                self.sram.write(usize::from(address), value);
            }
            return;
        }
        match address {
            0x77ff => self.subbanks[0] = value,
            0x7fff => self.subbanks[1] = value,
            0x4000..=0xbfff if address & 8191 == 4095 => {
                let bank = usize::from(address >> 13) - 2;
                self.banks[bank] = value;
                if bank == 0 {
                    self.sram_enabled = value & 128 != 0;
                }
                if bank == 1 {
                    self.submapper = value & 128 != 0;
                }
            }
            _ => {}
        }
    }
}

pub struct KanjiFont {
    image: Vec<u8>,
    addresses: [usize; 2],
}
impl KanjiFont {
    pub fn image(&self) -> &[u8] {
        &self.image
    }
    pub fn new(image: Vec<u8>) -> Self {
        Self {
            image,
            addresses: [0, 0x20000],
        }
    }
    pub fn read(&mut self, port: u8) -> u8 {
        if port & 1 == 0 {
            return 255;
        }
        let bank = usize::from((port >> 1) & 1);
        let address = self.addresses[bank];
        self.addresses[bank] = (address & !31) | ((address + 1) & 31);
        self.image.get(address).copied().unwrap_or(255)
    }
    pub fn write(&mut self, port: u8, value: u8) {
        let bank = usize::from((port >> 1) & 1);
        self.addresses[bank] = if port & 1 == 0 {
            (self.addresses[bank] & 0x3f800) | (usize::from(value & 63) << 5)
        } else {
            (self.addresses[bank] & 0x207e0) | (usize::from(value & 63) << 11)
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn firmware_rom_banks_and_optional_sram_do_not_alias() {
        let mut image = vec![0xff; 1048576];
        image[0] = 0x11;
        image[8192] = 0x22;
        image[0x80000] = 0x33;
        let mut firmware = Firmware::new(image);
        assert_eq!(firmware.read(0), 255);
        assert_eq!(firmware.read(0x4000), 0x11);
        firmware.write(0x4fff, 1);
        assert_eq!(firmware.read(0x4000), 0x22);
        firmware.write(0x4fff, 0x80);
        firmware.write(0x1234, 0x44);
        assert_eq!(firmware.read(0x1234), 0x44);
        assert_eq!(firmware.read(0x4000), 0x11);
        firmware.write(0x6fff, 0x80);
        assert_eq!(firmware.read(0x7000), 0x33);
        assert_eq!(firmware.read(0x6000), 0x11);
        assert_eq!(firmware.read(0xc000), 255);
        firmware.write(0x4fff, 0);
        assert_eq!(firmware.read(0x1234), 255);
    }
    #[test]
    fn kanji_character_reads_wrap_within_32_bytes_and_keep_jis_banks_distinct() {
        let mut image = vec![0; 262144];
        image[0] = 0x51;
        image[31] = 0x52;
        image[0x20000] = 0x91;
        let mut kanji = KanjiFont::new(image);
        assert_eq!(kanji.read(0xd8), 255);
        assert_eq!(kanji.read(0xd9), 0x51);
        for _ in 0..30 {
            kanji.read(0xd9);
        }
        assert_eq!(kanji.read(0xd9), 0x52);
        assert_eq!(kanji.read(0xd9), 0x51);
        kanji.write(0xda, 0);
        kanji.write(0xdb, 0);
        assert_eq!(kanji.read(0xdb), 0x91);
    }
}

mod state;
