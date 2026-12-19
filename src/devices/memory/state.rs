//! Private whole-machine state hooks.
use super::*;
use crate::state::{StateError, codec::state_fields};
state_fields!(MapperRam { bytes, segments });
impl MapperRam {
    fn validate_state(&mut self) -> Result<(), StateError> {
        if ![65536, 131072, 262144, 524288].contains(&self.bytes.len()) {
            return Err(StateError::Invalid("mapper RAM size"));
        }
        Ok(())
    }
}
state_fields!(Slots { primary, secondary });
impl Slots {
    fn validate_state(&mut self) -> Result<(), StateError> {
        Ok(())
    }
}
