//! Private whole-machine state hooks.
use super::*;
use crate::state::codec::state_enum;
use crate::state::{StateError, codec::state_fields};
state_enum!(Layout {
    Screen5 = 0,
    Screen6 = 1,
    Screen7 = 2,
    Screen8 = 3,
    NonBitmap = 4,
});
state_fields!(CommandEngine {
    layout,
    code,
    op,
    arg,
    status,
    color,
    pending_input,
    sx,
    sy,
    dx,
    dy,
    start_sx,
    start_dx,
    nx,
    ny,
    columns,
    columns_left,
    rows_left,
    step_x,
    step_y,
    line_error,
    line_steps,
    asx,
    clock,
    phase,
    ready_at,
    source_byte,
    destination_byte,
    cpu_slot,
    next_cost,
    issued,
    completed,
    aborted,
    unsupported,
});
impl CommandEngine {
    fn validate_state(&mut self) -> Result<(), StateError> {
        let active = self.status & CE != 0;
        if active != (self.code != 0)
            || (1..=3).contains(&self.code)
            || active
                && self.code >= 8
                && (self.columns == 0
                    || self.columns_left == 0
                    || self.columns_left > self.columns
                    || self.rows_left == 0)
            || active && self.code == 7 && self.line_steps > self.nx
        {
            return Err(StateError::Invalid("VDP command execution counters"));
        }
        if self.code > 15
            || self.op > 15
            || self.nx > 1024
            || self.ny > 1024
            || self.columns > 1024
            || self.columns_left > 1024
            || self.rows_left > 1024
            || ![-1, 1].contains(&self.step_y)
            || ![-4, -2, -1, 1, 2, 4].contains(&self.step_x)
            || self.next_cost > 256
            || self.phase > 2
            || self.code != 0 && self.phase >= self.phase_count()
            || self.clock > u64::MAX / 4
            || self.ready_at > self.clock + 1_048_576
            || self.cpu_slot.is_some_and(|slot| slot > self.clock + 2048)
        {
            return Err(StateError::Invalid("VDP command range"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        machine::{BiosImages, Machine},
        state::codec::{Reader, StateCodec, Writer},
    };

    fn active(code: u8) -> CommandEngine {
        let mut registers = [0; 64];
        registers[0] = 6;
        registers[1] = 0x40;
        registers[40] = 2;
        registers[42] = 2;
        let mut engine = CommandEngine::default();
        engine.start(code << 4, &registers);
        engine
    }
    fn forgeries() -> Vec<CommandEngine> {
        let mut cases = Vec::new();
        let rectangle = active(0x0c);
        let mut bad = rectangle.clone();
        bad.columns_left = 0;
        cases.push(bad);
        let mut bad = rectangle.clone();
        bad.rows_left = 0;
        cases.push(bad);
        let mut bad = rectangle.clone();
        bad.columns_left = bad.columns + 1;
        cases.push(bad);
        let mut bad = rectangle.clone();
        bad.code = 0;
        cases.push(bad);
        let mut bad = rectangle;
        bad.code = 1;
        cases.push(bad);
        let mut bad = active(7);
        bad.line_steps = u16::MAX;
        cases.push(bad);
        cases
    }
    #[test]
    fn forged_active_command_counters_fail_before_execution() {
        for forged in forgeries() {
            let mut bytes = Writer::new();
            forged.encode(&mut bytes).unwrap();
            let bytes = bytes.into_bytes();
            let mut decoded = CommandEngine::default();
            assert!(
                decoded.decode(&mut Reader::new(&bytes)).is_err(),
                "accepted {forged:?}"
            );
        }
    }
    #[test]
    fn active_boundaries_and_completed_commands_remain_restorable() {
        let mut valid: Vec<_> = (4..=15).map(active).collect();
        let mut zero_length_line = active(7);
        zero_length_line.nx = 0;
        zero_length_line.line_error = 32767; // Actual NX=0 initialization.
        valid.push(zero_length_line);
        let mut completed = active(0x0c);
        let mut vram = [0; 131072];
        completed.perform_unit(&mut vram);
        completed.perform_unit(&mut vram);
        assert_eq!(completed.rows_left, 0);
        valid.push(completed);
        for engine in valid {
            let mut out = Writer::new();
            engine.encode(&mut out).unwrap();
            let bytes = out.into_bytes();
            let mut decoded = CommandEngine::default();
            let mut input = Reader::new(&bytes);
            decoded.decode(&mut input).unwrap();
            input.finish().unwrap();
            let mut out = Writer::new();
            decoded.encode(&mut out).unwrap();
            assert_eq!(out.into_bytes(), bytes);
        }
    }
    #[test]
    fn valid_checksum_command_forgery_cannot_replace_a_live_machine() {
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
        live.bus.vdp.write_register(0, 6);
        live.bus.vdp.write_register(1, 0x40);
        let baseline = live.save_state().unwrap();
        for engine in forgeries() {
            let mut forged = live.restored_state(&baseline).unwrap();
            forged.bus.vdp.commands = engine;
            let bytes = forged.save_state().unwrap();
            // Repacking creates a correct container checksum, so rejection must
            // come from execution invariants rather than superficial integrity.
            Machine::state_metadata(&bytes).unwrap();
            assert!(live.restore_state(&bytes).is_err());
            assert_eq!(live.save_state().unwrap(), baseline);
        }
    }
}
