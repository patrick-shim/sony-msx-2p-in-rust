//! Private whole-machine state hooks.
use super::*;
use crate::state::{StateError, codec::state_fields};
state_fields!(Operator {
    phase,
    envelope,
    history
});
impl Operator {
    fn validate_state(&mut self) -> Result<(), StateError> {
        if self.phase > 0x7ffff || self.history.iter().any(|v| v.unsigned_abs() > 32768) {
            return Err(StateError::Invalid("OPLL phase"));
        }
        Ok(())
    }
}
state_fields!(Ym2413 {
    registers,
    selected,
    operators,
    cycle_remainder,
    native_samples,
    envelope_counter,
    am_counter,
    pm_counter,
    noise,
    channels,
    held_sample,
});
impl Ym2413 {
    fn validate_state(&mut self) -> Result<(), StateError> {
        if self.cycle_remainder >= 72
            || self.am_counter >= 13440
            || self.pm_counter >= 8192
            || self.noise > 0x7fffff
            || self.held_sample.unsigned_abs() > 65536
            || self.channels.iter().any(|v| v.unsigned_abs() > 32768)
        {
            return Err(StateError::Invalid("OPLL state range"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::codec::{Reader, StateCodec, Writer};

    fn decode(source: &Ym2413) -> Result<Ym2413, StateError> {
        let mut out = Writer::new();
        source.encode(&mut out)?;
        let bytes = out.into_bytes();
        let mut result = Ym2413::default();
        let mut input = Reader::new(&bytes);
        result.decode(&mut input)?;
        input.finish()?;
        Ok(result)
    }
    #[test]
    fn forged_lfo_counters_are_rejected_before_native_tick_arithmetic() {
        for (am_counter, pm_counter) in [(u32::MAX, 0), (0, u32::MAX), (13440, 0), (0, 8192)] {
            let source = Ym2413 {
                am_counter,
                pm_counter,
                ..Ym2413::default()
            };
            assert!(decode(&source).is_err());
        }
    }
    #[test]
    fn last_valid_lfo_phases_restore_and_wrap_at_normal_and_test_rates() {
        for test in [0, 8] {
            let mut source = Ym2413 {
                am_counter: 13439,
                pm_counter: 8191,
                ..Ym2413::default()
            };
            source.write_register(0x0f, test);
            let mut restored = decode(&source).unwrap();
            assert_eq!(source.advance(72), restored.advance(72));
            assert!(restored.am_counter < 13440 && restored.pm_counter < 8192);
        }
    }
}
