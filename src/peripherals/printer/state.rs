//! Private whole-machine state hooks.
use super::*;
use crate::state::{StateError, codec::state_fields};
state_fields!(PrinterPort {
    data,
    strobe,
    connected,
    busy,
    capacity,
    bytes,
    dropped,
});
impl PrinterPort {
    fn validate_state(&mut self) -> Result<(), StateError> {
        if self.capacity > 1048576 || self.bytes.len() > self.capacity {
            return Err(StateError::Invalid("printer capacity"));
        }
        Ok(())
    }
}
