//! Private whole-machine state hooks.
use super::*;
use crate::state::{StateError, codec::state_fields};
state_fields!(MixConfig {
    psg_gain,
    scc_gain,
    ym2413_gain,
    master_gain,
    dc_block
});
impl MixConfig {
    fn validate_state(&mut self) -> Result<(), StateError> {
        self.validate()
            .map_err(|_| StateError::Invalid("mixer gains"))?;
        Ok(())
    }
}
state_fields!(Mixer {
    config,
    coefficient,
    previous_input,
    dc_state
});
impl Mixer {
    fn validate_state(&mut self) -> Result<(), StateError> {
        if !(0..=65536).contains(&self.coefficient) || self.dc_state.unsigned_abs() > (1u64 << 55) {
            return Err(StateError::Invalid("mixer state range"));
        }
        Ok(())
    }
}
