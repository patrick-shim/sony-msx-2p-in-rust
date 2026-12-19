//! Private whole-machine state hooks.
use super::*;
use crate::state::{StateError, codec::state_fields};
state_fields!(SampleClock { rate, frames });
impl SampleClock {
    fn validate_state(&mut self) -> Result<(), StateError> {
        super::validate_rate(self.rate).map_err(|_| StateError::Invalid("sample rate"))?;
        Ok(())
    }
}
