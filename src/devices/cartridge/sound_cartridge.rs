//! SCC-I memory/mode wiring, independently expressed from the programmer's
//! register map: MSX Top Secret §9.7 and the original board users' measurements
//! https://www.msx.org/es/node/3154 . Plus enable uses raw bank-register bit 7,
//! not an effective RAM address: hardware observation https://github.com/openMSX/openMSX/issues/1992 .
use super::{AudioWrite, Cartridge, MapperKind, WriteOutcome};

impl Cartridge {
    fn sound_region(address: u16) -> usize {
        match address >> 13 {
            0 => 2,
            1 => 3,
            2 => 0,
            3 => 1,
            4 => 2,
            5 => 3,
            6 => 0,
            _ => 1,
        }
    }
    pub(super) fn sound_ram_offset(&self, address: u16) -> Option<usize> {
        let bank = usize::from(self.banks[Self::sound_region(address)] & 15);
        let bank = match self.kind {
            MapperKind::Snatcher if bank < 8 => bank,
            MapperKind::SdSnatcher if bank >= 8 => bank - 8,
            MapperKind::SccI128 => bank,
            _ => return None,
        };
        Some(bank * 8192 + usize::from(address & 0x1fff))
    }
    pub(super) fn write_sound_cartridge(
        &mut self,
        address: u16,
        value: u8,
        now: u64,
    ) -> WriteOutcome {
        // Both aliases always remain accessible, including all-RAM mode.
        if matches!(address, 0xbffe | 0xbfff) {
            self.sound_mode = value & 0x37;
            self.record_control(address, value, now);
            return self.audio_effect(
                AudioWrite::SccMode {
                    plus: self.scc_plus_mode(),
                },
                now,
            );
        }
        let region = Self::sound_region(address);
        let ram_mode =
            self.sound_mode & 0x10 != 0 || region < 3 && self.sound_mode & (1 << region) != 0;
        if ram_mode {
            if let Some(offset) = self.sound_ram_offset(address) {
                self.sound_ram.as_mut().expect("sound RAM")[offset] = value;
            }
        } else if self.scc_address(address) {
            return self.audio_effect(
                AudioWrite::Scc {
                    register: address as u8,
                    value,
                },
                now,
            );
        } else if (0x5000..0xb800).contains(&address) && address & 0x1800 == 0x1000 {
            self.banks[region] = value;
            self.record_control(address, value, now);
        }
        WriteOutcome::default()
    }
}
