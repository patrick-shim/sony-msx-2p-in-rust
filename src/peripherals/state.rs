//! Private whole-machine state hooks.
use super::*;
use crate::state::{StateError, codec::state_fields};
state_fields!(PeripheralHub { joystick, cassette, printer, rensha, pause, cycle, ppi_c } skip{trace});
impl PeripheralHub {
    fn validate_state(&mut self) -> Result<(), StateError> {
        self.trace = None;
        Ok(())
    }
}
