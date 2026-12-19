//! Plain Konami SCC MegaROM bank/window decode (not SCC+ or MegaRAM).
//! https://www.msx.org/wiki/MegaROM_Mappers#Konami_MegaROMs_with_SCC

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidRomSize(pub usize);
impl std::fmt::Display for InvalidRomSize {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Konami SCC ROM has {} bytes; expected a power of two from 32 to 512 KiB",
            self.0
        )
    }
}
impl std::error::Error for InvalidRomSize {}

pub struct KonamiSccRom {
    rom: Vec<u8>,
    banks: [u8; 4],
}
impl KonamiSccRom {
    pub fn new(rom: Vec<u8>) -> Result<Self, InvalidRomSize> {
        if !(32_768..=524_288).contains(&rom.len()) || !rom.len().is_power_of_two() {
            return Err(InvalidRomSize(rom.len()));
        }
        Ok(Self {
            rom,
            banks: [0, 1, 2, 3],
        })
    }
    pub fn banks(&self) -> &[u8; 4] {
        &self.banks
    }
    pub fn reset(&mut self) {
        self.banks = [0, 1, 2, 3];
    }
    pub fn scc_enabled(&self) -> bool {
        self.banks[2] & 0x3f == 0x3f
    }
    /// Only the actual 9800..9FFF window exposes SCC; ROM mirrors do not.
    pub fn scc_address(&self, address: u16) -> bool {
        self.scc_enabled() && (0x9800..=0x9fff).contains(&address)
    }
    pub fn read_rom(&self, address: u16) -> u8 {
        let page = ((usize::from(address) >> 13) + 2) & 3;
        let bank_mask = self.rom.len() / 8192 - 1;
        let bank = usize::from(self.banks[page]) & bank_mask;
        self.rom[bank * 8192 + usize::from(address & 0x1fff)]
    }
    /// Bank-control writes exist only in the four 2 KiB decoding windows.
    pub fn write_bank(&mut self, address: u16, value: u8) -> Option<u8> {
        if !(0x5000..=0xb7ff).contains(&address) || address & 0x1800 != 0x1000 {
            return None;
        }
        let page = ((address >> 13) - 2) as usize;
        self.banks[page] = value;
        Some(page as u8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn banking_and_rom_mirrors_do_not_expose_the_scc_in_the_low_mirror() {
        let mut bytes = vec![0; 128 * 1024];
        for (index, bank) in bytes.as_chunks_mut::<8192>().0.iter_mut().enumerate() {
            bank.fill(index as u8);
        }
        let mut cartridge = KonamiSccRom::new(bytes).unwrap();
        for (address, expected) in [
            (0, 2),
            (0x2000, 3),
            (0x4000, 0),
            (0x6000, 1),
            (0x8000, 2),
            (0xa000, 3),
            (0xc000, 0),
            (0xe000, 1),
        ] {
            assert_eq!(cartridge.read_rom(address), expected);
        }
        assert_eq!(cartridge.write_bank(0x57ff, 7), Some(0));
        assert_eq!(cartridge.read_rom(0x4000), 7);
        assert_eq!(cartridge.read_rom(0xc000), 7);
        assert_eq!(cartridge.write_bank(0x5800, 3), None);
        cartridge.write_bank(0x97ff, 0xbf);
        assert!(cartridge.scc_address(0x9800));
        assert!(cartridge.scc_address(0x9fff));
        assert!(!cartridge.scc_address(0x1800));
        cartridge.write_bank(0x9000, 0x20);
        assert!(!cartridge.scc_enabled());
    }
}
