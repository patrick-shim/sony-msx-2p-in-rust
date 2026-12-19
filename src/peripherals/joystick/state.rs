//! Private whole-machine state hooks.
use super::*;
use crate::state::{StateError, codec::state_fields};
state_fields!(JoystickState {
    up,
    down,
    left,
    right,
    trigger_a,
    trigger_b
});
impl JoystickState {
    fn validate_state(&mut self) -> Result<(), StateError> {
        Ok(())
    }
}
state_fields!(RenshaTurbo { speed });
impl RenshaTurbo {
    fn validate_state(&mut self) -> Result<(), StateError> {
        if self.speed > 100 {
            return Err(StateError::Invalid("Rensha state"));
        }
        Ok(())
    }
}
state_fields!(JoystickPorts { ports, jis_layout });
impl JoystickPorts {
    fn validate_state(&mut self) -> Result<(), StateError> {
        Ok(())
    }
}
