//! Private whole-machine state hooks.
use super::*;
use crate::state::{StateError, codec::state_fields};
state_fields!(Cpu {
    regs,
    iff1,
    iff2,
    im,
    halted,
    t_states,
    ei_delay,
    irq,
    nmi,
    q_prev,
    m1_cycles,
    pending_index,
    ld_ir_pending,
});
impl Cpu {
    fn validate_state(&mut self) -> Result<(), StateError> {
        if self.im > 2 || self.ei_delay > 2 || self.m1_cycles > 65536 {
            return Err(StateError::Invalid("CPU state range"));
        }
        Ok(())
    }
}
