//! Deterministic cassette signal transport. Image decoding is filesystem-free
//! in msx-cassette-image; the guest sees only the timed cassette input pin.

use msx_cassette_image::{TapeError, TapeImage};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CassetteSample {
    pub cycle: u64,
    pub motor_on: bool,
    pub output_high: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CassetteSnapshot {
    pub loaded: bool,
    pub motor_on: bool,
    pub output_high: bool,
    pub input_high: bool,
    pub level_index: usize,
    pub level_fraction: u64,
    pub captured: usize,
    pub dropped: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cassette {
    image: Option<TapeImage>,
    position_cycles: u64,
    level_index: usize,
    fraction: u64,
    last_cycle: u64,
    motor_on: bool,
    output_high: bool,
    capture_limit: Option<usize>,
    capture_end: Option<u64>,
    samples: Vec<CassetteSample>,
    dropped: u64,
}
impl Cassette {
    pub const MAX_LEVELS: usize = 4 * 1024 * 1024;
    pub fn load(
        &mut self,
        levels: Vec<bool>,
        cycles_per_level: u64,
        now: u64,
    ) -> Result<(), &'static str> {
        if cycles_per_level == 0 {
            return Err("cassette level duration must be positive");
        }
        if levels.len() > Self::MAX_LEVELS {
            return Err("cassette level fixture exceeds limit");
        }
        let image = TapeImage::from_levels(levels.into_iter().map(|high| (high, cycles_per_level)))
            .map_err(|_| "cassette fixture duration or span limit exceeded")?;
        self.load_image(image, now);
        Ok(())
    }
    pub fn load_image(&mut self, image: TapeImage, now: u64) {
        self.advance_to(now);
        self.image = Some(image);
        self.position_cycles = 0;
        self.level_index = 0;
        self.fraction = 0;
    }
    pub fn image(&self) -> Option<&TapeImage> {
        self.image.as_ref()
    }
    pub fn position_cycles(&self) -> u64 {
        self.position_cycles
    }
    pub fn eject(&mut self, now: u64) {
        self.advance_to(now);
        self.image = None;
        self.position_cycles = 0;
        self.level_index = 0;
        self.fraction = 0;
    }
    pub fn rewind(&mut self, now: u64) {
        self.advance_to(now);
        self.position_cycles = 0;
        self.level_index = 0;
        self.fraction = 0;
    }
    pub fn loaded(&self) -> bool {
        self.image.is_some()
    }
    pub fn input_high(&self) -> bool {
        self.image
            .as_ref()
            .is_none_or(|image| image.level_at(self.position_cycles))
    }
    pub fn motor_on(&self) -> bool {
        self.motor_on
    }
    pub fn output_high(&self) -> bool {
        self.output_high
    }
    pub fn advance_to(&mut self, now: u64) {
        if now <= self.last_cycle {
            return;
        }
        let delta = now - self.last_cycle;
        self.last_cycle = now;
        if !self.motor_on {
            return;
        }
        if let Some(image) = &self.image {
            self.position_cycles = self
                .position_cycles
                .saturating_add(delta)
                .min(image.duration_cycles());
            self.level_index = image.span_index(self.position_cycles);
            self.fraction = if self.level_index == image.spans().len() {
                0
            } else {
                self.position_cycles
                    - if self.level_index == 0 {
                        0
                    } else {
                        image.spans()[self.level_index - 1].end_cycle
                    }
            };
        }
    }
    pub fn set_lines(&mut self, motor_on: bool, output_high: bool, now: u64) {
        self.advance_to(now);
        if self.motor_on == motor_on && self.output_high == output_high {
            return;
        }
        self.motor_on = motor_on;
        self.output_high = output_high;
        if let Some(limit) = self.capture_limit {
            if self.samples.len() < limit {
                self.samples.push(CassetteSample {
                    cycle: self.last_cycle,
                    motor_on,
                    output_high,
                });
            } else {
                self.dropped = self.dropped.saturating_add(1);
            }
        }
    }
    pub fn set_capture(&mut self, limit: Option<usize>) -> Result<(), &'static str> {
        if limit.is_some_and(|limit| limit > 1_048_576) {
            return Err("cassette capture exceeds limit");
        }
        self.capture_limit = limit;
        self.capture_end = None;
        self.samples.clear();
        self.dropped = 0;
        Ok(())
    }
    pub fn stop_capture(&mut self) {
        self.capture_limit = None;
        self.capture_end = Some(self.last_cycle);
    }
    pub fn recording(&self) -> bool {
        self.capture_limit.is_some()
    }
    /// Recording advances only while the guest drives MOTOR on. Stopping a
    /// capture preserves its edges, and overflow cannot silently become a WAV.
    pub fn recorded_image(&self, now: u64) -> Result<TapeImage, TapeError> {
        if self.dropped != 0 {
            return Err(TapeError::Limit("recording has dropped edges"));
        }
        let mut levels = Vec::new();
        let now = self.capture_end.map_or(now, |end| now.min(end));
        for (index, sample) in self.samples.iter().enumerate() {
            let end = self
                .samples
                .get(index + 1)
                .map_or(now.max(sample.cycle), |next| next.cycle);
            if sample.motor_on && end > sample.cycle {
                levels.push((sample.output_high, end - sample.cycle));
            }
        }
        if levels.is_empty() {
            return Err(TapeError::Format("no motor-on cassette output recorded"));
        }
        TapeImage::from_levels(levels)
    }
    pub fn samples(&self) -> &[CassetteSample] {
        &self.samples
    }
    pub fn dropped(&self) -> u64 {
        self.dropped
    }
    pub fn snapshot(&self) -> CassetteSnapshot {
        CassetteSnapshot {
            loaded: self.loaded(),
            motor_on: self.motor_on,
            output_high: self.output_high,
            input_high: self.input_high(),
            level_index: self.level_index,
            level_fraction: self.fraction,
            captured: self.samples.len(),
            dropped: self.dropped,
        }
    }
}

mod state;
