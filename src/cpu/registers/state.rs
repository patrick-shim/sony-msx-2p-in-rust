//! Private whole-machine state hooks.
use super::*;
use crate::state::{StateError, codec::state_fields};
state_fields!(Registers {
    af,
    bc,
    de,
    hl,
    af_alt,
    bc_alt,
    de_alt,
    hl_alt,
    ix,
    iy,
    sp,
    pc,
    i,
    r,
    wz,
    q,
});
impl Registers {
    fn validate_state(&mut self) -> Result<(), StateError> {
        Ok(())
    }
}
