//! Bounded, explicitly owned audio events. Device reads are never repeated.
use super::mixer::Levels;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chip {
    Psg,
    Scc,
    Ym2413,
    Scc2,
    FmPac1,
    FmPac2,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioTraceConfig {
    pub start_cycle: u64,
    pub end_cycle: Option<u64>,
    pub max_events: usize,
    pub registers: bool,
    pub reads: bool,
    pub samples: bool,
}
impl Default for AudioTraceConfig {
    fn default() -> Self {
        Self {
            start_cycle: 0,
            end_cycle: None,
            max_events: 10_000,
            registers: true,
            reads: false,
            samples: false,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Select {
        chip: Chip,
        value: u8,
    },
    Write {
        chip: Chip,
        register: u8,
        value: u8,
    },
    Read {
        chip: Chip,
        register: u8,
        value: u8,
    },
    Frame {
        index: u64,
        levels: Levels,
        pcm: i16,
        clipped: bool,
    },
    SccAttached {
        attached: bool,
    },
    SccBank {
        slot: u8,
        page: u8,
        value: u8,
        enabled: bool,
    },
    SlotAttached {
        slot: u8,
        fm: bool,
        attached: bool,
    },
    Click {
        level: bool,
    },
    Reset,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioEvent {
    pub cycle: u64,
    pub event: Event,
}
pub struct AudioTrace {
    config: AudioTraceConfig,
    events: Vec<AudioEvent>,
    dropped: u64,
}
impl AudioTrace {
    pub fn new(config: AudioTraceConfig) -> Self {
        Self {
            config,
            events: Vec::new(),
            dropped: 0,
        }
    }
    pub fn events(&self) -> &[AudioEvent] {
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
            Event::Read { .. } => self.config.reads,
            Event::Frame { .. } => self.config.samples,
            Event::Select { .. }
            | Event::Write { .. }
            | Event::SccBank { .. }
            | Event::Click { .. } => self.config.registers,
            _ => true,
        };
        if !enabled {
            return;
        }
        if self.events.len() < self.config.max_events {
            self.events.push(AudioEvent { cycle, event });
        } else {
            self.dropped = self.dropped.saturating_add(1);
        }
    }
}
