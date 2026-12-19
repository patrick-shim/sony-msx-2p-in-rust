//! Pure wall-duration to emulated-cycle budgeting. The worker supplies Instant
//! durations; emulated hardware never observes the wall clock.
use std::time::Duration;
pub const MASTER_HZ: u64 = 3_579_545;
pub const MAX_CATCH_UP: u64 = 119_472; // Two NTSC frames, never an unbounded backlog.
#[derive(Debug, Clone)]
pub struct Pacer {
    anchor: Duration,
    cycles: u64,
    speed: u16,
    resets: u64,
}
impl Pacer {
    pub fn new(now: Duration, cycles: u64, speed: u16) -> Self {
        Self {
            anchor: now,
            cycles,
            speed,
            resets: 0,
        }
    }
    pub fn rebase(&mut self, now: Duration, cycles: u64) {
        self.anchor = now;
        self.cycles = cycles;
    }
    pub fn set_speed(&mut self, now: Duration, cycles: u64, speed: u16) {
        self.speed = speed;
        self.rebase(now, cycles);
    }
    pub fn resets(&self) -> u64 {
        self.resets
    }
    pub fn target(&mut self, now: Duration, current: u64) -> u64 {
        let elapsed = now.saturating_sub(self.anchor).as_nanos();
        let delta = (elapsed * u128::from(MASTER_HZ) * u128::from(self.speed) / 100_000_000_000)
            .min(u128::from(u64::MAX)) as u64;
        let target = self.cycles.saturating_add(delta);
        if target.saturating_sub(current) > MAX_CATCH_UP {
            self.resets = self.resets.saturating_add(1);
            self.rebase(now, current.saturating_add(MAX_CATCH_UP));
            current.saturating_add(MAX_CATCH_UP)
        } else {
            target
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rational_budget_is_exact_and_backlog_is_bounded() {
        let mut clock = Pacer::new(Duration::ZERO, 0, 100);
        assert_eq!(clock.target(Duration::from_millis(10), 0), 35_795);
        assert_eq!(
            clock.target(Duration::from_secs(1), MASTER_HZ - 1),
            MASTER_HZ
        );
        clock.set_speed(Duration::from_secs(1), MASTER_HZ, 50);
        assert_eq!(
            clock.target(Duration::from_secs(2), MASTER_HZ + MASTER_HZ / 2),
            MASTER_HZ + MASTER_HZ / 2
        );
        let current = MASTER_HZ + MASTER_HZ / 2;
        assert_eq!(
            clock.target(Duration::from_secs(60), current),
            current + MAX_CATCH_UP
        );
        assert_eq!(clock.resets(), 1);
        assert_eq!(
            clock.target(Duration::from_secs(60), current),
            current + MAX_CATCH_UP
        );
    }
}
