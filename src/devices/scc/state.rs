use super::*;
use crate::state::{StateError, codec::state_fields};
state_fields!(Scc {
    plus_mode,
    wave,
    periods,
    effective_periods,
    volumes,
    enabled,
    deformation,
    position,
    counter,
    output,
    rotation_cycles,
    cycles,
});
impl Scc {
    fn validate_state(&mut self) -> Result<(), StateError> {
        if self
            .periods
            .iter()
            .chain(self.effective_periods.iter())
            .any(|p| *p > 4095)
            || self.volumes.iter().any(|v| *v > 15)
            || self.position.iter().any(|v| *v > 31)
            || self.counter.iter().any(|v| *v > 4095)
            || self
                .counter
                .iter()
                .zip(self.effective_periods)
                .any(|(&counter, period)| {
                    if period <= 8 {
                        counter != 0
                    } else {
                        counter > period
                    }
                })
            || self
                .output
                .iter()
                .any(|value| !(-120..=119).contains(value))
            || self.enabled > 31
        {
            return Err(StateError::Invalid("SCC oscillator state"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::codec::{Reader, StateCodec, Writer};
    fn decode(source: &Scc) -> Result<Scc, StateError> {
        let mut out = Writer::new();
        source.encode(&mut out)?;
        let bytes = out.into_bytes();
        let mut result = Scc::default();
        let mut input = Reader::new(&bytes);
        result.decode(&mut input)?;
        input.finish()?;
        Ok(result)
    }
    #[test]
    fn forged_dwell_and_output_values_fail_before_sampling_or_advancement() {
        let mut source = Scc::default();
        source.effective_periods[0] = 9;
        source.counter[0] = 10;
        assert!(decode(&source).is_err());
        let source = Scc {
            enabled: 3,
            output: [i32::MAX; CHANNELS],
            ..Scc::default()
        };
        assert!(decode(&source).is_err());
    }
    #[test]
    fn last_dwell_and_pending_wave_volume_latches_survive_roundtrip() {
        let mut source = Scc::default();
        source.effective_periods[0] = 9;
        source.counter[0] = 9;
        source.output[0] = -120;
        source.output[1] = 119;
        // A latched level need not match freshly written wave/volume data.
        let mut restored = decode(&source).unwrap();
        assert_eq!(source.sample(), restored.sample());
        assert_eq!(source.advance(1), restored.advance(1));
        assert_eq!(restored.counter[0], 0);
    }
}
