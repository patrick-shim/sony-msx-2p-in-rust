//! Deterministic, integer YM2413/OPLL synthesis at one sample per 72 clocks.
//!
//! Nine two-operator voices share one custom patch; rhythm mode commits the
//! last three channels to five drums. Phase, envelopes, LFOs and the noise
//! generator use emulated master clocks only. `advance` integrates the held
//! sample exactly, including partial native samples and arbitrary call splits.
//!
//! Accuracy boundary: this is a native-sample behavioral model, not the chip's
//! 18-slot gate-level pipeline. Register writes take effect on the next native
//! sample and are not rejected for violating the physical 12/84-clock waits.
//! DAC multiplexing, analog filtering/nonlinearity and test-port serial ROM
//! readout are outside this device. The empirically reconstructed preset set,
//! measured behavior sources and MIT data attribution are in NOTICE.md.

mod envelope;
mod patch;
mod tables;

use envelope::Envelope;
pub use envelope::EnvelopeStage;
use patch::{Patch, ROM_PATCHES, canonical_register};
use tables::{MULTIPLE_X2, amplitude_lfo, key_level_scale, operator, pitch_lfo};

pub const MASTER_CLOCK_HZ: u32 = 3_579_545;
pub const MASTER_CYCLES_PER_SAMPLE: u32 = 72;
const PHASE_MASK: u32 = (1 << 19) - 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OperatorSnapshot {
    /// 19-bit accumulator; upper ten bits address the logarithmic sine.
    pub phase: u32,
    /// Logarithmic attenuation: 0 loudest, 127 muted, 0.375 dB per step.
    pub envelope: u8,
    pub stage: EnvelopeStage,
    pub key: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ym2413Snapshot {
    pub native_samples: u64,
    pub cycle_remainder: u8,
    pub noise: u32,
    pub am_level: u8,
    pub pm_step: u8,
    /// Channel order 0..8. Rhythm channels 7/8 combine HH+SD and TOM+CYM.
    pub channels: [i32; 9],
    /// Channel*2 = modulator, Channel*2+1 = carrier.
    pub operators: [OperatorSnapshot; 18],
    pub sample: i32,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Operator {
    phase: u32,
    envelope: Envelope,
    history: [i32; 2],
}
impl Operator {
    fn snapshot(self) -> OperatorSnapshot {
        OperatorSnapshot {
            phase: self.phase,
            envelope: self.envelope.level,
            stage: self.envelope.stage,
            key: self.envelope.key,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ym2413 {
    registers: [u8; 64],
    selected: u8,
    operators: [Operator; 18],
    cycle_remainder: u8,
    native_samples: u64,
    envelope_counter: u32,
    am_counter: u32,
    pm_counter: u32,
    noise: u32,
    channels: [i32; 9],
    held_sample: i32,
}

impl Default for Ym2413 {
    fn default() -> Self {
        Self {
            registers: [0; 64],
            selected: 0,
            operators: [Operator::default(); 18],
            cycle_remainder: 0,
            native_samples: 0,
            envelope_counter: 0,
            am_counter: 0,
            pm_counter: 0,
            noise: 1,
            channels: [0; 9],
            held_sample: 0,
        }
    }
}

impl Ym2413 {
    pub fn reset(&mut self) {
        *self = Self::default();
    }
    pub fn registers(&self) -> &[u8; 64] {
        &self.registers
    }
    /// The address latch keeps all eight written bits; data decode uses six.
    pub fn selected(&self) -> u8 {
        self.selected
    }
    pub fn select(&mut self, value: u8) {
        self.selected = value;
    }
    pub fn write(&mut self, value: u8) {
        self.write_register(self.selected, value);
    }
    /// Write-only MSX-MUSIC ports have no status or register readback.
    pub fn read(&self) -> u8 {
        0xff
    }
    /// Debug access resolves the same physical aliases as data writes.
    pub fn register_value(&self, index: u8) -> u8 {
        self.registers[canonical_register(index)]
    }

    /// Direct device/debug write; does not modify the separate address latch.
    pub fn write_register(&mut self, index: u8, value: u8) {
        let index = canonical_register(index);
        let value = match index {
            0x00..=0x02 | 0x04..=0x07 | 0x10..=0x18 | 0x30..=0x38 => value,
            0x03 => value & 0xdf,
            0x0e | 0x20..=0x28 => value & 0x3f,
            0x0f => value & 15,
            _ => return,
        };
        self.registers[index] = value;
        if index == 0x0e || (0x20..=0x28).contains(&index) {
            self.refresh_keys();
        }
    }

    pub fn sample(&self) -> i32 {
        self.held_sample
    }
    pub fn rhythm_mode(&self) -> bool {
        self.registers[0x0e] & 0x20 != 0
    }
    pub fn operator(&self, index: usize) -> Option<OperatorSnapshot> {
        self.operators.get(index).copied().map(Operator::snapshot)
    }
    pub fn snapshot(&self) -> Ym2413Snapshot {
        Ym2413Snapshot {
            native_samples: self.native_samples,
            cycle_remainder: self.cycle_remainder,
            noise: self.noise,
            am_level: amplitude_lfo(self.am_counter),
            pm_step: ((self.pm_counter >> 10) & 7) as u8,
            channels: self.channels,
            operators: self.operators.map(Operator::snapshot),
            sample: self.held_sample,
        }
    }

    /// Current effective instrument bytes, including shared custom/rhythm data.
    pub fn patch(&self, channel: usize) -> Option<[u8; 8]> {
        if channel >= 9 {
            return None;
        }
        let instrument = if self.rhythm_mode() && channel >= 6 {
            16 + channel - 6
        } else {
            usize::from(self.registers[0x30 + channel] >> 4)
        };
        Some(if instrument == 0 {
            std::array::from_fn(|index| self.registers[index])
        } else {
            ROM_PATCHES[instrument]
        })
    }

    /// Exact integral of the zero-order-held device level over master cycles.
    /// A tick at the right boundary changes the level for the *next* cycle.
    pub fn advance(&mut self, mut cycles: u32) -> i64 {
        let mut integral = 0i64;
        while cycles != 0 {
            let duration = cycles.min(MASTER_CYCLES_PER_SAMPLE - u32::from(self.cycle_remainder));
            integral += i64::from(self.held_sample) * i64::from(duration);
            self.cycle_remainder += duration as u8;
            cycles -= duration;
            if u32::from(self.cycle_remainder) == MASTER_CYCLES_PER_SAMPLE {
                self.cycle_remainder = 0;
                self.tick();
            }
        }
        integral
    }

    fn independent(&self, operator: usize) -> bool {
        operator & 1 != 0 || (self.rhythm_mode() && operator >= 14)
    }

    fn refresh_keys(&mut self) {
        let mut keys = [false; 18];
        for channel in 0..9 {
            let key = self.registers[0x20 + channel] & 0x10 != 0;
            keys[channel * 2] = key;
            keys[channel * 2 + 1] = key;
        }
        if self.rhythm_mode() {
            let control = self.registers[0x0e];
            keys[12] |= control & 0x10 != 0;
            keys[13] |= control & 0x10 != 0;
            keys[14] |= control & 1 != 0;
            keys[15] |= control & 8 != 0;
            keys[16] |= control & 4 != 0;
            keys[17] |= control & 2 != 0;
        }
        for (index, key) in keys.into_iter().enumerate() {
            let independent = self.independent(index);
            self.operators[index].envelope.set_key(key, independent);
        }
    }

    fn frequency(&self, channel: usize) -> (u16, u8, bool) {
        let high = self.registers[0x20 + channel];
        (
            u16::from(self.registers[0x10 + channel]) | (u16::from(high & 1) << 8),
            (high >> 1) & 7,
            high & 0x20 != 0,
        )
    }

    fn tick(&mut self) {
        self.native_samples = self.native_samples.wrapping_add(1);
        self.envelope_counter = self.envelope_counter.wrapping_add(1);
        let test = self.registers[0x0f];
        if test & 2 != 0 {
            self.am_counter = 0;
            self.pm_counter = 0;
        } else {
            self.am_counter = (self.am_counter + if test & 8 != 0 { 64 } else { 1 }) % 13440;
            self.pm_counter = (self.pm_counter + if test & 8 != 0 { 1024 } else { 1 }) & 8191;
        }
        let rhythm = self.rhythm_mode();
        // The metallic percussion phase XORs use the preceding phase outputs.
        let hh_phase = self.operators[14].phase >> 9;
        let cym_phase = self.operators[17].phase >> 9;
        let short_noise = ((hh_phase >> 2) ^ (hh_phase >> 7)) & 1 != 0
            || ((hh_phase >> 3) ^ (cym_phase >> 5)) & 1 != 0
            || ((cym_phase >> 3) ^ (cym_phase >> 5)) & 1 != 0;
        for channel in 0..9 {
            let raw = self.patch(channel).expect("fixed hardware channel");
            let (fnum, block, sustain) = self.frequency(channel);
            for carrier in [false, true] {
                let index = channel * 2 + usize::from(carrier);
                let patch = Patch::decode(&raw, carrier);
                let independent = self.independent(index);
                let reset = self.operators[index].envelope.advance(
                    patch,
                    fnum,
                    block,
                    sustain && independent,
                    independent,
                    self.envelope_counter,
                );
                let keep_phase = rhythm && matches!(index, 14 | 17);
                if reset && independent && !keep_phase {
                    self.operators[index].phase = 0;
                }
                if reset && carrier && !(rhythm && channel >= 7) {
                    self.operators[index - 1].phase = 0;
                }
                if test & 1 != 0 {
                    self.operators[index].envelope.level = 0;
                }
                if test & 4 != 0 {
                    self.operators[index].phase = 0;
                }
                let pm = if patch.pm {
                    pitch_lfo(fnum, (self.pm_counter >> 10) as u8)
                } else {
                    0
                };
                let increment = (((i32::from(fnum) * 2 + pm) as u32
                    * MULTIPLE_X2[usize::from(patch.multiple)])
                    << block)
                    >> 2;
                self.operators[index].phase =
                    self.operators[index].phase.wrapping_add(increment) & PHASE_MASK;
            }
        }
        for channel in 0..7 {
            let value = self.fm_channel(channel);
            self.channels[channel] = if rhythm && channel == 6 {
                2 * value
            } else {
                -value
            };
        }
        self.clock_noise(14);
        if rhythm {
            let noise = self.noise & 1 != 0;
            let hh = match (short_noise, noise) {
                (false, false) => 0xd0,
                (false, true) => 0x34,
                (true, false) => 0x234,
                (true, true) => 0x2d0,
            };
            let sd = match ((self.operators[15].phase >> 17) & 1 != 0, noise) {
                (false, false) => 0x100,
                (false, true) => 0,
                (true, false) => 0x200,
                (true, true) => 0x300,
            };
            self.channels[7] = 2 * (self.percussion(14, hh) + self.percussion(15, sd));
        } else {
            self.channels[7] = -self.fm_channel(7);
        }
        self.clock_noise(2);
        if rhythm {
            self.channels[8] = 2
                * (self.percussion(16, (self.operators[16].phase >> 9) as u16)
                    + self.percussion(17, if short_noise { 0x300 } else { 0x100 }));
        } else {
            self.channels[8] = -self.fm_channel(8);
        }
        self.clock_noise(2);
        self.held_sample = self.channels.iter().sum();
    }

    fn clock_noise(&mut self, clocks: u8) {
        for _ in 0..clocks {
            if self.noise & 1 != 0 {
                self.noise ^= 0x800200;
            }
            self.noise >>= 1;
        }
    }

    fn attenuation(&self, index: usize, patch: Patch, volume: u16, use_am: bool) -> Option<u16> {
        let envelope = self.operators[index].envelope.level;
        if envelope > 123 {
            return None;
        }
        let (fnum, block, _) = self.frequency(index / 2);
        Some(
            (u16::from(envelope)
                + volume
                + key_level_scale(fnum, block, patch.ksl)
                + if use_am && patch.am {
                    u16::from(amplitude_lfo(self.am_counter))
                } else {
                    0
                })
            .min(127),
        )
    }

    fn fm_channel(&mut self, channel: usize) -> i32 {
        let bytes = self.patch(channel).expect("fixed hardware channel");
        let modulator = Patch::decode(&bytes, false);
        let carrier = Patch::decode(&bytes, true);
        let index = channel * 2;
        let old = self.operators[index].history;
        let feedback = if modulator.feedback == 0 {
            0
        } else {
            (old[0] + old[1]) >> (8 - modulator.feedback)
        };
        let phase = (self.operators[index].phase >> 9) as i32 + feedback;
        let modulation = self
            .attenuation(index, modulator, u16::from(modulator.total_level) * 2, true)
            .map_or(0, |attenuation| {
                operator(phase as u16, attenuation, modulator.half_sine)
            });
        self.operators[index].history = [modulation, old[0]];
        let phase = (self.operators[index + 1].phase >> 9) as i32 + modulation * 2;
        let volume = u16::from(self.registers[0x30 + channel] & 15) * 8;
        self.attenuation(index + 1, carrier, volume, true)
            .map_or(0, |attenuation| {
                operator(phase as u16, attenuation, carrier.half_sine)
            })
    }

    fn percussion(&self, index: usize, phase: u16) -> i32 {
        let channel = index / 2;
        let bytes = self.patch(channel).expect("fixed hardware channel");
        let patch = Patch::decode(&bytes, index & 1 != 0);
        let register = self.registers[0x30 + channel];
        let volume = if index & 1 == 0 {
            register >> 4
        } else {
            register & 15
        };
        self.attenuation(index, patch, u16::from(volume) * 8, false)
            .map_or(0, |attenuation| {
                operator(phase, attenuation, patch.half_sine)
            })
    }
}

mod state;
