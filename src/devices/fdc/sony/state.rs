//! Whole-machine execution state; diagnostics remain detached.
use super::*;
use crate::state::{StateError, codec::state_fields};
state_fields!(SonyGlue { side, drive });
impl SonyGlue {
    fn validate_state(&mut self) -> Result<(), StateError> {
        Ok(())
    }
}
