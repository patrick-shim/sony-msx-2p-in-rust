//! Konami SCC/SCC-I wavetable generator (the cartridge mapper is separate).
//!
//! Four writable 32-byte waveforms feed five independent playback channels;
//! channels four and five share their waveform in compatibility mode. SCC-I
//! plus mode gives channel five its own writable wave and control map.
//! Channel output is latched at
//! position steps and period writes. Wave and volume writes become audible at
//! the next latch. Timing and truncation follow the hardware measurements of
//! Jon De Schrijder, Manuel Pazos and NYYRIKKI, recorded in the reference's
//! `references/fact-sheets/Konami SCC.md`; no upstream emulator code is used.
//!
//! `advance` returns the exact signed digital level times CPU-cycle integral.
//! It excludes the hardware DAC's constant 640 bias, analogue filtering, and
//! the undocumented data-bus noise of deformation mode C0.

pub const CHANNELS: usize = 5;
pub const WAVE_LENGTH: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SccSnapshot {
    pub plus_mode: bool,
    pub wave: [[i8; WAVE_LENGTH]; CHANNELS],
    pub periods: [u16; CHANNELS],
    pub effective_periods: [u16; CHANNELS],
    pub volumes: [u8; CHANNELS],
    /// Effective channel enable mask, bits0..4. Upper bits drive no voice.
    pub enabled: u8,
    pub deformation: u8,
    pub position: [u8; CHANNELS],
    pub counter: [u16; CHANNELS],
    pub output: [i32; CHANNELS],
    pub rotation_cycles: u64,
    pub cycles: u64,
}

#[derive(Clone, Debug)]
pub struct Scc {
    plus_mode: bool,
    wave: [[i8; WAVE_LENGTH]; CHANNELS],
    periods: [u16; CHANNELS],
    effective_periods: [u16; CHANNELS],
    volumes: [u8; CHANNELS],
    enabled: u8,
    deformation: u8,
    position: [u8; CHANNELS],
    counter: [u16; CHANNELS],
    output: [i32; CHANNELS],
    rotation_cycles: u64,
    cycles: u64,
}

impl Default for Scc {
    fn default() -> Self {
        Self {
            plus_mode: false,
            // Real power-on RAM is mostly FF with some indeterminate bits.
            // Use a deterministic representative; software supplies the wave.
            wave: [[-1; WAVE_LENGTH]; CHANNELS],
            periods: [0; CHANNELS],
            effective_periods: [0; CHANNELS],
            volumes: [15; CHANNELS],
            enabled: 0,
            deformation: 0,
            position: [0; CHANNELS],
            counter: [0; CHANNELS],
            output: [-1; CHANNELS],
            rotation_cycles: 0,
            cycles: 0,
        }
    }
}

impl Scc {
    /// SCC-I register layout. Switching layout preserves all waveform and
    /// oscillator state; the cartridge mode register, not the chip, selects it.
    pub fn set_plus_mode(&mut self, enabled: bool) {
        self.plus_mode = enabled;
    }
    pub fn plus_mode(&self) -> bool {
        self.plus_mode
    }
    /// Deterministic cold reset, including waveform RAM and generator state.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Cartridge soft reset clears control latches and preserves sound RAM.
    pub fn reset_latches(&mut self) {
        self.enabled = 0;
        self.set_deformation(0);
    }

    /// Read without bus side effects; deformation/frequency/volume read FF.
    pub fn peek(&self, offset: u8) -> u8 {
        if offset >= if self.plus_mode { 0xa0 } else { 0x80 } {
            return 0xff;
        }
        let channel = usize::from(offset >> 5);
        let position = u64::from(offset & 31);
        let rotate = match self.deformation & if self.plus_mode { 0x40 } else { 0xc0 } {
            0x40 => true,
            0x80 => channel >= 3,
            0xc0 => channel < 3,
            _ => false,
        };
        let rotation = if rotate {
            let clock_channel = if channel == 3 && self.deformation & 0xc0 == 0x40 {
                4
            } else {
                channel
            };
            self.rotation_cycles / (u64::from(self.effective_periods[clock_channel]) + 1)
        } else {
            0
        };
        self.wave[channel][((position + (rotation & 31)) & 31) as usize] as u8
    }

    /// A real read of E0..FF writes FF into the deformation register.
    pub fn read(&mut self, offset: u8) -> u8 {
        if if self.plus_mode {
            (0xc0..0xe0).contains(&offset)
        } else {
            offset >= 0xe0
        } {
            self.set_deformation(0xff);
        }
        self.peek(offset)
    }

