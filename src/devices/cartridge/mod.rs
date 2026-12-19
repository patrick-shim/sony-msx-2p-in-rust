//! Owned cartridge ROM banking, battery SRAM and optional bounded events.
//! Sound windows return actions for the machine's audio system; this domain
//! contains no synthesizer, device back reference, host clock or filesystem.
//!
//! Generic/Mirrored bank fallback preserves the reference's whole-bank image
//! convention for odd image sizes: use a valid requested bank directly, and
//! only apply the image-size address mask when the request is out of range.
//! Konami's five bank lines instead leave absent banks open bus. ASCII page
//! mirrors vary by board; these explicit ASCII profiles expose only 4000..BFFF.
//! `Normal` is an explicit fixed placement, without header guessing: 8/16/32K
//! dumps start at 4000 (8K repeats inside that 16K page); 48/64K start at 0000.
//! Other pages are open bus. It is separate from the source's `Mirrored` type.
pub mod catalog;
pub mod detection;
mod kind;
pub mod konami_scc;
mod sha1;
mod sound_cartridge;
pub mod trace;
pub use detection::{DetectionConfidence, DetectionDecision, DetectionReport, detect_rom};
pub use kind::MapperKind;

use crate::devices::sram::{Sram, SramSnapshot};
use trace::{CartridgeTrace, CartridgeTraceConfig, Event, MapperFault};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CartridgeError {
    RomSize { kind: MapperKind, size: usize },
    UnknownMapper(String),
    TraceLimit,
    TraceWindow,
}
impl std::fmt::Display for CartridgeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RomSize { kind, size } => write!(
                formatter,
                "invalid {kind} ROM length {size}; expected whole {}-byte banks up to {} bytes{}",
                kind.bank_size(),
                kind.max_rom_size(),
                if matches!(
                    kind,
                    MapperKind::Ascii8Sram2 | MapperKind::Ascii8Sram8 | MapperKind::Ascii8Sram32
                ) {
                    ", with a power-of-two SRAM-profile ROM size"
                } else {
                    ""
                }
            ),
            Self::UnknownMapper(name) => write!(formatter, "unknown cartridge mapper '{name}'"),
            Self::TraceLimit => formatter.write_str("cartridge trace cannot exceed 1000000 events"),
            Self::TraceWindow => {
                formatter.write_str("cartridge trace end must exceed its start cycle")
            }
        }
    }
}
impl std::error::Error for CartridgeError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioWrite {
    Scc { register: u8, value: u8 },
    FmSelect { value: u8 },
    FmData { value: u8 },
    SccMode { plus: bool },
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WriteOutcome {
    pub effect: Option<AudioWrite>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CartridgeSnapshot {
    pub kind: MapperKind,
    pub rom_bytes: usize,
    /// Raw registers for the four 8K regions 4000,6000,8000,A000.
    /// The two halves of a 16K region contain the same 16K register value.
    pub banks: [u8; 4],
    /// Requested and resolved ROM banks in eight physical CPU 8K regions.
    pub requested_banks: [u16; 8],
    pub mapped_banks: [Option<u16>; 8],
    /// Bit n means CPU 8K region n maps SRAM instead of ROM.
    pub sram_pages: u8,
    pub sram_select_bit: u8,
    pub sram: Option<SramSnapshot>,
    pub scc_enabled: bool,
    pub sound_mode: u8,
    pub fm_control: u8,
    pub fm_bank: u8,
    pub magic: [u8; 2],
    pub sram_enabled: bool,
}

#[derive(Debug)]
pub struct Cartridge {
    kind: MapperKind,
    rom: Box<[u8]>,
    banks: [u8; 4],
    requested_banks: [u16; 8],
    mapped_banks: [Option<u16>; 8],
    sram: Option<Sram>,
    sram_pages: u8,
    sram_select_bit: u8,
    fm_control: u8,
    fm_bank: u8,
    magic: [u8; 2],
    sound_mode: u8,
    sound_ram: Option<Box<[u8]>>,
    trace: Option<CartridgeTrace>,
}
impl Cartridge {
    pub fn new(kind: MapperKind, rom: Vec<u8>) -> Result<Self, CartridgeError> {
        kind.validate_size(rom.len())?;
        let sram_select_bit = match kind {
            MapperKind::Ascii8Sram2
            | MapperKind::Ascii8Sram8
            | MapperKind::Ascii8Sram32
            | MapperKind::KoeiSram8 => (rom.len() / 8192) as u8,
            MapperKind::Ascii16Sram2 | MapperKind::Ascii16Sram8 | MapperKind::GameMaster2 => 0x10,
            MapperKind::WizardrySram8 => 0x80,
            _ => 0,
        };
        let sram = kind
            .sram_size()
            .map(|size| Sram::new(size, if kind == MapperKind::FmPac { 0 } else { 0xff }));
        let sound_ram = kind
            .is_sound_cartridge()
            .then(|| rom.clone().into_boxed_slice());
        let mut cartridge = Self {
            kind,
            rom: rom.into_boxed_slice(),
            banks: [0; 4],
            requested_banks: [0; 8],
            mapped_banks: [None; 8],
            sram,
            sram_pages: 0,
            sram_select_bit,
            fm_control: 0,
            fm_bank: 0,
            magic: [0; 2],
            sound_mode: 0,
            sound_ram,
            trace: None,
        };
        cartridge.reset(0);
        Ok(cartridge)
    }
    pub fn kind(&self) -> MapperKind {
        self.kind
    }
    pub fn rom(&self) -> &[u8] {
        &self.rom
    }
    pub fn banks(&self) -> &[u8; 4] {
        &self.banks
    }
    pub fn sram(&self) -> Option<&Sram> {
        self.sram.as_ref()
    }
    pub fn sram_mut(&mut self) -> Option<&mut Sram> {
        self.sram.as_mut()
    }
    pub fn scc_enabled(&self) -> bool {
        self.kind.has_scc()
            && if self.scc_plus_mode() {
                self.banks[3] & 0x80 != 0
            } else {
                self.banks[2] & 0x3f == 0x3f
            }
    }
    pub fn scc_address(&self, address: u16) -> bool {
        self.scc_enabled()
            && if self.scc_plus_mode() {
                (0xb800..0xbffe).contains(&address)
            } else {
                (0x9800..=0x9fff).contains(&address)
            }
    }
    pub fn scc_plus_mode(&self) -> bool {
        self.kind.is_sound_cartridge() && self.sound_mode & 0x20 != 0
    }
    pub fn sound_ram(&self) -> Option<&[u8]> {
        self.sound_ram.as_deref()
    }
    /// A physical sound cartridge contains RAM, not a fabricated game ROM.
    /// `new` can also accept an exact-size initial RAM dump for diagnostics.
    pub fn sound_cartridge(kind: MapperKind) -> Result<Self, CartridgeError> {
        let size = kind.sound_ram_size().ok_or_else(|| {
            CartridgeError::UnknownMapper(format!("{kind} is not a sound cartridge"))
        })?;
        Self::new(kind, vec![0xff; size])
    }
    pub fn fm_io_enabled(&self) -> bool {
        self.kind.has_fm() && self.fm_control & 1 != 0
    }
    pub fn sram_enabled(&self) -> bool {
        self.sram_pages != 0
    }
    pub fn trace(&self) -> Option<&CartridgeTrace> {
        self.trace.as_ref()
    }
    pub fn set_trace(
        &mut self,
        config: Option<CartridgeTraceConfig>,
    ) -> Result<(), CartridgeError> {
        self.trace = config.map(CartridgeTrace::new).transpose()?;
        Ok(())
    }
    pub fn snapshot(&self) -> CartridgeSnapshot {
        CartridgeSnapshot {
            kind: self.kind,
            rom_bytes: self.rom.len(),
            banks: self.banks,
            requested_banks: self.requested_banks,
            mapped_banks: self.mapped_banks,
            sram_pages: self.sram_pages,
            sram_select_bit: self.sram_select_bit,
            sram: self.sram.as_ref().map(Sram::snapshot),
            scc_enabled: self.scc_enabled(),
            sound_mode: self.sound_mode,
            fm_control: self.fm_control,
            fm_bank: self.fm_bank,
            magic: self.magic,
            sram_enabled: self.sram_enabled(),
        }
    }
    /// Reset mapper controls, preserving battery data, dirty state and trace.
    pub fn reset(&mut self, now: u64) {
        self.banks = [0; 4];
        self.requested_banks = [0; 8];
        self.mapped_banks = [None; 8];
        self.sram_pages = 0;
        self.fm_control = 0;
        self.fm_bank = 0;
        self.magic = [0; 2];
        self.sound_mode = 0;
        match self.kind {
            MapperKind::Mirrored => {
                for slot in 0..8 {
                    self.map_rom(slot, slot as u16, now);
                }
            }
            MapperKind::Mirrored4000 => {
                for slot in 0..8 {
                    self.map_rom(slot, (slot as u16).wrapping_sub(2), now);
                }
            }
            MapperKind::Normal => {
                if self.rom.len() == 8192 {
                    self.map_rom(2, 0, now);
                    self.map_rom(3, 0, now);
                } else {
                    let first = if self.rom.len() <= 32768 { 2 } else { 0 };
                    for bank in 0..self.rom.len() / 8192 {
                        self.map_rom(first + bank, bank as u16, now);
                    }
                }
            }
            MapperKind::Page2 => {
                self.map_rom(4, 0, now);
                self.map_rom(5, u16::from(self.rom.len() == 16384), now);
            }
            MapperKind::Generic8k => {
                for slot in 2..6 {
                    self.select8(slot, (slot - 2) as u8, now);
                }
            }
            MapperKind::Generic16k => {
                self.select16(1, 0, now);
                self.select16(2, 1, now);
            }
            MapperKind::Ascii8
            | MapperKind::Ascii8Sram2
            | MapperKind::Ascii8Sram8
            | MapperKind::Ascii8Sram32 => {
                for slot in 2..6 {
                    self.select8(slot, 0, now);
                }
            }
            MapperKind::KoeiSram8 | MapperKind::WizardrySram8 => {
                for slot in 2..6 {
                    self.select8(slot, 0, now);
                }
            }
            MapperKind::GameMaster2 => {
                for slot in 2..6 {
                    self.select8(slot, (slot - 2) as u8, now);
                }
            }
            MapperKind::RType => {
                self.select16(1, 15, now);
                self.select16(2, 0, now);
            }
            MapperKind::Ascii16 | MapperKind::Ascii16Sram2 | MapperKind::Ascii16Sram8 => {
                self.select16(1, 0, now);
                self.select16(2, 0, now);
            }
            MapperKind::Konami | MapperKind::KonamiScc | MapperKind::KonamiSccExtended => {
                for slot in 2..6 {
                    self.select_konami(slot, (slot - 2) as u8, now);
                }
            }
            MapperKind::Snatcher | MapperKind::SdSnatcher | MapperKind::SccI128 => {
                for slot in 2..6 {
                    self.set_register(slot, (slot - 2) as u8);
                }
            }
            MapperKind::FmPac => self.refresh_fmpac_mapping(now),
        }
        self.record(now, Event::Reset);
    }
    /// Audio-window bytes are supplied by the machine, not by mapper ROM.
    pub fn read(&self, address: u16) -> u8 {
        if self.scc_address(address) {
            return 0xff;
        }
        if self.kind.is_sound_cartridge() {
            return self.sound_ram_offset(address).map_or(0xff, |index| {
                self.sound_ram.as_ref().expect("sound RAM")[index]
            });
        }
        if self.kind == MapperKind::FmPac {
            if !(0x4000..0x8000).contains(&address) {
                return 0xff;
            }
            match address {
                0x7ff6 => return self.fm_control,
                0x7ff7 => return self.fm_bank,
                0x5ffe | 0x5fff if self.sram_enabled() => {
                    return self.magic[usize::from(address & 1)];
                }
                _ => {}
            }
            if self.sram_enabled() && address >= 0x6000 {
                return 0xff;
            }
        }
        let slot = usize::from(address >> 13);
        if self.sram_pages & (1 << slot) != 0 {
            let sram = self.sram.as_ref().expect("SRAM mapping owns storage");
            let offset = self.sram_offset(address);
            return sram.read(offset);
        }
        self.mapped_banks[slot].map_or(0xff, |bank| {
            self.rom[usize::from(bank) * 8192 + usize::from(address & 0x1fff)]
        })
    }
    pub fn peek(&self, address: u16) -> u8 {
        self.read(address)
    }
    pub fn write(&mut self, address: u16, value: u8, now: u64) -> WriteOutcome {
        if self.kind.is_sound_cartridge() {
            return self.write_sound_cartridge(address, value, now);
        }
        if self.scc_address(address) {
            return self.audio_effect(
                AudioWrite::Scc {
                    register: address as u8,
                    value,
                },
                now,
            );
        }
        if self.kind == MapperKind::FmPac {
            return self.write_fmpac(address, value, now);
        }
        let slot = usize::from(address >> 13);
        match self.kind {
            MapperKind::Mirrored
            | MapperKind::Mirrored4000
            | MapperKind::Normal
            | MapperKind::Page2 => {}
            MapperKind::Generic8k => self.select8(slot, value, now),
            MapperKind::Generic16k => self.select16(usize::from(address >> 14), value, now),
            MapperKind::Ascii8
            | MapperKind::Ascii8Sram2
            | MapperKind::Ascii8Sram8
            | MapperKind::Ascii8Sram32 => {
                if (0x6000..0x8000).contains(&address) {
                    let target = usize::from((address >> 11) & 3) + 2;
                    self.select_ascii8(target, value, now);
                } else {
                    self.write_ascii_sram(address, value, now);
                }
            }
            MapperKind::KoeiSram8 | MapperKind::WizardrySram8 => {
                if (0x6000..0x8000).contains(&address) {
                    self.select_ascii8(usize::from((address >> 11) & 3) + 2, value, now);
                } else {
                    self.write_ascii_sram(address, value, now);
                }
            }
            MapperKind::Ascii16 | MapperKind::Ascii16Sram2 | MapperKind::Ascii16Sram8 => {
                if (0x6000..0x7800).contains(&address) && address & 0x0800 == 0 {
                    let target = usize::from((address >> 12) & 1) + 1;
                    self.select_ascii16(target, value, now);
                } else {
                    self.write_ascii_sram(address, value, now);
                }
            }
            MapperKind::GameMaster2 => {
                if (0x6000..0xb000).contains(&address) && address & 0x1000 == 0 {
                    self.set_register(slot, value);
                    if value & 0x10 != 0 {
                        self.map_sram(slot);
                    } else {
                        self.map_rom(slot, u16::from(value & 15), now);
                    }
                } else if (0xb000..0xc000).contains(&address) && self.sram_pages & (1 << slot) != 0
                {
                    self.write_sram(address, self.sram_offset(address), value, now);
                }
            }
            MapperKind::RType => {
                if (0x7000..0x8000).contains(&address) {
                    let bank = if value & 0x10 != 0 {
                        16 + (value & 7)
                    } else {
                        value & 15
                    };
                    self.select16(2, bank, now);
                }
            }
            MapperKind::Konami => {
                if (0x6000..0xc000).contains(&address) {
                    self.select_konami(slot, value, now);
                }
            }
            MapperKind::KonamiScc | MapperKind::KonamiSccExtended => {
                if (0x5000..0xc000).contains(&address) && address & 0x1800 == 0x1000 {
                    self.select_konami(slot, value, now);
                    if slot == 4 {
                        self.record_control(address, value, now);
                    }
                }
            }
            MapperKind::FmPac => unreachable!(),
            MapperKind::Snatcher | MapperKind::SdSnatcher | MapperKind::SccI128 => unreachable!(),
        }
        WriteOutcome::default()
    }
    fn record(&mut self, now: u64, event: Event) {
        if let Some(trace) = &mut self.trace {
            trace.record(now, event);
        }
    }
    fn audio_effect(&mut self, effect: AudioWrite, now: u64) -> WriteOutcome {
        self.record(now, Event::Audio { effect });
        WriteOutcome {
            effect: Some(effect),
        }
    }
    fn map_rom(&mut self, slot: usize, requested: u16, now: u64) {
        let count = self.rom.len() / 8192;
        let mask = if self.kind == MapperKind::Konami {
            31
        } else {
            count - 1
        };
        let request = usize::from(requested);
        let bank = if request < count {
            request
        } else {
            request & mask
        };
        let resolved = (bank < count).then_some(bank as u16);
        self.requested_banks[slot] = requested;
        self.mapped_banks[slot] = resolved;
        self.sram_pages &= !(1 << slot);
        self.record(
            now,
            Event::Bank {
                slot: slot as u8,
                requested,
                resolved,
            },
        );
        if resolved.is_none() {
            self.record(
                now,
                Event::Error {
                    error: MapperFault::UnmappedRomBank { requested },
                },
            );
        }
    }
    fn set_register(&mut self, slot: usize, value: u8) {
        if (2..6).contains(&slot) {
            self.banks[slot - 2] = value;
        }
    }
    fn select8(&mut self, slot: usize, value: u8, now: u64) {
        self.set_register(slot, value);
        self.map_rom(slot, u16::from(value), now);
    }
    fn select16(&mut self, page: usize, value: u8, now: u64) {
        let slot = page * 2;
        self.set_register(slot, value);
        self.set_register(slot + 1, value);
        self.map_rom(slot, u16::from(value) * 2, now);
        self.map_rom(slot + 1, u16::from(value) * 2 + 1, now);
    }
    fn select_konami(&mut self, slot: usize, value: u8, now: u64) {
        self.select8(slot, value, now);
        let mirror = if self.kind == MapperKind::Konami {
            if slot < 4 { slot - 2 } else { slot + 2 }
        } else if slot < 4 {
            slot + 4
        } else {
            slot - 4
        };
        self.map_rom(mirror, u16::from(value), now);
    }
    fn select_ascii8(&mut self, slot: usize, value: u8, now: u64) {
        if self.sram_select_bit != 0 && value & self.sram_select_bit != 0 {
            self.set_register(slot, value);
            if matches!(self.kind, MapperKind::Ascii8Sram32 | MapperKind::KoeiSram8) && slot == 3 {
                // The 6000h region is the control-register window, not a
                // writable Koei SRAM window. Unsupported SRAM selection has
                // no backing ROM or RAM byte driver there.
                self.mapped_banks[slot] = None;
                self.sram_pages &= !(1 << slot);
            } else {
                self.map_sram(slot);
            }
            self.record_control(0x6000 + ((slot - 2) as u16) * 0x800, value, now);
        } else {
            self.select8(slot, value, now);
        }
    }
    fn select_ascii16(&mut self, page: usize, value: u8, now: u64) {
        if self.sram_select_bit != 0 && value & 0x10 != 0 {
            for slot in page * 2..page * 2 + 2 {
                self.set_register(slot, value);
                self.map_sram(slot);
            }
            self.record_control(if page == 1 { 0x6000 } else { 0x7000 }, value, now);
        } else {
            let bank = if self.sram_select_bit != 0 {
                value & 15
            } else {
                value
            };
            self.select16(page, bank, now);
            self.set_register(page * 2, value);
            self.set_register(page * 2 + 1, value);
        }
    }
    fn map_sram(&mut self, slot: usize) {
        self.mapped_banks[slot] = None;
        self.sram_pages |= 1 << slot;
    }
    fn write_ascii_sram(&mut self, address: u16, value: u8, now: u64) {
        // SRAM reads work on page 1, but writes are wired only on page 2.
        let writable = (0x8000..0xc000).contains(&address)
            || matches!(self.kind, MapperKind::Ascii8Sram32 | MapperKind::KoeiSram8)
                && (0x4000..0x6000).contains(&address);
        if writable && self.sram_pages & (1 << (address >> 13)) != 0 {
            let offset = self.sram_offset(address);
            self.write_sram(address, offset, value, now);
        }
    }
    fn sram_offset(&self, address: u16) -> usize {
        if self.kind == MapperKind::GameMaster2 {
            let register = self.banks[usize::from(address >> 13) - 2];
            usize::from(register & 0x20) * 128 + usize::from(address & 0x0fff)
        } else if self.kind == MapperKind::Ascii8Sram32 {
            // LZ93A13 SRAM enable is the bit above the ROM address bits;
            // the low two bank-register bits drive the 32 KB SRAM A13/A14.
            // Koei board identification: MAME's CC0 msx2_cart.xml sangoku2
            // (TAS-8M308-03A/CXK58257SP, SHA1 25ffc7e8...), corroborated by
            // the documented KoeiSRAM32 hardware register behavior.
            let slot = usize::from(address >> 13) - 2;
            usize::from(self.banks[slot] & 3) * 8192 + usize::from(address & 0x1fff)
        } else if self.kind == MapperKind::FmPac {
            usize::from(address & 0x1fff)
        } else {
            usize::from(address)
                & (self.sram.as_ref().expect("SRAM mapping owns storage").len() - 1)
        }
    }
    fn write_sram(&mut self, address: u16, offset: usize, value: u8, now: u64) {
        let sram = self.sram.as_mut().expect("SRAM mapping owns storage");
        let was_dirty = sram.dirty();
        let changed = sram.write(offset, value);
        let dirty = sram.dirty();
        let version = sram.version();
        self.record(
            now,
            Event::SramWrite {
                address,
                offset,
                value,
                changed,
            },
        );
        if was_dirty != dirty {
            self.record(now, Event::SramDirty { dirty, version });
        }
    }
    fn record_control(&mut self, address: u16, value: u8, now: u64) {
        self.record(
            now,
            Event::Control {
                address,
                value,
                sram_enabled: self.sram_enabled(),
                fm_io_enabled: self.fm_io_enabled(),
                scc_enabled: self.scc_enabled(),
            },
        );
    }
    fn refresh_fmpac_mapping(&mut self, now: u64) {
        if self.magic == [0x4d, 0x69] {
            self.map_sram(2);
            self.mapped_banks[3] = None;
        } else {
            let bank = self.fm_bank as usize % (self.rom.len() / 16384);
            self.map_rom(2, (bank * 2) as u16, now);
            self.map_rom(3, (bank * 2 + 1) as u16, now);
        }
    }
    fn write_fmpac(&mut self, address: u16, value: u8, now: u64) -> WriteOutcome {
        if !(0x4000..0x8000).contains(&address) {
            return WriteOutcome::default();
        }
        match address {
            0x5ffe | 0x5fff => {
                if self.fm_control & 0x10 == 0 {
                    self.magic[usize::from(address & 1)] = value;
                    self.refresh_fmpac_mapping(now);
                    self.record_control(address, value, now);
                }
            }
            0x7ff4 => return self.audio_effect(AudioWrite::FmSelect { value }, now),
            0x7ff5 => return self.audio_effect(AudioWrite::FmData { value }, now),
            0x7ff6 => {
                self.fm_control = value & 0x11;
                if self.fm_control & 0x10 != 0 {
                    self.magic = [0; 2];
                    self.refresh_fmpac_mapping(now);
                }
                self.record_control(address, value, now);
            }
            0x7ff7 => {
                self.fm_bank = value & 3;
                self.refresh_fmpac_mapping(now);
                self.record_control(address, value, now);
            }
            _ => {
                if self.sram_enabled() && address < 0x5ffe {
                    self.write_sram(address, usize::from(address & 0x1fff), value, now);
                }
            }
        }
        WriteOutcome::default()
    }
}

mod state;
