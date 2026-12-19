//! Full owned execution state. Build/validate a candidate before publication.
use super::*;
use crate::devices::cartridge::MapperKind;
use crate::state::{
    CartridgeIdentity, ImageIdentity, StateError, StateMetadata,
    codec::{Reader, StateCodec, Writer},
};

impl Machine {
    pub fn save_state(&self) -> Result<Vec<u8>, StateError> {
        let mut out = Writer::new();
        self.state_identity().encode(&mut out)?;
        self.cpu.encode(&mut out)?;
        self.cpu_advanced_last_step.encode(&mut out)?;
        self.bus.encode(&mut out)?;
        crate::state::pack(&out.bytes)
    }
    /// Checks format/integrity before returning resource requirements. No files
    /// are opened and no hardware or host observers are touched.
    pub fn state_metadata(bytes: &[u8]) -> Result<StateMetadata, StateError> {
        let payload = crate::state::unpack(bytes)?;
        let mut input = Reader::new(payload);
        let mut metadata = StateMetadata::default();
        metadata.decode(&mut input)?;
        Ok(metadata)
    }
    /// Fresh-session entry point: ROMs remain outside the save file. Disk and
    /// cassette mutable state are embedded, independent of the host originals.
    pub fn from_state(
        bytes: &[u8],
        images: BiosImages,
        cartridges: [Option<(MapperKind, Vec<u8>)>; 2],
    ) -> Result<Self, StateError> {
        let payload = crate::state::unpack(bytes)?;
        let mut input = Reader::new(payload);
        let mut metadata = StateMetadata::default();
        metadata.decode(&mut input)?;
        let mut candidate = Machine::with_ram(images, metadata.ram_bytes)
            .map_err(|_| StateError::Mismatch("firmware or RAM configuration"))?;
        for (index, cart) in cartridges.into_iter().enumerate() {
            if let Some((kind, rom)) = cart {
                candidate
                    .bus
                    .load_cartridge(index as u8 + 1, kind, rom)
                    .map_err(|_| StateError::Mismatch("cartridge resources"))?;
            }
        }
        let identity = candidate.state_identity();
        if identity.firmware != metadata.firmware || identity.cartridges != metadata.cartridges {
            return Err(StateError::Mismatch("BIOS, firmware or cartridge identity"));
        }
        candidate.cpu.decode(&mut input)?;
        candidate.cpu_advanced_last_step.decode(&mut input)?;
        candidate.bus.decode(&mut input)?;
        input.finish()?;
        if candidate.bus.ram.bytes().len() != metadata.ram_bytes
            || candidate.state_identity().disk != metadata.disk
        {
            return Err(StateError::Invalid("embedded memory/media identity"));
        }
        if candidate.cpu.t_states > candidate.bus.cycles
            || candidate.bus.audio.snapshot().cycle != candidate.bus.cycles
            || candidate.bus.vdp.cycles() != candidate.bus.cycles
            || candidate.bus.fdc.snapshot().last_cycle != candidate.bus.cycles
        {
            return Err(StateError::Invalid("machine clocks disagree"));
        }
        Ok(candidate)
    }
    pub fn restored_state(&self, bytes: &[u8]) -> Result<Self, StateError> {
        let carts = std::array::from_fn(|index| {
            self.bus.cartridges[index]
                .as_ref()
                .map(|cart| (cart.kind(), cart.rom().to_vec()))
        });
        Self::from_state(bytes, self.bus.state_bios(), carts)
    }
    /// Atomic replacement. Live playback is reattached only after all checks;
    /// traces/captures are host observers and restart separately.
    pub fn restore_state(&mut self, bytes: &[u8]) -> Result<(), StateError> {
        let mut candidate = self.restored_state(bytes)?;
        let queue = self.bus.audio.live_queue().cloned();
        candidate.bus.audio.set_live_queue(queue);
        *self = candidate;
        Ok(())
    }
    fn state_identity(&self) -> StateMetadata {
        StateMetadata {
            ram_bytes: self.bus.ram.bytes().len(),
            firmware: [
                self.bus.bios.as_slice(),
                self.bus.extension.as_slice(),
                self.bus.disk.as_slice(),
                self.bus.kanji_driver.as_slice(),
                self.bus.music.as_slice(),
                self.bus.kanji.image(),
                self.bus.firmware.image(),
            ]
            .map(ImageIdentity::of),
            cartridges: std::array::from_fn(|index| {
                self.bus.cartridges[index]
                    .as_ref()
                    .map(|cart| CartridgeIdentity {
                        mapper: cart.kind().to_string(),
                        image: ImageIdentity::of(cart.rom()),
                    })
            }),
            disk: self
                .bus
                .fdc
                .image()
                .map(|image| ImageIdentity::of(&image.state_bytes())),
        }
    }
}
impl MachineBus {
    fn state_bios(&self) -> BiosImages {
        BiosImages {
            bios: self.bios.clone(),
            extension: self.extension.clone(),
            disk: self.disk.clone(),
            kanji_driver: self.kanji_driver.clone(),
            music: self.music.clone(),
            kanji_font: self.kanji.image().to_vec(),
            firmware: self.firmware.image().to_vec(),
        }
    }
}
impl StateCodec for MachineBus {
    fn encode(&self, out: &mut Writer) -> Result<(), StateError> {
        let Self {
            cycles: _,
            slots: _,
            ram: _,
            vdp: _,
            ppi: _,
            keyboard: _,
            peripherals: _,
            audio: _,
            cartridges: _,
            rtc: _,
            firmware: _,
            kanji: _,
            chipset: _,
            bios: _,
            extension: _,
            disk: _,
            kanji_driver: _,
            music: _,
            reset_status: _,
            system_control: _,
            fdc: _,
        } = self;

        self.cycles.encode(out)?;
        self.slots.encode(out)?;
        self.ram.encode(out)?;
        self.vdp.encode(out)?;
        self.ppi.encode(out)?;
        self.keyboard.encode(out)?;
        self.peripherals.encode(out)?;
        self.audio.encode(out)?;
        for cart in &self.cartridges {
            cart.is_some().encode(out)?;
            if let Some(cart) = cart {
                cart.encode(out)?;
            }
        }
        self.rtc.encode(out)?;
        self.firmware.encode(out)?;
        self.kanji.encode(out)?;
        self.chipset.encode(out)?;
        self.reset_status.encode(out)?;
        self.system_control.encode(out)?;
        self.fdc.encode(out)
    }
    fn decode(&mut self, input: &mut Reader<'_>) -> Result<(), StateError> {
        self.cycles.decode(input)?;
        if self.cycles > u64::MAX / 4 {
            return Err(StateError::Invalid("machine time range"));
        }
        self.slots.decode(input)?;
        self.ram.decode(input)?;
        self.vdp.decode(input)?;
        self.ppi.decode(input)?;
        self.keyboard.decode(input)?;
        self.peripherals.decode(input)?;
        self.audio.decode(input)?;
        for cart in &mut self.cartridges {
            let mut present = false;
            present.decode(input)?;
            if present != cart.is_some() {
                return Err(StateError::Mismatch("cartridge connector"));
            }
            if let Some(cart) = cart {
                cart.decode(input)?;
            }
        }
        self.rtc.decode(input)?;
        self.firmware.decode(input)?;
        self.kanji.decode(input)?;
        self.chipset.decode(input)?;
        self.reset_status.decode(input)?;
        self.system_control.decode(input)?;
        self.fdc.decode(input)
    }
}
