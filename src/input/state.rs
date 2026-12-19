use super::*;
use crate::state::{StateError, codec::state_fields};
state_fields!(Keystroke { row, column, shift });
impl Keystroke {
    fn validate_state(&mut self) -> Result<(), StateError> {
        if self.row > 15 || self.column > 7 {
            return Err(StateError::Invalid("script key position"));
        }
        Ok(())
    }
}
