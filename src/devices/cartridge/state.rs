//! Mutable board state; immutable image and physical board must match first.
use super::*;
use crate::state::{
    StateError,
    codec::{Reader, StateCodec, Writer},
};
impl StateCodec for Cartridge {
    fn encode(&self, out: &mut Writer) -> Result<(), StateError> {
        let Self {
            kind: _,
            rom: _,
            banks: _,
            requested_banks: _,
            mapped_banks: _,
            sram: _,
            sram_pages: _,
            sram_select_bit: _,
            fm_control: _,
            fm_bank: _,
            magic: _,
            sound_mode: _,
            sound_ram: _,
            trace: _,
        } = self;

        self.kind.to_string().encode(out)?;
        self.rom.len().encode(out)?;
        crate::diagnostics::digest::sha256(&self.rom).encode(out)?;
        self.banks.encode(out)?;
        self.requested_banks.encode(out)?;
        self.mapped_banks.encode(out)?;
        self.sram.encode(out)?;
        self.sram_pages.encode(out)?;
        self.sram_select_bit.encode(out)?;
        self.fm_control.encode(out)?;
        self.fm_bank.encode(out)?;
        self.magic.encode(out)?;
        self.sound_mode.encode(out)?;
        self.sound_ram.encode(out)
    }
    fn decode(&mut self, input: &mut Reader<'_>) -> Result<(), StateError> {
        let expected_sram_select_bit = self.sram_select_bit;
        let mut kind = String::new();
        kind.decode(input)?;
        let mut len = 0usize;
        len.decode(input)?;
        let mut hash = [0; 32];
        hash.decode(input)?;
        if kind != self.kind.to_string()
            || len != self.rom.len()
            || hash != crate::diagnostics::digest::sha256(&self.rom)
        {
            return Err(StateError::Mismatch("cartridge ROM or board"));
        }
        self.banks.decode(input)?;
        self.requested_banks.decode(input)?;
        self.mapped_banks.decode(input)?;
        self.sram.decode(input)?;
        self.sram_pages.decode(input)?;
        self.sram_select_bit.decode(input)?;
        self.fm_control.decode(input)?;
        self.fm_bank.decode(input)?;
        self.magic.decode(input)?;
        self.sound_mode.decode(input)?;
        self.sound_ram.decode(input)?;
        self.trace = None;
        let allowed_sram_pages = match self.kind {
            MapperKind::FmPac => 0x04,
            MapperKind::GameMaster2 => 0x38,
            MapperKind::Ascii8Sram32 | MapperKind::KoeiSram8 => 0x34,
            MapperKind::Ascii8Sram2
            | MapperKind::Ascii8Sram8
            | MapperKind::WizardrySram8
            | MapperKind::Ascii16Sram2
            | MapperKind::Ascii16Sram8 => 0x3c,
            _ => 0,
        };
        if self
            .mapped_banks
            .iter()
            .flatten()
            .any(|bank| usize::from(*bank) >= self.rom.len() / 8192)
            || self.sram.as_ref().map(Sram::len) != self.kind.sram_size()
            || self.sound_ram.as_ref().map(|ram| ram.len())
                != self.kind.is_sound_cartridge().then_some(self.rom.len())
            || self.sram_pages & !allowed_sram_pages != 0
            || self.sram_select_bit != expected_sram_select_bit
            || self.fm_control & !0x11 != 0
            || self.fm_bank > 3
            || self.sound_mode & !0x37 != 0
        {
            return Err(StateError::Invalid("cartridge mapping state"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checked_payload_cannot_enable_sram_without_storage_or_outside_physical_windows() {
        for (kind, size, pages) in [
            (MapperKind::Normal, 32768, 1),
            (MapperKind::GameMaster2, 131072, 1),
            (MapperKind::Ascii8Sram32, 32768, 2),
            (MapperKind::FmPac, 65536, 0x80),
        ] {
            let mut forged = Cartridge::new(kind, vec![0; size]).unwrap();
            forged.sram_pages = pages;
            let mut encoded = Writer::new();
            forged.encode(&mut encoded).unwrap();
            let bytes = encoded.into_bytes();
            let mut candidate = Cartridge::new(kind, vec![0; size]).unwrap();
            assert!(
                candidate.decode(&mut Reader::new(&bytes)).is_err(),
                "{kind}"
            );
        }
    }
}
