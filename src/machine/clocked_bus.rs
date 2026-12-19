//! Clock each externally visible Z80 transfer before applying its side effect.
//! The decoder supplies internal gaps; remaining tail clocks are paid once by
//! Machine. Bare CPU instruction accounting stays independent of MSX M1 waits.
use super::MachineBus;
use crate::bus::Bus;

pub(super) struct ClockedBus<'a> {
    bus: &'a mut MachineBus,
}
impl<'a> ClockedBus<'a> {
    pub(super) fn new(bus: &'a mut MachineBus) -> Self {
        Self { bus }
    }
    fn clocks(&mut self, count: u32) {
        self.bus.advance_clock(count);
    }
}
impl Bus for ClockedBus<'_> {
    fn opcode_read(&mut self, address: u16) -> u8 {
        // T1/T2, the S1985 wait, and the T3 data sample; T4 refresh follows.
        self.clocks(4);
        let value = self.bus.read(address);
        self.clocks(1);
        value
    }
    fn nmi_read(&mut self, address: u16) -> u8 {
        self.clocks(3);
        let value = self.bus.read(address);
        self.clocks(2);
        value
    }
    fn read(&mut self, address: u16) -> u8 {
        self.clocks(3);
        self.bus.read(address)
    }
    fn write(&mut self, address: u16, value: u8) {
        self.clocks(3);
        self.bus.write(address, value);
    }
    fn input(&mut self, port: u16) -> u8 {
        self.clocks(4);
        self.bus.input(port)
    }
    fn output(&mut self, port: u16, value: u8) {
        self.clocks(4);
        self.bus.output(port, value);
    }
    fn internal_cycles(&mut self, cycles: u32) {
        self.clocks(cycles);
    }
}