    /// Offset is the low eight address bits of the enabled SCC window.
    pub fn write(&mut self, offset: u8, value: u8) {
        if self.plus_mode {
            match offset {
                0..=0x9f => self.write_wave(offset, value),
                0xa0..=0xbf => self.write_control(offset & 15, value),
                0xc0..=0xdf => self.set_deformation(value),
                _ => {}
            }
            return;
        }
        match offset {
            0x00..=0x7f => self.write_wave(offset, value),
            0x80..=0x9f => self.write_control(offset & 15, value),
            0xe0..=0xff => self.set_deformation(value),
            _ => {}
        }
    }
    fn write_wave(&mut self, offset: u8, value: u8) {
        let channel = usize::from(offset >> 5);
        let read_only = self.deformation & 0x40 != 0
            || !self.plus_mode && self.deformation & 0x80 != 0 && channel >= 3;
        if !read_only {
            let position = usize::from(offset & 31);
            self.wave[channel][position] = value as i8;
            if channel == 3 && !self.plus_mode {
                self.wave[4][position] = value as i8;
            }
        }
    }
    fn write_control(&mut self, address: u8, value: u8) {
        match address {
            address @ 0..=9 => {
                let channel = usize::from(address / 2);
                self.periods[channel] = if address & 1 == 0 {
                    (self.periods[channel] & 0xf00) | u16::from(value)
                } else {
                    (self.periods[channel] & 0xff) | (u16::from(value & 15) << 8)
                };
                self.effective_periods[channel] = if self.deformation & 2 != 0 {
                    self.periods[channel] & 255
                } else if self.deformation & 1 != 0 {
                    self.periods[channel] >> 8
                } else {
                    self.periods[channel]
                };
                self.counter[channel] = 0;
                if self.deformation & 0x20 != 0 {
                    self.position[channel] = 0;
                    self.rotation_cycles = 0;
                }
                self.output[channel] = self.adjust(channel, self.position[channel]);
            }
            address @ 10..=14 => self.volumes[usize::from(address - 10)] = value & 15,
            _ => self.enabled = value & 31,
        }
    }

    /// Exact signed integral, in SCC digital-level times master CPU cycles.
    pub fn advance(&mut self, cycles: u32) -> i64 {
        self.cycles = self.cycles.wrapping_add(u64::from(cycles));
        self.rotation_cycles = self.rotation_cycles.wrapping_add(u64::from(cycles));
        let mut integral = 0;
        for channel in 0..CHANNELS {
            let enabled = self.enabled & (1 << channel) != 0;
            let period = self.effective_periods[channel];
            if period <= 8 {
                if enabled {
                    integral += i64::from(self.output[channel]) * i64::from(cycles);
                }
                continue;
            }
            let duration = u32::from(period) + 1;
            let mut remaining = cycles;
            // The first held byte can predate pending volume/wave writes.
            let dwell = remaining.min(duration - u32::from(self.counter[channel]));
            if enabled {
                integral += i64::from(self.output[channel]) * i64::from(dwell);
            }
            self.counter[channel] += dwell as u16;
            remaining -= dwell;
            if u32::from(self.counter[channel]) == duration {
                self.step(channel);
            }
            if remaining == 0 {
                continue;
            }
            // Full waveform cycles leave phase unchanged and have an exact sum.
            // Bound work even for advance(u32::MAX) at the shortest period.
            let full_waves = remaining / (duration * WAVE_LENGTH as u32);
            if enabled && full_waves != 0 {
                let wave_sum: i64 = (0..WAVE_LENGTH)
                    .map(|position| i64::from(self.adjust(channel, position as u8)))
                    .sum();
                integral += wave_sum * i64::from(duration) * i64::from(full_waves);
            }
            remaining %= duration * WAVE_LENGTH as u32;
            while remaining != 0 {
                let dwell = remaining.min(duration);
                if enabled {
                    integral += i64::from(self.output[channel]) * i64::from(dwell);
                }
                self.counter[channel] = dwell as u16;
                remaining -= dwell;
                if dwell == duration {
                    self.step(channel);
                }
            }
        }
        integral
    }

    pub fn sample(&self) -> i32 {
        self.output
            .iter()
            .enumerate()
            .filter(|(channel, _)| self.enabled & (1 << channel) != 0)
            .map(|(_, &output)| output)
            .sum()
    }

    pub fn snapshot(&self) -> SccSnapshot {
        SccSnapshot {
            plus_mode: self.plus_mode,
            wave: self.wave,
            periods: self.periods,
            effective_periods: self.effective_periods,
            volumes: self.volumes,
            enabled: self.enabled,
            deformation: self.deformation,
            position: self.position,
            counter: self.counter,
            output: self.output,
            rotation_cycles: self.rotation_cycles,
            cycles: self.cycles,
        }
    }

    fn adjust(&self, channel: usize, position: u8) -> i32 {
        (i32::from(self.wave[channel][usize::from(position)]) * i32::from(self.volumes[channel]))
            >> 4
    }

    fn step(&mut self, channel: usize) {
        self.counter[channel] = 0;
        self.position[channel] = (self.position[channel] + 1) & 31;
        self.output[channel] = self.adjust(channel, self.position[channel]);
    }

    fn set_deformation(&mut self, value: u8) {
        if value != self.deformation {
            self.deformation = value;
            self.rotation_cycles = 0;
        }
    }
}

mod state;
