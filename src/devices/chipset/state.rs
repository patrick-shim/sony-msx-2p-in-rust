//! Private whole-machine state hooks.
use super::*;
use crate::state::{StateError, codec::state_fields};
state_fields!(S1985 {
    selected_id,
    backup_ram,
    address,
    pattern,
    colors
});
impl S1985 {
    fn validate_state(&mut self) -> Result<(), StateError> {
        if self.backup_ram.len() != 16 || self.address > 15 {
            return Err(StateError::Invalid("S1985 state"));
        }
        Ok(())
    }
}
