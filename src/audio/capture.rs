//! Optional bounded PCM storage. Recording cannot change chip or mixer state.
use super::AudioError;

pub const MAX_CAPTURE_SAMPLES: usize = 64_000_000;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaptureConfig {
    pub start_cycle: u64,
    pub end_cycle: Option<u64>,
    pub max_samples: usize,
}
impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            start_cycle: 0,
            end_cycle: None,
            max_samples: 1_440_000,
        }
    }
}
impl CaptureConfig {
    pub fn validate(self) -> Result<(), AudioError> {
        if self.end_cycle.is_some_and(|end| end <= self.start_cycle) {
            return Err(AudioError::CycleWindow);
        }
        if self.max_samples > MAX_CAPTURE_SAMPLES {
            return Err(AudioError::CaptureLimit);
        }
        Ok(())
    }
}
pub struct PcmCapture {
    config: CaptureConfig,
    samples: Vec<i16>,
    dropped: u64,
    first_cycle: Option<u64>,
    last_cycle: Option<u64>,
}
impl PcmCapture {
    pub fn new(config: CaptureConfig) -> Result<Self, AudioError> {
        config.validate()?;
        Ok(Self {
            config,
            samples: Vec::new(),
            dropped: 0,
            first_cycle: None,
            last_cycle: None,
        })
    }
    pub fn config(&self) -> CaptureConfig {
        self.config
    }
    pub fn samples(&self) -> &[i16] {
        &self.samples
    }
    pub fn dropped(&self) -> u64 {
        self.dropped
    }
    pub fn first_cycle(&self) -> Option<u64> {
        self.first_cycle
    }
    pub fn last_cycle(&self) -> Option<u64> {
        self.last_cycle
    }
    pub(super) fn record(&mut self, cycle: u64, sample: i16) {
        if cycle < self.config.start_cycle || self.config.end_cycle.is_some_and(|end| cycle >= end)
        {
            return;
        }
        if self.samples.len() < self.config.max_samples {
            self.first_cycle.get_or_insert(cycle);
            self.last_cycle = Some(cycle);
            self.samples.push(sample);
        } else {
            self.dropped = self.dropped.saturating_add(1);
        }
    }
}
