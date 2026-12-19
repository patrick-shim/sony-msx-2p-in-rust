use super::*;
use crate::state::{
    StateError,
    codec::{Reader, StateCodec, Writer},
};
impl StateCodec for Cassette {
    fn encode(&self, out: &mut Writer) -> Result<(), StateError> {
        let Self {
            image: _,
            position_cycles: _,
            level_index: _,
            fraction: _,
            last_cycle: _,
            motor_on: _,
            output_high: _,
            capture_limit: _,
            capture_end: _,
            samples: _,
            dropped: _,
        } = self;

        self.image
            .as_ref()
            .map(TapeImage::state_bytes)
            .encode(out)?;
        self.position_cycles.encode(out)?;
        self.level_index.encode(out)?;
        self.fraction.encode(out)?;
        self.last_cycle.encode(out)?;
        self.motor_on.encode(out)?;
        self.output_high.encode(out)?;
        self.capture_limit.encode(out)?;
        self.capture_end.encode(out)?;
        self.samples.len().encode(out)?;
        for sample in &self.samples {
            sample.cycle.encode(out)?;
            sample.motor_on.encode(out)?;
            sample.output_high.encode(out)?;
        }
        self.dropped.encode(out)
    }
    fn decode(&mut self, input: &mut Reader<'_>) -> Result<(), StateError> {
        let mut image: Option<Vec<u8>> = None;
        image.decode(input)?;
        self.image = image
            .map(|bytes| {
                TapeImage::from_state_bytes(&bytes)
                    .map_err(|_| StateError::Invalid("cassette signal"))
            })
            .transpose()?;
        self.position_cycles.decode(input)?;
        self.level_index.decode(input)?;
        self.fraction.decode(input)?;
        self.last_cycle.decode(input)?;
        self.motor_on.decode(input)?;
        self.output_high.decode(input)?;
        self.capture_limit.decode(input)?;
        self.capture_end.decode(input)?;
        if self.capture_end.is_some_and(|end| end > self.last_cycle)
            || self.capture_limit.is_some() && self.capture_end.is_some()
        {
            return Err(StateError::Invalid("cassette recording endpoint"));
        }
        let mut count = 0usize;
        count.decode(input)?;
        if count > 1048576 || self.capture_limit.is_some_and(|limit| limit > 1048576) {
            return Err(StateError::Invalid("cassette recording capacity"));
        }
        input.reserve::<CassetteSample>(count)?;
        self.samples.clear();
        for _ in 0..count {
            let mut sample = CassetteSample {
                cycle: 0,
                motor_on: false,
                output_high: false,
            };
            sample.cycle.decode(input)?;
            sample.motor_on.decode(input)?;
            sample.output_high.decode(input)?;
            if sample.cycle > self.last_cycle
                || self
                    .samples
                    .last()
                    .is_some_and(|last| last.cycle > sample.cycle)
            {
                return Err(StateError::Invalid("cassette recording order"));
            }
            self.samples.push(sample);
        }
        self.dropped.decode(input)?;
        if let Some(image) = &self.image {
            if self.position_cycles > image.duration_cycles()
                || self.level_index != image.span_index(self.position_cycles)
            {
                return Err(StateError::Invalid("cassette cursor"));
            }
            let start = self
                .level_index
                .checked_sub(1)
                .map_or(0, |i| image.spans()[i].end_cycle);
            if self.fraction
                != if self.level_index == image.spans().len() {
                    0
                } else {
                    self.position_cycles - start
                }
            {
                return Err(StateError::Invalid("cassette fraction"));
            }
        } else if self.position_cycles != 0 || self.level_index != 0 || self.fraction != 0 {
            return Err(StateError::Invalid("cassette cursor without image"));
        }
        Ok(())
    }
}
