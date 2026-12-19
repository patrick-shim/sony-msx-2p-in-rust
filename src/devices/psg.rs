//! The S1985's YM2149 PSG, clocked at exactly half of the CPU clock.
//!
//! `advance` integrates the piecewise constant digital DAC output over CPU
//! cycles. The completing cycle belongs to the old output; `sample` observes
//! the new output at that boundary. Advance before changing a register.
//!
//! The DAC follows the nominal logarithmic curve in the Yamaha YM2149 manual,
//! page 8: a factor of two per four envelope levels (two fixed levels).
//! This is a digital model, rather than a measurement of a particular chip,
//! its 2 V DC bias, or the machine's analogue output filter.

/// Nominal DAC levels: round(4095 * 2^((level-31)/4)), with level zero silent.
/// Derived from Yamaha's normalized voltage graph, not an emulator table.
pub const DAC_LEVELS: [i32; 32] = [
    0, 23, 27, 32, 38, 45, 54, 64, 76, 90, 108, 128, 152, 181, 215, 256, 304, 362, 430, 512, 609,
    724, 861, 1024, 1217, 1448, 1722, 2048, 2435, 2896, 3443, 4095,
];

/// An owned, nonmutating view of registers and generator state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PsgSnapshot {
    pub registers: [u8; 16],
    pub selected: u8,
    pub cycles: u64,
    /// CPU cycles since the last eight-cycle divider edge (0..7).
    pub clock_residual: u8,
    /// Tone/noise clock on every second eight-cycle edge.
    pub half_tick: bool,
    pub tone_period: [u16; 3],
    /// Up-counters in units of sixteen CPU cycles.
    pub tone_count: [u16; 3],
    pub tone_output: [bool; 3],
    pub noise_period: u8,
    /// Up-counter in sixteen-cycle ticks; divisor is 2*max(1,NP).
    pub noise_count: u8,
    pub noise_lfsr: u32,
    pub noise_output: bool,
    pub envelope_period: u16,
    /// Up-counter in eight-cycle ticks; divisor is max(1,2*EP).
    pub envelope_count: u32,
    pub envelope_step: u8,
    pub envelope_attack: bool,
    pub envelope_holding: bool,
    pub envelope_volume: u8,
    pub amplitude_index: [u8; 3],
    pub channel_level: [i32; 3],
}

#[derive(Clone, Debug)]
pub struct Psg {
    registers: [u8; 16],
    selected: u8,
    cycles: u64,
    clock_residual: u8,
    half_tick: bool,
    tone_count: [u16; 3],
    tone_output: [bool; 3],
    noise_count: u8,
    noise_lfsr: u32,
    noise_output: bool,
    envelope_count: u32,
    envelope_step: u8,
    envelope_attack: bool,
    envelope_holding: bool,
}

impl Default for Psg {
    fn default() -> Self {
        let mut registers = [0; 16];
        registers[7] = 0x80;
        Self {
            registers,
            selected: 0,
            cycles: 0,
            clock_residual: 0,
            half_tick: false,
            tone_count: [0; 3],
            tone_output: [false; 3],
            noise_count: 0,
            noise_lfsr: 1,
            noise_output: false,
            envelope_count: 0,
            envelope_step: 31,
            envelope_attack: false,
            envelope_holding: false,
        }
    }
}

impl Psg {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn registers(&self) -> &[u8; 16] {
        &self.registers
    }

    pub fn selected(&self) -> u8 {
        self.selected
    }

    pub fn select(&mut self, value: u8) {
        self.selected = value & 15;
    }

    pub fn write(&mut self, value: u8) {
        let index = usize::from(self.selected);
        // YM retains unused bits; S1985 forces the MSX I/O directions.
        self.registers[index] = if index == 7 {
            (value & 0x3f) | 0x80
        } else {
            value
        };
        match index {
            0..=5 => {
                let channel = index / 2;
                self.tone_count[channel] =
                    self.tone_count[channel].min(self.tone_period(channel).max(1) - 1);
            }
            6 => self.noise_count = self.noise_count.min(self.noise_divisor() - 1),
            11 | 12 => {
                self.envelope_count = self.envelope_count.min(self.envelope_divisor() - 1);
            }
            13 => {
                // Every shape write retriggers, even when the value is unchanged.
                self.envelope_count = 0;
                self.envelope_step = 31;
                self.envelope_attack = value & 4 != 0;
                self.envelope_holding = false;
            }
            _ => {}
        }
    }

    pub fn read(&self) -> u8 {
        match self.selected {
            // Both joysticks released, cassette input high, Japanese keyboard.
            14 => 0xff,
            _ => self.registers[usize::from(self.selected)],
        }
    }

