//! Private whole-machine state hooks.
use super::*;
use crate::state::{StateError, codec::state_fields};
state_fields!(PauseController {
    engaged,
    speed_level,
    speed_paused,
    frame_index
});
impl PauseController {
    fn validate_state(&mut self) -> Result<(), StateError> {
        if self.speed_level > 7 {
            return Err(StateError::Invalid("pause state"));
        }
        Ok(())
    }
}
