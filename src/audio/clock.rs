//! Rational output clock: no floating point or frame-rounded audio budgets.
use super::AudioError;

pub const MASTER_CLOCK_HZ: u32 = 3_579_545;
pub const DEFAULT_SAMPLE_RATE: u32 = 48_000;

pub fn validate_rate(rate: u32) -> Result<(), AudioError> {
    if (8_000..=192_000).contains(&rate) {
        Ok(())
    } else {
        Err(AudioError::SampleRate(rate))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SampleClock {
    rate: u32,
    frames: u64,
}
impl SampleClock {
    pub fn new(rate: u32) -> Result<Self, AudioError> {
        validate_rate(rate)?;
        Ok(Self { rate, frames: 0 })
    }
    pub fn rate(&self) -> u32 {
        self.rate
    }
    pub fn frames(&self) -> u64 {
        self.frames
    }
    pub fn next_cycle(&self) -> u64 {
        ((u128::from(self.frames) + 1) * u128::from(MASTER_CLOCK_HZ))
            .div_ceil(u128::from(self.rate))
            .min(u128::from(u64::MAX)) as u64
    }
    pub fn complete_frame(&mut self) {
        self.frames = self.frames.saturating_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_second_has_exactly_the_requested_frames_without_accumulated_rounding() {
        for rate in [8_000, 44_100, 48_000, 96_000, 192_000] {
            let mut clock = SampleClock::new(rate).unwrap();
            let mut previous = 0;
            for index in 1..=rate {
                let cycle = clock.next_cycle();
                assert_eq!(
                    cycle,
                    (u64::from(index) * u64::from(MASTER_CLOCK_HZ)).div_ceil(u64::from(rate))
                );
                assert!(cycle > previous);
                previous = cycle;
                clock.complete_frame();
            }
            assert_eq!(previous, u64::from(MASTER_CLOCK_HZ));
            assert_eq!(clock.frames(), u64::from(rate));
        }
    }
}

mod state;
