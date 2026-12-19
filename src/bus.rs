//! The CPU's only dependency: byte transfers on a 16-bit memory and I/O bus.
//! A bus owns routing; the CPU never retains references to devices or its owner.

pub trait Bus {
    fn read(&mut self, address: u16) -> u8;
    fn write(&mut self, address: u16, value: u8);
    /// M1 data read, distinct from a three-T-state operand transfer. Simple
    /// instruction-test buses retain the ordinary read contract.
    fn opcode_read(&mut self, address: u16) -> u8 {
        self.read(address)
    }
    /// NMI's ignored five-T-state read does not receive the MSX M1 wait.
    fn nmi_read(&mut self, address: u16) -> u8 {
        self.read(address)
    }
    /// Internal CPU clocks between externally visible transfers.
    fn internal_cycles(&mut self, _cycles: u32) {}
    fn input(&mut self, _port: u16) -> u8 {
        0xff
    }
    fn output(&mut self, _port: u16, _value: u8) {}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusAccess {
    MemoryRead,
    MemoryWrite,
    PortRead,
    PortWrite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BusEvent {
    pub access: BusAccess,
    pub address: u16,
    pub value: u8,
}

/// Receives transfers after their actual side effects. An observer must not read
/// the emulated bus again: read-to-clear registers are observable hardware state.
pub trait BusObserver {
    fn observe(&mut self, event: BusEvent);
}

pub struct ObservedBus<'a, B: Bus> {
    inner: &'a mut B,
    observer: &'a mut dyn BusObserver,
}

impl<'a, B: Bus> ObservedBus<'a, B> {
    pub fn new(inner: &'a mut B, observer: &'a mut dyn BusObserver) -> Self {
        Self { inner, observer }
    }
}

impl<B: Bus> Bus for ObservedBus<'_, B> {
    fn opcode_read(&mut self, address: u16) -> u8 {
        let value = self.inner.opcode_read(address);
        self.observer.observe(BusEvent {
            access: BusAccess::MemoryRead,
            address,
            value,
        });
        value
    }
    fn nmi_read(&mut self, address: u16) -> u8 {
        let value = self.inner.nmi_read(address);
        self.observer.observe(BusEvent {
            access: BusAccess::MemoryRead,
            address,
            value,
        });
        value
    }
    fn internal_cycles(&mut self, cycles: u32) {
        self.inner.internal_cycles(cycles);
    }
    fn read(&mut self, address: u16) -> u8 {
        let value = self.inner.read(address);
        self.observer.observe(BusEvent {
            access: BusAccess::MemoryRead,
            address,
            value,
        });
        value
    }
    fn write(&mut self, address: u16, value: u8) {
        self.inner.write(address, value);
        self.observer.observe(BusEvent {
            access: BusAccess::MemoryWrite,
            address,
            value,
        });
    }
    fn input(&mut self, port: u16) -> u8 {
        let value = self.inner.input(port);
        self.observer.observe(BusEvent {
            access: BusAccess::PortRead,
            address: port,
            value,
        });
        value
    }
    fn output(&mut self, port: u16, value: u8) {
        self.inner.output(port, value);
        self.observer.observe(BusEvent {
            access: BusAccess::PortWrite,
            address: port,
            value,
        });
    }
}

/// A fully owned memory bus for instruction tests and CP/M exercisers.
pub struct FlatMemory {
    pub bytes: Box<[u8; 65536]>,
}

impl Default for FlatMemory {
    fn default() -> Self {
        Self {
            bytes: Box::new([0; 65536]),
        }
    }
}

impl Bus for FlatMemory {
    fn read(&mut self, address: u16) -> u8 {
        self.bytes[address as usize]
    }
    fn write(&mut self, address: u16, value: u8) {
        self.bytes[address as usize] = value;
    }
}
