//! Optional bounded cartridge events; disabled tracing allocates no buffer.
use super::{AudioWrite, CartridgeError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CartridgeTraceConfig {
    pub start_cycle: u64,
    pub end_cycle: Option<u64>,
    pub max_events: usize,
    pub banks: bool,
    pub sram: bool,
    pub control: bool,
    pub audio: bool,
    pub errors: bool,
}
impl Default for CartridgeTraceConfig {
    fn default() -> Self {
        Self {
            start_cycle: 0,
            end_cycle: None,
            max_events: 10000,
            banks: true,
            sram: false,
            control: true,
            audio: true,
            errors: true,
        }
    }
}
impl CartridgeTraceConfig {
    pub fn validate(self) -> Result<(), CartridgeError> {
        if self.end_cycle.is_some_and(|end| end <= self.start_cycle) {
            return Err(CartridgeError::TraceWindow);
        }
        if self.max_events > 1_000_000 {
            return Err(CartridgeError::TraceLimit);
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapperFault {
    UnmappedRomBank { requested: u16 },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Bank {
        slot: u8,
        requested: u16,
        resolved: Option<u16>,
    },
    SramWrite {
        address: u16,
        offset: usize,
        value: u8,
        changed: bool,
    },
    SramDirty {
        dirty: bool,
        version: u64,
    },
    Control {
        address: u16,
        value: u8,
        sram_enabled: bool,
        fm_io_enabled: bool,
        scc_enabled: bool,
    },
    Audio {
        effect: AudioWrite,
    },
    Error {
        error: MapperFault,
    },
    Reset,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CartridgeEvent {
    pub cycle: u64,
    pub event: Event,
}
#[derive(Debug)]
pub struct CartridgeTrace {
    config: CartridgeTraceConfig,
    events: Vec<CartridgeEvent>,
    dropped: u64,
}
impl CartridgeTrace {
    pub fn new(config: CartridgeTraceConfig) -> Result<Self, CartridgeError> {
        config.validate()?;
        Ok(Self {
            config,
            events: Vec::new(),
            dropped: 0,
        })
    }
    pub fn config(&self) -> CartridgeTraceConfig {
        self.config
    }
    pub fn events(&self) -> &[CartridgeEvent] {
        &self.events
    }
    pub fn dropped(&self) -> u64 {
        self.dropped
    }
    pub(super) fn record(&mut self, cycle: u64, event: Event) {
        if cycle < self.config.start_cycle || self.config.end_cycle.is_some_and(|end| cycle >= end)
        {
            return;
        }
        let enabled = match event {
            Event::Bank { .. } => self.config.banks,
            Event::SramWrite { .. } | Event::SramDirty { .. } => self.config.sram,
            Event::Control { .. } | Event::Reset => self.config.control,
            Event::Audio { .. } => self.config.audio,
            Event::Error { .. } => self.config.errors,
        };
        if !enabled {
            return;
        }
        if self.events.len() < self.config.max_events {
            self.events.push(CartridgeEvent { cycle, event });
        } else {
            self.dropped = self.dropped.saturating_add(1);
        }
    }
}
