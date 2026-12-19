//! Fixed integer gains, mono summing, DC blocking and saturating PCM conversion.
use super::AudioError;

pub fn round_div(value: i64, divisor: u64) -> i32 {
    if divisor == 0 {
        return 0;
    }
    let value = i128::from(value);
    let divisor = i128::from(divisor);
    let rounded = if value >= 0 {
        (value + divisor / 2) / divisor
    } else {
        -((-value + divisor / 2) / divisor)
    };
    rounded.clamp(i128::from(i32::MIN), i128::from(i32::MAX)) as i32
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Levels {
    pub psg: i32,
    pub scc: i32,
    pub ym2413: i32,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MixConfig {
    /// Q8 gains: 256 is unity. SCC native output has a smaller integer scale.
    pub psg_gain: u16,
    pub scc_gain: u16,
    pub ym2413_gain: u16,
    pub master_gain: u16,
    pub dc_block: bool,
}
impl Default for MixConfig {
    fn default() -> Self {
        Self {
            psg_gain: 256,
            scc_gain: 4096,
            ym2413_gain: 256,
            master_gain: 128,
            dc_block: true,
        }
    }
}
impl MixConfig {
    pub fn validate(self) -> Result<(), AudioError> {
        if [
            self.psg_gain,
            self.scc_gain,
            self.ym2413_gain,
            self.master_gain,
        ]
        .iter()
        .any(|gain| *gain > 4096)
        {
            return Err(AudioError::Gain);
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MixerSnapshot {
    pub previous_input: i32,
    pub dc_state: i64,
}
pub struct Mixer {
    config: MixConfig,
    coefficient: i64,
    previous_input: i32,
    dc_state: i64,
}
impl Mixer {
    pub fn new(sample_rate: u32, config: MixConfig) -> Result<Self, AudioError> {
        super::clock::validate_rate(sample_rate)?;
        config.validate()?;
        // a = fs/(fs+126), with 126 a rational approximation to 2*pi*20Hz.
        let coefficient = i64::from(sample_rate) * 65536 / (i64::from(sample_rate) + 126);
        Ok(Self {
            config,
            coefficient,
            previous_input: 0,
            dc_state: 0,
        })
    }
    pub fn config(&self) -> MixConfig {
        self.config
    }
    pub fn snapshot(&self) -> MixerSnapshot {
        MixerSnapshot {
            previous_input: self.previous_input,
            dc_state: self.dc_state,
        }
    }
    pub fn mix(&mut self, levels: Levels) -> (i16, bool) {
        let mixed = i64::from(levels.psg) * i64::from(self.config.psg_gain)
            + i64::from(levels.scc) * i64::from(self.config.scc_gain)
            + i64::from(levels.ym2413) * i64::from(self.config.ym2413_gain);
        let input = round_div(mixed * i64::from(self.config.master_gain), 65536);
        let filtered = if self.config.dc_block {
            self.dc_state = ((i128::from(self.dc_state)
                + (i128::from(input) - i128::from(self.previous_input)) * 65536)
                * i128::from(self.coefficient)
                / 65536)
                .clamp(i128::from(i64::MIN), i128::from(i64::MAX))
                as i64;
            self.previous_input = input;
            round_div(self.dc_state, 65536)
        } else {
            input
        };
        (
            filtered.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
            !(i32::from(i16::MIN)..=i32::from(i16::MAX)).contains(&filtered),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn integer_rounding_is_symmetric_and_saturation_never_wraps() {
        assert_eq!(round_div(3, 2), 2);
        assert_eq!(round_div(-3, 2), -2);
        let mut mixer = Mixer::new(
            48_000,
            MixConfig {
                master_gain: 4096,
                dc_block: false,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            mixer.mix(Levels {
                psg: 100_000,
                scc: 0,
                ym2413: 0
            }),
            (32767, true)
        );
        assert_eq!(
            mixer.mix(Levels {
                psg: -100_000,
                scc: 0,
                ym2413: 0
            }),
            (-32768, true)
        );
    }
    #[test]
    fn dc_filter_is_silent_after_reset_and_removes_a_held_bias() {
        let mut mixer = Mixer::new(48_000, MixConfig::default()).unwrap();
        let zero = Levels {
            psg: 0,
            scc: 0,
            ym2413: 0,
        };
        assert_eq!(mixer.mix(zero), (0, false));
        for _ in 0..48_000 {
            mixer.mix(Levels {
                psg: 12_000,
                ..zero
            });
        }
        assert!(
            mixer
                .mix(Levels {
                    psg: 12_000,
                    ..zero
                })
                .0
                .abs()
                <= 1
        );
    }
}

mod state;
