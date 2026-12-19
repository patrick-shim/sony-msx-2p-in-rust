//! Bounded, opt-in, typed graphics events. Devices perform no file I/O.

#[derive(Debug, Clone, Copy)]
pub struct GraphicsTraceConfig {
    pub start_cycle: u64,
    pub end_cycle: Option<u64>,
    pub max_events: usize,
    pub vram_writes: bool,
    pub scanlines: bool,
}
impl Default for GraphicsTraceConfig {
    fn default() -> Self {
        Self {
            start_cycle: 0,
            end_cycle: None,
            max_events: 10_000,
            vram_writes: false,
            scanlines: false,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Register {
        register: u8,
        old: u8,
        value: u8,
    },
    Palette {
        index: u8,
        color: u16,
    },
    VramWrite {
        physical_address: u32,
        value: u8,
    },
    Command {
        code: u8,
        parameters: [u8; 15],
    },
    CommandStatus {
        status: u8,
        color: u8,
        border_x: u16,
    },
    SpriteStatus {
        status: u8,
        collision_x: u16,
        collision_y: u16,
    },
    StatusRead {
        register: u8,
        value: u8,
    },
    Scanline {
        line: u16,
    },
    Frame {
        number: u64,
        field: bool,
    },
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphicsEvent {
    pub cycle: u64,
    pub event: Event,
}
pub struct GraphicsTrace {
    config: GraphicsTraceConfig,
    events: Vec<GraphicsEvent>,
    dropped: u64,
}
impl GraphicsTrace {
    pub fn new(config: GraphicsTraceConfig) -> Self {
        Self {
            config,
            events: Vec::new(),
            dropped: 0,
        }
    }
    pub fn record(&mut self, cycle: u64, event: Event) {
        if cycle < self.config.start_cycle || self.config.end_cycle.is_some_and(|end| cycle >= end)
        {
            return;
        }
        if matches!(event, Event::VramWrite { .. }) && !self.config.vram_writes {
            return;
        }
        if matches!(event, Event::Scanline { .. }) && !self.config.scanlines {
            return;
        }
        if self.events.len() >= self.config.max_events {
            self.dropped = self.dropped.saturating_add(1);
            return;
        }
        self.events.push(GraphicsEvent { cycle, event });
    }
    pub fn events(&self) -> &[GraphicsEvent] {
        &self.events
    }
    pub fn dropped(&self) -> u64 {
        self.dropped
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn graphics_events_have_a_hard_bound_and_a_cycle_window() {
        let mut trace = GraphicsTrace::new(GraphicsTraceConfig {
            start_cycle: 10,
            end_cycle: Some(20),
            max_events: 2,
            ..Default::default()
        });
        for cycle in [9, 10, 11, 12, 20] {
            trace.record(
                cycle,
                Event::StatusRead {
                    register: 2,
                    value: 0,
                },
            );
        }
        assert_eq!(trace.events().len(), 2);
        assert_eq!(trace.dropped(), 1);
        trace.record(
            15,
            Event::VramWrite {
                physical_address: 0,
                value: 1,
            },
        );
        assert_eq!(trace.dropped(), 1);
    }
}
