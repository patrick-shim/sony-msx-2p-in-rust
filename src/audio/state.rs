use super::*;
use crate::state::{StateError, codec::state_fields};
state_fields!(AudioSystem {
    psg,
    scc,
    scc2,
    fmpac,
    click_level,
    ym2413,
    cycle,
    clock,
    window_start,
    integrals,
    mixer,
    clipped_frames,
} skip{capture,live_queue,trace});
impl AudioSystem {
    fn validate_state(&mut self) -> Result<(), StateError> {
        self.capture = None;
        self.trace = None;
        self.live_queue = None;
        if self.clock.frames()
            != ((u128::from(self.cycle) * u128::from(self.clock.rate()))
                / u128::from(super::clock::MASTER_CLOCK_HZ)) as u64
            || self.window_start > self.cycle
            || self.clock.next_cycle() <= self.cycle
            || self.cycle - self.window_start > 448
            || self
                .integrals
                .iter()
                .any(|value| value.unsigned_abs() > 1_000_000_000)
        {
            return Err(StateError::Invalid("audio sample window"));
        }
        Ok(())
    }
}
