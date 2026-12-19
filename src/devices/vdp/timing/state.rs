//! Private whole-machine state hooks.
use super::*;
use crate::state::{StateError, codec::state_fields};
state_fields!(RasterClock {
    cycles,
    frames,
    field,
    frame_cycle
});
impl RasterClock {
    fn validate_state(&mut self) -> Result<(), StateError> {
        if self.frame_cycle >= 313 * 228 {
            return Err(StateError::Invalid("raster position"));
        }
        Ok(())
    }
}
state_fields!(BlinkClock { on, remaining });
impl BlinkClock {
    fn validate_state(&mut self) -> Result<(), StateError> {
        if self.remaining > 150 {
            return Err(StateError::Invalid("blink interval"));
        }
        Ok(())
    }
}
