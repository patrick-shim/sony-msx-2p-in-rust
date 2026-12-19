//! Whole-machine execution state; diagnostics remain detached.
use super::*;
use crate::state::{
    StateError,
    codec::{state_enum, state_fields},
};
state_fields!(Controller {
    timing,
    command,
    track,
    sector,
    data,
    errors,
    type_one,
    busy,
    drq,
    intrq,
    phase,
    transfer,
    deadline,
    last_cycle,
    direction_in,
    remaining_steps,
    restore,
    update_track,
    step_rate,
    seek_target,
    head_loaded_until,
    force_flags,
    force_index,
    immediate_irq,
    last_ready,
    latched_physical,
    latched_track,
    latched_side,
    latched_sector,
    latched_track_register,
    media_generation,
    buffer,
    position,
    pending_write,
    byte_origin,
    byte_tick,
    write_start,
    final_errors,
    search_error,
    commands_accepted,
    bytes_read,
    bytes_written,
    sectors_written,
} skip{trace});
impl Controller {
    pub(crate) fn state_physical_selection(&self) -> Option<(u8, u8, usize)> {
        if self.busy
            && !self.type_one
            && matches!(
                self.transfer,
                Transfer::ReadSector | Transfer::WriteSector | Transfer::ReadAddress
            )
        {
            self.latched_physical
                .map(|index| (self.latched_track, self.latched_side, index))
        } else {
            None
        }
    }
    fn validate_state(&mut self) -> Result<(), StateError> {
        self.trace = None;
        if self.buffer.len() > 16384
            || (if self.transfer == Transfer::WriteTrack {
                self.position > 6251
            } else {
                self.position > self.buffer.len()
            })
            || self.latched_side > 1
            || self.latched_track > 79
            || self.remaining_steps > 256
            || self.phase == Phase::Step && self.remaining_steps == 0
            || self.byte_tick > 20000
            || self.force_flags > 7
            || self.latched_physical.is_some_and(|id| id >= 64)
            || self.deadline.is_some_and(|d| d < self.last_cycle)
        {
            return Err(StateError::Invalid("FDC transfer state"));
        }
        Ok(())
    }
}
state_enum!(Phase {
    Idle = 0,
    Step = 1,
    StepSettle = 2,
    Verify = 3,
    Search = 4,
    Read = 5,
    WriteFirstRequest = 6,
    WriteFirstCheck = 7,
    WriteStart = 8,
    Write = 9,
    ReadTrackWait = 10,
    WriteTrackRequest = 11,
    WriteTrackFirstCheck = 12,
    WriteTrackWait = 13,
    TrackWrite = 14,
    TrackWriteCrc = 15,
    Complete = 16,
    SearchError = 17,
});
state_enum!(Transfer {
    None = 0,
    ReadSector = 1,
    WriteSector = 2,
    ReadAddress = 3,
    ReadTrack = 4,
    WriteTrack = 5,
});

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::codec::{Reader, StateCodec, Writer};

    fn decode(source: &Controller) -> Result<Controller, StateError> {
        let mut out = Writer::new();
        source.encode(&mut out)?;
        let bytes = out.into_bytes();
        let mut result = Controller::default();
        let mut input = Reader::new(&bytes);
        result.decode(&mut input)?;
        input.finish()?;
        Ok(result)
    }
    #[test]
    fn forged_pending_step_cannot_underflow_the_seek_counter() {
        let source = Controller {
            phase: Phase::Step,
            busy: true,
            remaining_steps: 0,
            deadline: Some(0),
            ..Controller::default()
        };
        assert!(decode(&source).is_err());
    }
    #[test]
    fn last_step_and_zero_remaining_settle_boundary_remain_restorable() {
        let mut source = Controller::default();
        let mut drive = Drive::default();
        source.write_register(1, 0, 0, &mut drive);
        source.write_register(3, 1, 0, &mut drive);
        source.write_register(0, 0x10, 0, &mut drive);
        assert_eq!(source.phase, Phase::Step);
        assert_eq!(source.remaining_steps, 1);
        decode(&source).unwrap();
        source.advance(source.deadline.unwrap(), &mut drive);
        assert_eq!(source.phase, Phase::StepSettle);
        assert_eq!(source.remaining_steps, 0);
        decode(&source).unwrap();
    }
    #[test]
    fn valid_checksum_pending_step_forgery_does_not_replace_the_machine() {
        use crate::machine::{BiosImages, Machine};
        let mut live = Machine::new(BiosImages {
            bios: vec![0; 32768],
            extension: vec![0; 16384],
            disk: vec![0; 16384],
            kanji_driver: vec![0; 32768],
            music: vec![0; 16384],
            kanji_font: vec![0; 262144],
            firmware: vec![0; 1048576],
        })
        .unwrap();
        let baseline = live.save_state().unwrap();
        let mut forged = live.restored_state(&baseline).unwrap();
        forged.bus.fdc.controller = Controller {
            phase: Phase::Step,
            busy: true,
            remaining_steps: 0,
            deadline: Some(0),
            ..Controller::default()
        };
        let bytes = forged.save_state().unwrap();
        Machine::state_metadata(&bytes).unwrap();
        assert!(live.restore_state(&bytes).is_err());
        assert_eq!(live.save_state().unwrap(), baseline);
    }
}
