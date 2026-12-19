//! Private whole-machine state hooks.
use super::*;
use crate::state::{StateError, codec::state_fields};
impl Default for Sram {
    fn default() -> Self {
        Self::new(0, 0)
    }
}
state_fields!(Sram {
    bytes,
    dirty,
    version
});
impl Sram {
    fn validate_state(&mut self) -> Result<(), StateError> {
        if self.bytes.len() > 1048576 {
            return Err(StateError::Invalid("SRAM size"));
        }
        Ok(())
    }
}
