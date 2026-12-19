//! Private whole-machine state hooks.
use super::*;
use crate::state::{StateError, codec::state_fields};
state_fields!(Psg {
    registers,
    selected,
    cycles,
    clock_residual,
    half_tick,
    tone_count,
    tone_output,
    noise_count,
    noise_lfsr,
    noise_output,
    envelope_count,
    envelope_step,
    envelope_attack,
    envelope_holding,
});
impl Psg {
    fn validate_state(&mut self) -> Result<(), StateError> {
        if self.selected > 15
            || self.clock_residual >= 8
            || self.noise_lfsr > 0x1ffff
            || self.envelope_step > 31
            || self.noise_count > 61
            || self.tone_count.iter().any(|value| *value > 4095)
            || self.envelope_count > 131069
        {
            return Err(StateError::Invalid("PSG state range"));
        }
        Ok(())
    }
}
