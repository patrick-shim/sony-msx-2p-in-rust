//! Opt-in, bounded disk diagnostics. Events contain values, never device
//! references, paths or host timestamps. Recording cannot advance emulation.
use super::FddMode;

#[derive(Debug, Clone, Copy)]
pub struct DiskTraceConfig {
    pub start_cycle: u64,
    pub end_cycle: Option<u64>,
    pub max_events: usize,
    pub transfers: bool,
    pub registers: bool,
    pub status_reads: bool,
    pub commands: bool,
    pub status: bool,
    pub sector_commits: bool,
    pub selection: bool,
    pub media: bool,
}
impl Default for DiskTraceConfig {
    fn default() -> Self {
        Self {
            start_cycle: 0,
            end_cycle: None,
            max_events: 10_000,
            transfers: false,
            registers: false,
            status_reads: false,
            commands: true,
            status: true,
            sector_commits: true,
            selection: true,
            media: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Commands,
    Status,
    StatusReads,
    Registers,
    Transfers,
    SectorCommits,
    Selection,
    Media,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Mode {
        mode: FddMode,
    },
    Command {
        value: u8,
    },
    Status {
        value: u8,
    },
    RegisterRead {
        index: u8,
        value: u8,
    },
    RegisterWrite {
        index: u8,
        value: u8,
    },
    Drq {
        asserted: bool,
        index: usize,
    },
    Intrq {
        asserted: bool,
    },
    Byte {
        write: bool,
        index: usize,
        value: u8,
        substituted: bool,
    },
    Complete {
        status: u8,
    },
    Seek {
        track: u8,
    },
    MediaChanged,
    Error {
        status: u8,
    },
    Selection {
        side: u8,
        drive: u8,
        available: bool,
        motor: bool,
    },
    Media {
        inserted: bool,
        generation: u64,
        write_protected: bool,
    },
    SectorCommit {
        track: u8,
        side: u8,
        sector: u8,
        bytes: usize,
        deleted: bool,
    },
}
impl Event {
    pub fn category(&self) -> Category {
        match self {
            Self::Command { .. } | Self::Complete { .. } | Self::Error { .. } => Category::Commands,
            Self::Status { .. } => Category::StatusReads,
            Self::RegisterRead { .. } | Self::RegisterWrite { .. } => Category::Registers,
            Self::Drq { .. } | Self::Byte { .. } => Category::Transfers,
            Self::Intrq { .. } => Category::Status,
            Self::SectorCommit { .. } => Category::SectorCommits,
            Self::Mode { .. } | Self::Selection { .. } | Self::Seek { .. } => Category::Selection,
            Self::MediaChanged | Self::Media { .. } => Category::Media,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskEvent {
    pub cycle: u64,
    pub event: Event,
}

pub struct DiskTrace {
    config: DiskTraceConfig,
    events: Vec<DiskEvent>,
    dropped: u64,
}
impl DiskTrace {
    pub fn new(config: DiskTraceConfig) -> Self {
        Self {
            config,
            events: Vec::new(),
            dropped: 0,
        }
    }
    pub fn events(&self) -> &[DiskEvent] {
        &self.events
    }
    pub fn dropped(&self) -> u64 {
        self.dropped
    }
    pub fn record(&mut self, cycle: u64, event: Event) {
        if cycle < self.config.start_cycle || self.config.end_cycle.is_some_and(|end| cycle >= end)
        {
            return;
        }
        let enabled = match event.category() {
            Category::Commands => self.config.commands,
            Category::Status => self.config.status,
            Category::StatusReads => self.config.status_reads,
            Category::Registers => self.config.registers,
            Category::Transfers => self.config.transfers,
            Category::SectorCommits => self.config.sector_commits,
            Category::Selection => self.config.selection,
            Category::Media => self.config.media,
        };
        if !enabled {
            return;
        }
        if self.events.len() == self.config.max_events {
            self.dropped = self.dropped.saturating_add(1);
            return;
        }
        self.events.push(DiskEvent { cycle, event });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn window_is_half_open_and_optional_byte_events_do_not_consume_the_cap() {
        let mut trace = DiskTrace::new(DiskTraceConfig {
            start_cycle: 10,
            end_cycle: Some(20),
            max_events: 2,
            ..Default::default()
        });
        trace.record(9, Event::Command { value: 0 });
        trace.record(10, Event::Command { value: 0x80 });
        trace.record(
            11,
            Event::Byte {
                write: false,
                index: 0,
                value: 0x55,
                substituted: false,
            },
        );
        trace.record(12, Event::Status { value: 1 });
        trace.record(13, Event::Intrq { asserted: true });
        trace.record(14, Event::Complete { status: 0 });
        trace.record(20, Event::Command { value: 0xd8 });
        assert_eq!(
            trace
                .events()
                .iter()
                .map(|entry| entry.cycle)
                .collect::<Vec<_>>(),
            vec![10, 13]
        );
        assert_eq!(trace.dropped(), 1);
    }
    #[test]
    fn zero_capacity_and_category_switches_never_grow_the_capture() {
        let mut trace = DiskTrace::new(DiskTraceConfig {
            max_events: 0,
            commands: false,
            transfers: true,
            ..Default::default()
        });
        trace.record(0, Event::Command { value: 0 });
        for index in 0..100 {
            trace.record(
                index as u64,
                Event::Byte {
                    write: true,
                    index,
                    value: 0,
                    substituted: true,
                },
            );
        }
        assert!(trace.events().is_empty());
        assert_eq!(trace.dropped(), 100);
    }
}
