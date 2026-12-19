//! Short lamp afterglow makes real brief transfers visible without inventing I/O.
#[derive(Default)]
pub(super) struct ActivityPulse {
    counter: Option<u64>,
    until: f64,
}
impl ActivityPulse {
    pub fn observe(&mut self, counter: u64, now: f64, running: bool) {
        if !running || self.counter.is_some_and(|old| counter < old) {
            self.until = 0.0;
        } else if self.counter.is_some_and(|old| counter > old) {
            self.until = now + 0.14;
        }
        self.counter = Some(counter);
    }
    pub fn active(&self, now: f64) -> bool {
        now.is_finite() && now < self.until
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_actual_transfers_light_lamps_and_pause_or_reset_clears_afterglow() {
        let mut pulse = ActivityPulse::default();
        pulse.observe(20, 1.0, true);
        assert!(!pulse.active(1.0));
        pulse.observe(21, 2.0, true);
        assert!(pulse.active(2.1));
        assert!(!pulse.active(2.15));
        pulse.observe(22, 3.0, true);
        pulse.observe(0, 3.01, true);
        assert!(!pulse.active(3.01));
        pulse.observe(1, 4.0, true);
        pulse.observe(1, 4.01, false);
        assert!(!pulse.active(4.01));
    }
}
