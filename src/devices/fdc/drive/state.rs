use super::*;
use crate::state::{
    StateError,
    codec::{Reader, StateCodec, Writer},
};
impl StateCodec for Drive {
    fn encode(&self, out: &mut Writer) -> Result<(), StateError> {
        let Self {
            mode: _,
            image: _,
            head_track: _,
            side: _,
            available: _,
            write_protected: _,
            changed: _,
            generation: _,
            motor: _,
            motor_off_deadline: _,
            rotation_epoch: _,
            phase_at_epoch: _,
        } = self;

        self.mode.encode(out)?;
        self.image
            .as_ref()
            .map(DiskImage::state_bytes)
            .encode(out)?;
        self.head_track.encode(out)?;
        self.side.encode(out)?;
        self.available.encode(out)?;
        self.write_protected.encode(out)?;
        self.changed.encode(out)?;
        self.generation.encode(out)?;
        self.motor.encode(out)?;
        self.motor_off_deadline.encode(out)?;
        self.rotation_epoch.encode(out)?;
        self.phase_at_epoch.encode(out)
    }
    fn decode(&mut self, input: &mut Reader<'_>) -> Result<(), StateError> {
        self.mode.decode(input)?;
        let mut image: Option<Vec<u8>> = None;
        image.decode(input)?;
        self.image = image
            .map(|bytes| {
                DiskImage::from_state_bytes(&bytes)
                    .map_err(|_| StateError::Invalid("disk image state"))
            })
            .transpose()?;
        self.head_track.decode(input)?;
        self.side.decode(input)?;
        self.available.decode(input)?;
        self.write_protected.decode(input)?;
        self.changed.decode(input)?;
        self.generation.decode(input)?;
        self.motor.decode(input)?;
        self.motor_off_deadline.decode(input)?;
        self.rotation_epoch.decode(input)?;
        self.phase_at_epoch.decode(input)?;
        if self.head_track > 79 || self.side > 1 || self.phase_at_epoch >= REVOLUTION_CYCLES {
            return Err(StateError::Invalid("drive mechanics state"));
        }
        Ok(())
    }
}
