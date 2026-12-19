//! Private whole-machine state hooks.
use super::*;
use crate::state::{StateError, codec::state_fields};
state_fields!(Rtc {
    banks,
    selected,
    mode,
    test,
    reset,
    last_cycles,
    clock_remainder,
    divider,
    held_second,
});
impl Rtc {
    fn validate_state(&mut self) -> Result<(), StateError> {
        if self.banks.iter().enumerate().any(|(bank, row)| {
            row.iter()
                .enumerate()
                .any(|(i, value)| value & !MASKS[bank][i] != 0)
        }) || self.selected > 15
            || self.mode > 15
            || self.test > 15
            || self.reset > 15
            || self.divider >= 32768
            || self.clock_remainder >= 3579545
        {
            return Err(StateError::Invalid("RTC state range"));
        }
        Ok(())
    }
}
