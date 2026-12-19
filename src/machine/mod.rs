//! Sony HB-F1XV composition. The CPU and bus own disjoint state; there are no
//! back pointers, device aliases, or host-clock dependencies.
mod bios;
mod cartridges;
mod clocked_bus;
pub use bios::{BiosError, BiosImages};
pub use cartridges::CartridgeSlotError;

use crate::{
    audio::AudioSystem,
    bus::{Bus, BusObserver, ObservedBus},
    cpu::Cpu,
    devices::{
        cartridge::Cartridge,
        chipset::S1985,
        fdc::Fdc,
        firmware::{Firmware, KanjiFont},
        memory::{InvalidRamSize, MapperRam, Slots},
        ppi::{Keyboard, Ppi},
        rtc::Rtc,
        vdp::Vdp,
    },
    peripherals::PeripheralHub,
};

#[derive(Debug)]
pub enum MachineError {
    Bios(BiosError),
    Ram(InvalidRamSize),
}
impl std::fmt::Display for MachineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Bios(error) => error.fmt(f),
            Self::Ram(error) => error.fmt(f),
        }
    }
}
impl std::error::Error for MachineError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(match self {
            Self::Bios(error) => error,
            Self::Ram(error) => error,
        })
    }
}
impl From<BiosError> for MachineError {
    fn from(error: BiosError) -> Self {
        Self::Bios(error)
    }
}
impl From<InvalidRamSize> for MachineError {
    fn from(error: InvalidRamSize) -> Self {
        Self::Ram(error)
    }
}
pub struct Machine {
    pub cpu: Cpu,
    pub bus: MachineBus,
    cpu_advanced_last_step: bool,
}
impl Machine {
    pub fn new(images: BiosImages) -> Result<Self, MachineError> {
        Self::with_ram(images, 65536)
    }
    pub fn with_ram(images: BiosImages, bytes: usize) -> Result<Self, MachineError> {
        Ok(Self {
            cpu: Cpu::default(),
            bus: MachineBus::new(images, bytes)?,
            cpu_advanced_last_step: true,
        })
    }
    pub fn cycles(&self) -> u64 {
        self.bus.cycles
    }
    pub fn frames(&self) -> u64 {
        self.bus.vdp.frames()
    }
    pub fn step(&mut self) -> u32 {
        if self.bus.peripherals.cpu_should_pause() {
            self.cpu_advanced_last_step = false;
            self.advance_clock(1);
            return 1;
        }
        self.cpu_advanced_last_step = true;
        self.cpu.set_irq(self.bus.vdp.irq(), 0xff);
        let before = self.bus.cycles;
        let core_cycles = self
            .cpu
            .step(&mut clocked_bus::ClockedBus::new(&mut self.bus));
        self.finish_step(core_cycles, before)
    }
    pub fn step_observed(&mut self, observer: &mut dyn BusObserver) -> u32 {
        if self.bus.peripherals.cpu_should_pause() {
            self.cpu_advanced_last_step = false;
            self.advance_clock(1);
            return 1;
        }
        self.cpu_advanced_last_step = true;
        self.cpu.set_irq(self.bus.vdp.irq(), 0xff);
        let before = self.bus.cycles;
        let mut clocked = clocked_bus::ClockedBus::new(&mut self.bus);
        let core_cycles = self.cpu.step(&mut ObservedBus::new(&mut clocked, observer));
        self.finish_step(core_cycles, before)
    }
    fn finish_step(&mut self, core_cycles: u32, before: u64) -> u32 {
        // S1985 adds one wait state to each memory opcode fetch (M1), not
        // interrupt acknowledgement. The CPU reports only genuine fetch M1s.
        let waits = self.cpu.m1_cycles_last_step();
        let cycles = core_cycles + waits;
        // CPU::t_states remains the bare Z80 accounting. Peripheral clocks
        // and the machine elapsed time include these external chipset waits.
        let elapsed = self.bus.cycles - before;
        assert!(
            elapsed <= u64::from(cycles),
            "CPU transfer clocks exceed instruction timing"
        );
        self.advance_clock(cycles - elapsed as u32);
        cycles
    }
    pub fn cpu_advanced_last_step(&self) -> bool {
        self.cpu_advanced_last_step
    }
    fn advance_clock(&mut self, cycles: u32) {
        self.bus.advance_clock(cycles);
    }
}

