//! Owned peripheral protocols, without filesystem or host-clock dependencies.
pub mod cassette;
pub mod joystick;
pub mod pause;
pub mod printer;
pub use cassette::{Cassette, CassetteSample, CassetteSnapshot};
pub use joystick::{JoystickPorts, JoystickState, RenshaTurbo};
pub use pause::PauseController;
pub use printer::PrinterPort;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeripheralTraceConfig {
    pub capacity: usize,
    pub io: bool,
}
impl Default for PeripheralTraceConfig {
    fn default() -> Self {
        Self {
            capacity: 65_536,
            io: true,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeripheralEvent {
    PortRead { port: u8, value: u8 },
    PortWrite { port: u8, value: u8 },
    Joystick { index: u8, pressed: u8 },
    PpiC { pins: u8 },
    PrinterByte { value: u8 },
    Rensha { speed: u8 },
    Pause { active: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeripheralTraceEntry {
    pub cycle: u64,
    pub event: PeripheralEvent,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeripheralTrace {
    config: PeripheralTraceConfig,
    events: Vec<PeripheralTraceEntry>,
    dropped: u64,
}
impl PeripheralTrace {
    pub fn events(&self) -> &[PeripheralTraceEntry] {
        &self.events
    }
    pub fn dropped(&self) -> u64 {
        self.dropped
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeripheralHub {
    joystick: JoystickPorts,
    cassette: Cassette,
    printer: PrinterPort,
    rensha: RenshaTurbo,
    pause: PauseController,
    cycle: u64,
    ppi_c: u8,
    trace: Option<PeripheralTrace>,
}
impl Default for PeripheralHub {
    fn default() -> Self {
        Self {
            joystick: JoystickPorts::default(),
            cassette: Cassette::default(),
            printer: PrinterPort::default(),
            rensha: RenshaTurbo::default(),
            pause: PauseController::default(),
            cycle: 0,
            ppi_c: 0xff,
            trace: None,
        }
    }
}
impl PeripheralHub {
    pub fn reset(&mut self) {
        let trace = self.trace.take().map(|mut trace| {
            trace.events.clear();
            trace.dropped = 0;
            trace
        });
        *self = Self::default();
        self.trace = trace;
    }
    pub fn advance_to(&mut self, cycles: u64) {
        self.cycle = self.cycle.max(cycles);
        self.cassette.advance_to(self.cycle);
    }
    pub fn joystick(&self) -> &JoystickPorts {
        &self.joystick
    }
    pub fn joystick_mut(&mut self) -> &mut JoystickPorts {
        &mut self.joystick
    }
    pub fn cassette(&self) -> &Cassette {
        &self.cassette
    }
    pub fn cassette_mut(&mut self) -> &mut Cassette {
        &mut self.cassette
    }
    pub fn printer(&self) -> &PrinterPort {
        &self.printer
    }
    pub fn printer_mut(&mut self) -> &mut PrinterPort {
        &mut self.printer
    }
    pub fn rensha(&self) -> &RenshaTurbo {
        &self.rensha
    }
    pub fn rensha_mut(&mut self) -> &mut RenshaTurbo {
        &mut self.rensha
    }
    pub fn pause(&self) -> &PauseController {
        &self.pause
    }
    pub fn pause_mut(&mut self) -> &mut PauseController {
        &mut self.pause
    }
    pub fn set_trace(&mut self, config: Option<PeripheralTraceConfig>) -> Result<(), &'static str> {
        if config.is_some_and(|config| config.capacity > 1_048_576) {
            return Err("peripheral trace exceeds limit");
        }
        self.trace = config.map(|config| PeripheralTrace {
            config,
            events: Vec::new(),
            dropped: 0,
        });
        Ok(())
    }
    pub fn trace(&self) -> Option<&PeripheralTrace> {
        self.trace.as_ref()
    }
    fn record(&mut self, event: PeripheralEvent) {
        if let Some(trace) = &mut self.trace {
            if trace.events.len() < trace.config.capacity {
                trace.events.push(PeripheralTraceEntry {
                    cycle: self.cycle,
                    event,
                });
            } else {
                trace.dropped = trace.dropped.saturating_add(1);
            }
        }
    }
    pub fn record_port_read(&mut self, port: u8, value: u8, cycles: u64) {
        self.advance_to(cycles);
        if self.trace.as_ref().is_some_and(|trace| trace.config.io) {
            self.record(PeripheralEvent::PortRead { port, value });
        }
    }
    pub fn record_port_write(&mut self, port: u8, value: u8, cycles: u64) {
        self.advance_to(cycles);
        if self.trace.as_ref().is_some_and(|trace| trace.config.io) {
            self.record(PeripheralEvent::PortWrite { port, value });
        }
    }
    pub fn set_joystick(&mut self, index: usize, state: JoystickState, cycles: u64) -> bool {
        self.advance_to(cycles);
        if !self.joystick.set_port(index, state) {
            return false;
        }
        self.record(PeripheralEvent::Joystick {
            index: index as u8,
            pressed: state.pressed_mask(),
        });
        true
    }
    pub fn set_rensha_speed(&mut self, speed: u8, cycles: u64) {
        self.advance_to(cycles);
        self.rensha.set_speed(speed);
        self.record(PeripheralEvent::Rensha {
            speed: self.rensha.speed(),
        });
    }
    pub fn psg_read(&mut self, psg_r15: u8, cycles: u64) -> u8 {
        self.advance_to(cycles);
        self.joystick.read(
            psg_r15,
            self.cassette.input_high(),
            self.rensha.release_signal(self.cycle),
        )
    }
    pub fn keyboard_row(&mut self, row: u8, raw: u8, cycles: u64) -> u8 {
        self.advance_to(cycles);
        raw | if row & 15 == 8 && self.rensha.release_signal(self.cycle) {
            1
        } else {
            0
        }
    }
    pub fn ppi_c_write(&mut self, pins: u8, cycles: u64) {
        self.advance_to(cycles);
        if pins != self.ppi_c {
            self.ppi_c = pins;
            self.cassette
                .set_lines(pins & 0x10 == 0, pins & 0x20 != 0, self.cycle);
            self.record(PeripheralEvent::PpiC { pins });
        }
    }
    pub fn printer_read(&self, port: u8) -> u8 {
        self.printer.read(port)
    }
    pub fn printer_write(&mut self, port: u8, value: u8, cycles: u64) {
        self.advance_to(cycles);
        if let Some(value) = self.printer.write(port, value) {
            self.record(PeripheralEvent::PrinterByte { value });
        }
    }
    pub fn press_pause_button(&mut self, cycles: u64) {
        self.advance_to(cycles);
        self.pause.press_button();
        self.record(PeripheralEvent::Pause {
            active: self.pause.cpu_should_pause(),
        });
    }
    pub fn set_speed_level(&mut self, level: u8) {
        self.pause.set_speed_level(level);
    }
    pub fn on_vsync(&mut self) {
        self.pause.on_vsync();
    }
    pub fn cpu_should_pause(&self) -> bool {
        self.pause.cpu_should_pause()
    }
}

mod state;
