//! MSX passive switch joysticks and emulated-clock Ren-Sha release gating.

pub const MASTER_CLOCK_HZ: u64 = 3_579_545;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct JoystickState {
    pub up: bool,
    pub down: bool,
    pub left: bool,
    pub right: bool,
    pub trigger_a: bool,
    pub trigger_b: bool,
}
impl JoystickState {
    pub fn pressed_mask(self) -> u8 {
        u8::from(self.up)
            | (u8::from(self.down) << 1)
            | (u8::from(self.left) << 2)
            | (u8::from(self.right) << 3)
            | (u8::from(self.trigger_a) << 4)
            | (u8::from(self.trigger_b) << 5)
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct RenshaTurbo {
    speed: u8,
}
impl RenshaTurbo {
    pub fn set_speed(&mut self, speed: u8) {
        self.speed = speed.min(100);
    }
    pub fn speed(&self) -> u8 {
        self.speed
    }
    /// Sony HB-F1XV measured calibration: 47..221 NTSC interrupts per 50 cycles.
    pub fn half_period_cycles(&self) -> Option<u64> {
        if self.speed == 0 {
            None
        } else {
            Some(MASTER_CLOCK_HZ * (221 - u64::from(self.speed) * 174 / 100) / 6000)
        }
    }
    pub fn release_signal(&self, cycles: u64) -> bool {
        self.half_period_cycles()
            .is_some_and(|period| (cycles / period) & 1 != 0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoystickPorts {
    ports: [JoystickState; 2],
    jis_layout: bool,
}
impl Default for JoystickPorts {
    fn default() -> Self {
        Self {
            ports: [JoystickState::default(); 2],
            jis_layout: true,
        }
    }
}
impl JoystickPorts {
    pub fn set_port(&mut self, index: usize, state: JoystickState) -> bool {
        if let Some(port) = self.ports.get_mut(index) {
            *port = state;
            true
        } else {
            false
        }
    }
    pub fn port(&self, index: usize) -> Option<JoystickState> {
        self.ports.get(index).copied()
    }
    pub fn set_jis_layout(&mut self, jis: bool) {
        self.jis_layout = jis;
    }
    /// Model the standard MSX joystick common on pin8. A high common releases
    /// switches. Open-collector pin6/7 outputs independently force low, even
    /// when no physical button is pressed; they must be high to read triggers.
    pub fn read(&self, psg_r15: u8, cassette_high: bool, rensha_release: bool) -> u8 {
        let index = usize::from(psg_r15 & 0x40 != 0);
        let mut pressed = self.ports[index].pressed_mask();
        if rensha_release {
            pressed &= !0x10;
        }
        let mut pins = if psg_r15 & (0x10 << index) != 0 {
            0x3f
        } else {
            !pressed & 0x3f
        };
        if psg_r15 & (1 << (index * 2)) == 0 {
            pins &= !0x10;
        }
        if psg_r15 & (2 << (index * 2)) == 0 {
            pins &= !0x20;
        }
        pins | if self.jis_layout { 0x40 } else { 0 } | if cassette_high { 0x80 } else { 0 }
    }
}

mod state;
