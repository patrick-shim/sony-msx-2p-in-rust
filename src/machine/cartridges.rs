//! External connectors and audio composition. Mappers themselves own neither
//! synthesizers nor host persistence handles.
use super::MachineBus;
use crate::devices::cartridge::{AudioWrite, Cartridge, CartridgeError, MapperKind};

#[derive(Debug)]
pub enum CartridgeSlotError {
    InvalidSlot(u8),
    Mapper(CartridgeError),
    Dirty(u8),
}
impl std::fmt::Display for CartridgeSlotError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidSlot(slot) => write!(f, "cartridge slot {slot} is invalid; use 1 or 2"),
            Self::Mapper(error) => error.fmt(f),
            Self::Dirty(slot) => write!(
                f,
                "cartridge {slot} has unsaved SRAM; persist or explicitly discard it before removal/replacement"
            ),
        }
    }
}
impl std::error::Error for CartridgeSlotError {}
impl From<CartridgeError> for CartridgeSlotError {
    fn from(error: CartridgeError) -> Self {
        Self::Mapper(error)
    }
}
fn index(slot: u8) -> Result<usize, CartridgeSlotError> {
    if (1..=2).contains(&slot) {
        Ok(usize::from(slot - 1))
    } else {
        Err(CartridgeSlotError::InvalidSlot(slot))
    }
}
impl MachineBus {
    pub fn cartridge(&self, slot: u8) -> Option<&Cartridge> {
        self.cartridges
            .get(usize::from(slot.wrapping_sub(1)))
            .and_then(Option::as_ref)
    }
    /// Host persistence acknowledgement/debug access. Emulated mutations must
    /// use the machine bus so mapped audio changes synchronize first.
    pub fn cartridge_mut(&mut self, slot: u8) -> Option<&mut Cartridge> {
        self.cartridges
            .get_mut(usize::from(slot.wrapping_sub(1)))
            .and_then(Option::as_mut)
    }
    pub fn load_cartridge(
        &mut self,
        slot: u8,
        kind: MapperKind,
        rom: Vec<u8>,
    ) -> Result<(), CartridgeSlotError> {
        index(slot)?;
        self.insert_cartridge(slot, Cartridge::new(kind, rom)?)
    }
    pub fn insert_cartridge(
        &mut self,
        slot: u8,
        cartridge: Cartridge,
    ) -> Result<(), CartridgeSlotError> {
        let index = index(slot)?;
        if self.cartridges[index]
            .as_ref()
            .and_then(Cartridge::sram)
            .is_some_and(|sram| sram.dirty())
        {
            return Err(CartridgeSlotError::Dirty(slot));
        }
        self.audio.detach_scc_in_slot(slot, self.cycles);
        self.audio.detach_fmpac(slot, self.cycles);
        if cartridge.kind().has_scc() {
            self.audio.attach_scc_in_slot(slot, self.cycles);
        }
        if cartridge.kind().has_fm() {
            self.audio.attach_fmpac(slot, self.cycles);
        }
        self.cartridges[index] = Some(cartridge);
        Ok(())
    }
    pub fn unload_cartridge(&mut self, slot: u8) -> Result<Option<Cartridge>, CartridgeSlotError> {
        let index = index(slot)?;
        if self.cartridges[index]
            .as_ref()
            .and_then(Cartridge::sram)
            .is_some_and(|sram| sram.dirty())
        {
            return Err(CartridgeSlotError::Dirty(slot));
        }
        self.audio.detach_scc_in_slot(slot, self.cycles);
        self.audio.detach_fmpac(slot, self.cycles);
        Ok(self.cartridges[index].take())
    }
    pub fn reset_cartridge(&mut self, slot: u8) -> Result<(), CartridgeSlotError> {
        let index = index(slot)?;
        if let Some(cartridge) = &mut self.cartridges[index] {
            cartridge.reset(self.cycles);
            if cartridge.kind().has_scc() {
                self.audio.attach_scc_in_slot(slot, self.cycles);
            }
            if cartridge.kind().has_fm() {
                self.audio.attach_fmpac(slot, self.cycles);
            }
        }
        Ok(())
    }
    /// Compatibility convenience for the original M5 slot-one API.
    pub fn load_scc_cartridge(&mut self, rom: Vec<u8>) -> Result<(), CartridgeSlotError> {
        if !(32768..=524288).contains(&rom.len()) || !rom.len().is_power_of_two() {
            return Err(CartridgeError::RomSize {
                kind: MapperKind::KonamiScc,
                size: rom.len(),
            }
            .into());
        }
        self.load_cartridge(1, MapperKind::KonamiScc, rom)
    }
    pub fn unload_scc_cartridge(&mut self) {
        if self.scc_cartridge().is_some() {
            let _ = self.unload_cartridge(1);
        }
    }
    pub fn scc_cartridge(&self) -> Option<&Cartridge> {
        self.cartridge(1)
            .filter(|cartridge| cartridge.kind().has_scc())
    }
    pub(super) fn read_cartridge(&mut self, slot: u8, address: u16) -> u8 {
        let Some(cartridge) = self.cartridge(slot) else {
            return 255;
        };
        if cartridge.scc_address(address) {
            self.audio
                .scc_read_in_slot(slot, address as u8, self.cycles)
        } else {
            cartridge.read(address)
        }
    }
    pub(super) fn write_cartridge(&mut self, slot: u8, address: u16, value: u8) {
        let now = self.cycles;
        let Some(cartridge) = self.cartridge_mut(slot) else {
            return;
        };
        let outcome = cartridge.write(address, value, now);
        let bank_event = if cartridge.kind().has_scc()
            && (0x5000..=0xb7ff).contains(&address)
            && address & 0x1800 == 0x1000
        {
            Some((((address >> 13) - 2) as u8, cartridge.scc_enabled()))
        } else {
            None
        };
        if let Some((page, enabled)) = bank_event {
            self.audio.trace_scc_bank(slot, page, value, enabled, now);
        }
        match outcome.effect {
            Some(AudioWrite::Scc { register, value }) => {
                self.audio.scc_write_in_slot(slot, register, value, now)
            }
            Some(AudioWrite::SccMode { plus }) => {
                self.audio.scc_set_plus_mode_in_slot(slot, plus, now)
            }
            Some(AudioWrite::FmSelect { value }) => self.audio.fmpac_select(slot, value, now),
            Some(AudioWrite::FmData { value }) => self.audio.fmpac_write(slot, value, now),
            None => {}
        }
    }
    pub(super) fn fm_select(&mut self, value: u8) {
        self.audio.ym2413_select(value, self.cycles);
        for slot in 1..=2 {
            if self.cartridge(slot).is_some_and(Cartridge::fm_io_enabled) {
                self.audio.fmpac_select(slot, value, self.cycles);
            }
        }
    }
    pub(super) fn fm_write(&mut self, value: u8) {
        self.audio.ym2413_write(value, self.cycles);
        for slot in 1..=2 {
            if self.cartridge(slot).is_some_and(Cartridge::fm_io_enabled) {
                self.audio.fmpac_write(slot, value, self.cycles);
            }
        }
    }
}
