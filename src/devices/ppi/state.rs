//! Private whole-machine state hooks.
use super::*;
use crate::state::{StateError, codec::state_fields};
state_fields!(Keyboard { rows });
impl Keyboard {
    fn validate_state(&mut self) -> Result<(), StateError> {
        Ok(())
    }
}
state_fields!(Ppi {
    primary_slot,
    port_b,
    port_c,
    control
});
impl Ppi {
    fn validate_state(&mut self) -> Result<(), StateError> {
        Ok(())
    }
}
