use super::*;
use crate::state::{
    StateError,
    codec::{state_enum, state_fields},
};
state_enum!(EnvelopeStage {
    Off = 0,
    Damp = 1,
    Attack = 2,
    Decay = 3,
    Sustain = 4,
    Release = 5,
});
state_fields!(Envelope { level, stage, key });
impl Envelope {
    fn validate_state(&mut self) -> Result<(), StateError> {
        if self.level > 127 {
            return Err(StateError::Invalid("OPLL envelope level"));
        }
        Ok(())
    }
}
