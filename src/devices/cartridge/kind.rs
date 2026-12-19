use super::CartridgeError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapperKind {
    Mirrored,
    /// Whole-image mirroring with the first ROM byte at CPU address 4000h.
    Mirrored4000,
    Normal,
    /// Fixed plain ROM at 8000h..BFFFh, including BASIC cartridges.
    Page2,
    Generic8k,
    Generic16k,
    Ascii8,
    Ascii16,
    Konami,
    KonamiScc,
    /// SCC register layout with eight ROM bank lines for large conversions.
    KonamiSccExtended,
    GameMaster2,
    RType,
    /// SCC-I sound cartridges with writable, volatile memory (not battery SRAM).
    Snatcher,
    SdSnatcher,
    SccI128,
    FmPac,
    Ascii8Sram2,
    Ascii8Sram8,
    /// Koei board: four 8 KB SRAM banks, also accessible at 4000h.
    Ascii8Sram32,
    KoeiSram8,
    WizardrySram8,
    Ascii16Sram2,
    Ascii16Sram8,
}
impl MapperKind {
    pub const ALL: [Self; 24] = [
        Self::Mirrored,
        Self::Mirrored4000,
        Self::Normal,
        Self::Page2,
        Self::Generic8k,
        Self::Generic16k,
        Self::Ascii8,
        Self::Ascii16,
        Self::Konami,
        Self::KonamiScc,
        Self::KonamiSccExtended,
        Self::GameMaster2,
        Self::RType,
        Self::Snatcher,
        Self::SdSnatcher,
        Self::SccI128,
        Self::FmPac,
        Self::Ascii8Sram2,
        Self::Ascii8Sram8,
        Self::Ascii8Sram32,
        Self::KoeiSram8,
        Self::WizardrySram8,
        Self::Ascii16Sram2,
        Self::Ascii16Sram8,
    ];
    pub const fn name(self) -> &'static str {
        match self {
            Self::Mirrored => "Mirrored",
            Self::Mirrored4000 => "Mirrored4000",
            Self::Normal => "Normal",
            Self::Page2 => "Page2",
            Self::Generic8k => "8kB",
            Self::Generic16k => "16kB",
            Self::Ascii8 => "ASCII8",
            Self::Ascii16 => "ASCII16",
            Self::Konami => "Konami",
            Self::KonamiScc => "KonamiSCC",
            Self::KonamiSccExtended => "KonamiSCCExtended",
            Self::GameMaster2 => "GameMaster2",
            Self::RType => "RType",
            Self::Snatcher => "Snatcher",
            Self::SdSnatcher => "SDSnatcher",
            Self::SccI128 => "SCCI128",
            Self::FmPac => "FMPAC",
            Self::Ascii8Sram2 => "ASCII8SRAM2",
            Self::Ascii8Sram8 => "ASCII8SRAM8",
            Self::Ascii8Sram32 => "KoeiSRAM32",
            Self::KoeiSram8 => "KoeiSRAM8",
            Self::WizardrySram8 => "WizardrySRAM8",
            Self::Ascii16Sram2 => "ASCII16SRAM2",
            Self::Ascii16Sram8 => "ASCII16SRAM8",
        }
    }
    pub const fn has_scc(self) -> bool {
        matches!(
            self,
            Self::KonamiScc
                | Self::KonamiSccExtended
                | Self::Snatcher
                | Self::SdSnatcher
                | Self::SccI128
        )
    }
    pub const fn is_sound_cartridge(self) -> bool {
        matches!(self, Self::Snatcher | Self::SdSnatcher | Self::SccI128)
    }
    pub const fn sound_ram_size(self) -> Option<usize> {
        match self {
            Self::Snatcher | Self::SdSnatcher => Some(65536),
            Self::SccI128 => Some(131072),
            _ => None,
        }
    }
    pub const fn has_fm(self) -> bool {
        matches!(self, Self::FmPac)
    }
    pub const fn sram_size(self) -> Option<usize> {
        match self {
            Self::FmPac => Some(8190),
            Self::Ascii8Sram2 | Self::Ascii16Sram2 => Some(2048),
            Self::Ascii8Sram8 | Self::Ascii16Sram8 | Self::KoeiSram8 | Self::WizardrySram8 => {
                Some(8192)
            }
            Self::Ascii8Sram32 => Some(32768),
            Self::GameMaster2 => Some(8192),
            _ => None,
        }
    }
    pub const fn bank_size(self) -> usize {
        match self {
            Self::Generic16k
            | Self::Ascii16
            | Self::Ascii16Sram2
            | Self::Ascii16Sram8
            | Self::FmPac => 16384,
            Self::RType => 16384,
            _ => 8192,
        }
    }
    pub const fn max_rom_size(self) -> usize {
        match self {
            Self::Page2 => 16384,
            Self::Snatcher | Self::SdSnatcher => 65536,
            Self::SccI128 => 131072,
            Self::GameMaster2 => 131072,
            Self::RType => 393216,
            Self::Mirrored4000 => 49152,
            Self::Mirrored | Self::Normal | Self::FmPac => 65536,
            Self::Konami | Self::Ascii16Sram2 | Self::Ascii16Sram8 => 262144,
            Self::KonamiScc => 524288,
            Self::Ascii8Sram2
            | Self::Ascii8Sram8
            | Self::Ascii8Sram32
            | Self::KoeiSram8
            | Self::WizardrySram8 => 1048576,
            Self::Generic16k | Self::Ascii16 => 4194304,
            _ => 2097152,
        }
    }
    pub fn validate_size(self, size: usize) -> Result<(), CartridgeError> {
        let sram_ascii8 = matches!(
            self,
            Self::Ascii8Sram2
                | Self::Ascii8Sram8
                | Self::Ascii8Sram32
                | Self::KoeiSram8
                | Self::WizardrySram8
        );
        if size == 0
            || size > self.max_rom_size()
            || !size.is_multiple_of(self.bank_size())
            || sram_ascii8 && !size.is_power_of_two()
            || self == Self::Normal && ![8192, 16384, 32768, 49152, 65536].contains(&size)
            || self.is_sound_cartridge() && Some(size) != self.sound_ram_size()
            || self == Self::RType && size != 393216
            || self == Self::GameMaster2 && size != 131072
        {
            Err(CartridgeError::RomSize { kind: self, size })
        } else {
            Ok(())
        }
    }
}
impl std::fmt::Display for MapperKind {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.name())
    }
}
impl std::str::FromStr for MapperKind {
    type Err = CartridgeError;
    fn from_str(name: &str) -> Result<Self, Self::Err> {
        if name.eq_ignore_ascii_case("ASCII8SRAM32") {
            return Ok(Self::Ascii8Sram32);
        }
        Self::ALL
            .into_iter()
            .find(|kind| kind.name().eq_ignore_ascii_case(name))
            .ok_or_else(|| CartridgeError::UnknownMapper(name.to_owned()))
    }
}
