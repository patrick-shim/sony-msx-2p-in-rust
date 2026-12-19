//! S1985 slot selection and 16 KiB memory mapper.
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidRamSize(pub usize);
impl fmt::Display for InvalidRamSize {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "RAM size {} is unsupported; choose 64, 128, 256 or 512 KiB",
            self.0
        )
    }
}
impl std::error::Error for InvalidRamSize {}

pub struct MapperRam {
    bytes: Vec<u8>,
    pub segments: [u8; 4],
}
impl MapperRam {
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub fn new(size: usize) -> Result<Self, InvalidRamSize> {
        if ![65536, 131072, 262144, 524288].contains(&size) {
            return Err(InvalidRamSize(size));
        }
        // Deterministic power-on pattern from the Sony machine configuration.
        let bytes = (0..size)
            .map(|i| if (i / 256 + i % 2) % 2 == 0 { 0 } else { 255 })
            .collect();
        Ok(Self {
            bytes,
            segments: [0; 4],
        })
    }
    fn offset(&self, address: u16) -> usize {
        let page = usize::from(address >> 14);
        let bank = usize::from(self.segments[page]) & (self.bytes.len() / 16384 - 1);
        bank * 16384 + usize::from(address & 0x3fff)
    }
    pub fn read(&self, address: u16) -> u8 {
        self.bytes[self.offset(address)]
    }
    pub fn write(&mut self, address: u16, value: u8) {
        let offset = self.offset(address);
        self.bytes[offset] = value;
    }
    pub fn read_register(&self, page: usize) -> u8 {
        0x80 | (self.segments[page & 3] & 0x1f)
    }
}

#[derive(Default)]
pub struct Slots {
    pub primary: u8,
    pub secondary: [u8; 4],
}
impl Slots {
    pub fn primary_for(&self, address: u16) -> usize {
        usize::from((self.primary >> ((address >> 14) * 2)) & 3)
    }
    pub fn expanded(primary: usize) -> bool {
        primary == 0 || primary == 3
    }
    pub fn selected(&self, address: u16) -> (usize, usize) {
        let primary = self.primary_for(address);
        let sub = if Self::expanded(primary) {
            usize::from((self.secondary[primary] >> ((address >> 14) * 2)) & 3)
        } else {
            0
        };
        (primary, sub)
    }
    pub fn read_secondary(&self) -> Option<u8> {
        let primary = self.primary_for(0xffff);
        Self::expanded(primary).then(|| !self.secondary[primary])
    }
    pub fn write_secondary(&mut self, value: u8) -> bool {
        let primary = self.primary_for(0xffff);
        if Self::expanded(primary) {
            self.secondary[primary] = value;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn secondary_register_is_inverted_and_belongs_to_page_three_primary() {
        let mut slots = Slots {
            primary: 0xc0,
            ..Slots::default()
        };
        assert!(slots.write_secondary(0xa5));
        assert_eq!(slots.read_secondary(), Some(0x5a));
        assert_eq!(slots.selected(0x4000), (0, 0));
        slots.primary = 0x40;
        assert!(!slots.write_secondary(0x33));
        assert_eq!(slots.read_secondary(), None);
        assert_eq!(slots.secondary[3], 0xa5);
    }
    #[test]
    fn mapper_physical_fold_and_chipset_readback_are_different_masks() {
        let mut ram = MapperRam::new(65536).unwrap();
        ram.segments[0] = 0xfe;
        ram.write(42, 0x71);
        ram.segments[1] = 2;
        assert_eq!(ram.read(0x402a), 0x71);
        assert_eq!(ram.read_register(0), 0x9e);
        assert!(MapperRam::new(98304).is_err());
        let mut large = MapperRam::new(524288).unwrap();
        large.segments[0] = 31;
        large.write(0x3fff, 0xb3);
        assert_eq!(large.bytes[524287], 0xb3);
    }
}

mod state;