    /// Exact mono integral in DAC-level times CPU cycles, with no rounding.
    pub fn advance(&mut self, cycles: u32) -> i64 {
        self.cycles = self.cycles.wrapping_add(u64::from(cycles));
        let mut remaining = cycles;
        let mut integral = 0;
        while remaining != 0 {
            let dwell = remaining.min(u32::from(8 - self.clock_residual));
            integral += i64::from(self.sample()) * i64::from(dwell);
            self.clock_residual += dwell as u8;
            remaining -= dwell;
            if self.clock_residual == 8 {
                self.clock_residual = 0;
                self.envelope_tick();
                self.half_tick = !self.half_tick;
                if !self.half_tick {
                    self.tone_noise_tick();
                }
            }
        }
        integral
    }

    /// Sum of the three unipolar outputs (0..12285).
    pub fn sample(&self) -> i32 {
        self.channel_levels().into_iter().sum()
    }

    pub fn snapshot(&self) -> PsgSnapshot {
        PsgSnapshot {
            registers: self.registers,
            selected: self.selected,
            cycles: self.cycles,
            clock_residual: self.clock_residual,
            half_tick: self.half_tick,
            tone_period: core::array::from_fn(|channel| self.tone_period(channel)),
            tone_count: self.tone_count,
            tone_output: self.tone_output,
            noise_period: self.registers[6] & 31,
            noise_count: self.noise_count,
            noise_lfsr: self.noise_lfsr,
            noise_output: self.noise_output,
            envelope_period: self.envelope_period(),
            envelope_count: self.envelope_count,
            envelope_step: self.envelope_step,
            envelope_attack: self.envelope_attack,
            envelope_holding: self.envelope_holding,
            envelope_volume: self.envelope_volume(),
            amplitude_index: core::array::from_fn(|channel| self.amplitude_index(channel)),
            channel_level: self.channel_levels(),
        }
    }

    fn tone_period(&self, channel: usize) -> u16 {
        u16::from(self.registers[2 * channel])
            | (u16::from(self.registers[2 * channel + 1] & 15) << 8)
    }

    fn noise_divisor(&self) -> u8 {
        (self.registers[6] & 31).max(1) * 2
    }

    fn envelope_period(&self) -> u16 {
        u16::from_le_bytes([self.registers[11], self.registers[12]])
    }

    fn envelope_divisor(&self) -> u32 {
        // EP=0 follows the usual half-of-EP=1 edge convention. The Yamaha
        // manual specifies positive periods, but not zero-period phase.
        (2 * u32::from(self.envelope_period())).max(1)
    }

    fn envelope_volume(&self) -> u8 {
        self.envelope_step ^ if self.envelope_attack { 31 } else { 0 }
    }

    fn amplitude_index(&self, channel: usize) -> u8 {
        let value = self.registers[8 + channel];
        if value & 16 != 0 {
            self.envelope_volume()
        } else {
            let level = value & 15;
            if level == 0 { 0 } else { level * 2 + 1 }
        }
    }

    fn channel_levels(&self) -> [i32; 3] {
        core::array::from_fn(|channel| {
            let tone = self.registers[7] & (1 << channel) != 0 || self.tone_output[channel];
            let noise = self.registers[7] & (8 << channel) != 0 || self.noise_output;
            if tone && noise {
                DAC_LEVELS[usize::from(self.amplitude_index(channel))]
            } else {
                0
            }
        })
    }

    fn tone_noise_tick(&mut self) {
        for channel in 0..3 {
            self.tone_count[channel] += 1;
            if self.tone_count[channel] >= self.tone_period(channel).max(1) {
                self.tone_count[channel] = 0;
                self.tone_output[channel] = !self.tone_output[channel];
            }
        }
        self.noise_count += 1;
        if self.noise_count >= self.noise_divisor() {
            self.noise_count = 0;
            // Fibonacci form of the 17-bit x^17+x^14+1 noise polynomial.
            let feedback = (self.noise_lfsr ^ (self.noise_lfsr >> 3)) & 1;
            self.noise_lfsr = (self.noise_lfsr >> 1) | (feedback << 16);
            self.noise_output = self.noise_lfsr & 1 != 0;
        }
    }

    fn envelope_tick(&mut self) {
        if self.envelope_holding {
            return;
        }
        self.envelope_count += 1;
        if self.envelope_count < self.envelope_divisor() {
            return;
        }
        self.envelope_count = 0;
        if self.envelope_step != 0 {
            self.envelope_step -= 1;
            return;
        }
        let shape = self.registers[13] & 15;
        if shape & 8 == 0 {
            self.envelope_holding = true;
            self.envelope_attack = false;
        } else {
            if shape & 2 != 0 {
                self.envelope_attack = !self.envelope_attack;
            }
            if shape & 1 != 0 {
                self.envelope_holding = true;
            } else {
                self.envelope_step = 31;
            }
        }
    }
}

mod state;
