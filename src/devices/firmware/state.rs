//! Private whole-machine state hooks.
use super::*;
use crate::state::{StateError, codec::state_fields};
state_fields!(Firmware { banks, subbanks, sram, sram_enabled, submapper } skip{image});
impl Firmware {
    fn validate_state(&mut self) -> Result<(), StateError> {
        if self.sram.len() != 16384 {
            return Err(StateError::Invalid("firmware SRAM size"));
        }
        Ok(())
    }
}
state_fields!(KanjiFont { addresses } skip{image});
impl KanjiFont {
    fn validate_state(&mut self) -> Result<(), StateError> {
        if self.addresses.iter().any(|v| *v >= 262144) {
            return Err(StateError::Invalid("Kanji address"));
        }
        Ok(())
    }
}
