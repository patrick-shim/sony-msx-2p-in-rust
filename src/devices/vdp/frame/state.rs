//! Private whole-machine state hooks.
use super::*;
use crate::state::{StateError, codec::state_fields};
state_fields!(Frame {
    width,
    height,
    pixels,
    number,
    field
});
impl Frame {
    fn validate_state(&mut self) -> Result<(), StateError> {
        if ![256, 512].contains(&self.width)
            || ![192, 212, 384, 424].contains(&self.height)
            || self.pixels.len() != self.width * self.height * 3
        {
            return Err(StateError::Invalid("completed frame geometry"));
        }
        Ok(())
    }
}
state_fields!(FrameAccumulator {
    rows,
    geometry,
    writing_field,
    interlaced,
    completed
});
impl FrameAccumulator {
    fn validate_state(&mut self) -> Result<(), StateError> {
        if self.rows.len() != 424
            || self
                .rows
                .iter()
                .flatten()
                .any(|r| ![256, 512].contains(&r.len()))
            || self.writing_field.is_some_and(|v| v > 1)
            || self
                .geometry
                .iter()
                .flatten()
                .any(|&(w, h)| ![256, 512].contains(&w) || ![192, 212].contains(&h))
        {
            return Err(StateError::Invalid("frame accumulator geometry"));
        }
        Ok(())
    }
}
