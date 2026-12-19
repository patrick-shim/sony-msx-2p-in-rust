//! Private whole-machine state hooks.
use super::*;
use crate::state::{StateError, codec::state_fields};
state_fields!(SpriteEngine {
    status,
    collision_x,
    collision_y
});
impl SpriteEngine {
    fn validate_state(&mut self) -> Result<(), StateError> {
        if self.collision_x > 511 || self.collision_y > 1023 {
            return Err(StateError::Invalid("sprite collision position"));
        }
        Ok(())
    }
}