pub struct MachineBus {
    pub cycles: u64,
    pub slots: Slots,
    pub ram: MapperRam,
    pub vdp: Vdp,
    pub ppi: Ppi,
    pub keyboard: Keyboard,
    pub peripherals: PeripheralHub,
    pub audio: AudioSystem,
    cartridges: [Option<Cartridge>; 2],
    pub rtc: Rtc,
    pub firmware: Firmware,
    pub kanji: KanjiFont,
    pub chipset: S1985,
    bios: Vec<u8>,
    extension: Vec<u8>,
    disk: Vec<u8>,
    kanji_driver: Vec<u8>,
    music: Vec<u8>,
    pub reset_status: u8,
    pub system_control: u8,
    pub fdc: Fdc,
}
impl MachineBus {
    fn advance_clock(&mut self, cycles: u32) {
        self.cycles += u64::from(cycles);
        let before = self.vdp.frames();
        self.vdp.advance(cycles);
        self.peripherals.advance_to(self.cycles);
        for _ in before..self.vdp.frames() {
            self.peripherals.on_vsync();
        }
        self.fdc.advance(self.cycles);
        self.audio.advance_to(self.cycles);
    }
    pub fn new(images: BiosImages, ram_bytes: usize) -> Result<Self, MachineError> {
        images.validate()?;
        let ppi = Ppi::default();
        let mut audio = AudioSystem::default();
        // An input-mode C7 is not driving the speaker transistor. Readback
        // pull-ups do not create an audio edge; only an enabled output does.
        audio.click_write(ppi.control & 8 == 0 && ppi.port_c_pins() & 0x80 != 0, 0);
        Ok(Self {
            cycles: 0,
            slots: Slots::default(),
            ram: MapperRam::new(ram_bytes)?,
            vdp: Vdp::default(),
            ppi,
            keyboard: Keyboard::default(),
            peripherals: PeripheralHub::default(),
            audio,
            cartridges: [None, None],
            rtc: Rtc::default(),
            firmware: Firmware::new(images.firmware),
            kanji: KanjiFont::new(images.kanji_font),
            chipset: S1985::default(),
            bios: images.bios,
            extension: images.extension,
            disk: images.disk,
            kanji_driver: images.kanji_driver,
            music: images.music,
            reset_status: 0,
            system_control: 0x80,
            fdc: Fdc::default(),
        })
    }
    pub fn primary_select(&self) -> u8 {
        self.slots.primary
    }
    pub fn subslot_select(&self, primary: usize) -> u8 {
        self.slots.secondary[primary & 3]
    }
    pub fn read_memory(&mut self, address: u16) -> u8 {
        self.read(address)
    }
    pub fn write_memory(&mut self, address: u16, value: u8) {
        self.write(address, value);
    }
    fn read_fdc(&mut self, address: u16) -> u8 {
        match address & 0x3fff {
            0x3ff8..=0x3fff => self.fdc.read((address & 7) as u8, self.cycles),
            offset => self.disk[usize::from(offset)],
        }
    }
    fn write_fdc(&mut self, address: u16, value: u8) {
        if (0x7ff8..=0x7ffd).contains(&address) {
            self.fdc.write((address & 7) as u8, value, self.cycles);
        }
    }
}
impl Bus for MachineBus {
    fn read(&mut self, address: u16) -> u8 {
        if address == 0xffff
            && let Some(value) = self.slots.read_secondary()
        {
            return value;
        }
        let page = address >> 14;
        match self.slots.selected(address) {
            (slot @ 1..=2, 0) => self.read_cartridge(slot as u8, address),
            (0, 0) if page < 2 => self.bios[usize::from(address)],
            (0, 3) => self.firmware.read(address),
            (3, 0) => self.ram.read(address),
            (3, 1) if page == 0 => self.extension[usize::from(address)],
            (3, 1) if page == 1 || page == 2 => self.kanji_driver[usize::from(address - 0x4000)],
            (3, 2) if page == 1 => self.read_fdc(address),
            (3, 3) if page == 1 => self.music[usize::from(address - 0x4000)],
            _ => 255,
        }
    }
    fn write(&mut self, address: u16, value: u8) {
        if address == 0xffff && self.slots.write_secondary(value) {
            return;
        }
        match self.slots.selected(address) {
            (slot @ 1..=2, 0) => self.write_cartridge(slot as u8, address, value),
            (0, 3) => self.firmware.write(address, value),
            (3, 0) => self.ram.write(address, value),
            (3, 2) if address >> 14 == 1 => self.write_fdc(address, value),
            _ => {}
        }
    }
    fn input(&mut self, port: u16) -> u8 {
        let port = port as u8;
        let value = match port {
            0x40..=0x4f => self.chipset.read(port),
            0x90..=0x97 => self.peripherals.printer_read(port),
            0x98..=0x9f => self.vdp.read(port),
            0xa2 => {
                let pins = self
                    .peripherals
                    .psg_read(self.audio.psg().registers()[15], self.cycles);
                self.audio.psg_read_with_port_a(pins, self.cycles)
            }
            0xa8..=0xaf => {
                let raw = self.ppi.read(port, self.slots.primary, &self.keyboard);
                if port & 3 == 1 && self.ppi.control & 2 != 0 {
                    self.peripherals
                        .keyboard_row(self.ppi.selected_row(), raw, self.cycles)
                } else {
                    raw
                }
            }
            0xb5 if self.system_control & 128 != 0 => self.rtc.read(self.cycles),
            0xd8..=0xdb => self.kanji.read(port),
            0xf4 => self.reset_status,
            0xf5 => self.system_control,
            0xfc..=0xff => self.ram.read_register(usize::from(port & 3)),
            _ => 255,
        };
        self.peripherals.record_port_read(port, value, self.cycles);
        value
    }
    fn output(&mut self, port: u16, value: u8) {
        let port = port as u8;
        self.peripherals.record_port_write(port, value, self.cycles);
        match port {
            0x40..=0x4f => self.chipset.write(port, value),
            0x7c => self.fm_select(value),
            0x7d => self.fm_write(value),
            0x90..=0x97 => self.peripherals.printer_write(port, value, self.cycles),
            0x98..=0x9f => self.vdp.write(port, value),
            0xa0 => self.audio.psg_select(value, self.cycles),
            0xa1 => self.audio.psg_write(value, self.cycles),
            0xa8..=0xaf => {
                self.ppi.write(port, value);
                self.slots.primary = self.ppi.port_a_pins();
                let pins = self.ppi.port_c_pins();
                self.peripherals.ppi_c_write(pins, self.cycles);
                self.audio
                    .click_write(self.ppi.control & 8 == 0 && pins & 0x80 != 0, self.cycles);
            }
            0xb4 if self.system_control & 128 != 0 => self.rtc.select(value),
            0xb5 if self.system_control & 128 != 0 => self.rtc.write(value, self.cycles),
            0xd8..=0xdb => self.kanji.write(port, value),
            0xf4 => self.reset_status = value & 0x80,
            0xf5 => self.system_control = value,
            0xfc..=0xff => self.ram.segments[usize::from(port & 3)] = value,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actual_slot_population_and_unmapped_writes() {
        let mut images = BiosImages::test_images();
        images.bios[0] = 0xc3;
        images.extension[0] = 0x88;
        images.kanji_driver[0x4000] = 0x91;
        let mut bus = MachineBus::new(images, 65536).unwrap();
        assert_eq!(bus.read(0), 0xc3);
        bus.write(0, 4);
        assert_eq!(bus.read(0), 0xc3);
        bus.output(0xa8, 0xff);
        bus.write(0xffff, 0x15);
        assert_eq!(bus.read(0), 0x88);
        assert_eq!(bus.read(0x8000), 0x91);
        assert_eq!(bus.read(0xffff), 0xea);
        bus.write(0xffff, 0);
        bus.output(0xfc, 0);
        bus.write(0x1234, 0x56);
        assert_eq!(bus.read(0x1234), 0x56);
    }
    #[test]
    fn port_mirrors_and_rtc_gate() {
        let mut bus = MachineBus::new(BiosImages::test_images(), 65536).unwrap();
        bus.output(0xac, 0xe4);
        assert_eq!(bus.input(0x1a8), 0xe4);
        bus.output(0xb4, 13);
        bus.output(0xb5, 10);
        bus.output(0xb4, 0);
        assert_eq!(bus.input(0xb5), 0xfa);
        bus.output(0xf5, 0);
        assert_eq!(bus.input(0xb5), 255);
        bus.output(0x9d, 0x63);
        bus.output(0x9d, 0x87);
        assert_eq!(bus.vdp.registers()[7], 0x63);
    }
    #[test]
    fn invalid_machine_inputs_are_rejected_at_construction() {
        let mut images = BiosImages::test_images();
        images.bios.clear();
        assert!(matches!(
            Machine::new(images),
            Err(MachineError::Bios(BiosError::Size { .. }))
        ));
        assert!(matches!(
            Machine::with_ram(BiosImages::test_images(), 1024),
            Err(MachineError::Ram(_))
        ));
    }
    #[test]
    fn machine_waits_are_separate_from_cpu_and_irq_ack_is_not_an_opcode_fetch() {
        let mut images = BiosImages::test_images();
        images.bios[0] = 0;
        let mut machine = Machine::new(images).unwrap();
        assert_eq!(machine.step(), 5);
        assert_eq!(machine.cpu.t_states, 4);
        assert_eq!(machine.cycles(), 5);
        machine.cpu.iff1 = true;
        machine.cpu.iff2 = true;
        machine.cpu.im = 1;
        machine
            .bus
            .vdp
            .advance(crate::devices::vdp::CYCLES_PER_FRAME as u32);
        machine.bus.vdp.write_register(1, 0x20);
        assert_eq!(machine.step(), 13);
        assert_eq!(machine.cpu.m1_cycles_last_step(), 0);
        assert_eq!(machine.cpu.t_states, 17);
        assert_eq!(machine.cycles(), 18);
        assert_eq!(machine.cpu.regs.pc, 0x38);
    }
}

mod state;
