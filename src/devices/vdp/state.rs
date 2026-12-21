//! Private whole-machine state hooks.
use super::*;
use crate::state::{StateError, codec::state_fields};
state_fields!(ScannedLine {
    line,
    width,
    pixels,
    scanned,
    display_lines,
    interlaced,
});
impl ScannedLine {
    fn validate_state(&mut self) -> Result<(), StateError> {
        if self.line > 211
            || ![256, 512].contains(&self.width)
            || !(self.pixels.len() == self.width || self.pixels.is_empty() && self.scanned == 0)
            || self.scanned > self.width
            || ![192, 212].contains(&self.display_lines)
        {
            return Err(StateError::Invalid("scanned line geometry"));
        }
        Ok(())
    }
}
state_fields!(CpuVramRequest {
    physical_address,
    write,
    value,
    expansion
});
impl CpuVramRequest {
    fn validate_state(&mut self) -> Result<(), StateError> {
        if self.physical_address >= VRAM_BYTES as u32 {
            return Err(StateError::Invalid("pending CPU VRAM address"));
        }
        Ok(())
    }
}
state_fields!(CpuReadResult { ready_at, value });
impl CpuReadResult {
    fn validate_state(&mut self) -> Result<(), StateError> {
        Ok(())
    }
}
state_fields!(Vdp {
    vram,
    registers,
    palette,
    pointer,
    data_buffer,
    pending_cpu,
    pending_read,
    data_latch,
    control_latch,
    palette_latch,
    vertical_irq,
    horizontal_irq,
    line_mode,
    scanline,
    clock,
    blink,
    commands,
    sprites,
    frame,
} skip{trace, capture});
impl Vdp {
    fn validate_state(&mut self) -> Result<(), StateError> {
        self.trace = None;
        if let Some(capture) = &mut self.capture {
            capture.discard_partial();
        }
        if self.clock.frames > self.clock.cycles / (262 * 228) + 1
            || self.pointer > 0x3fff
            || self.registers[15] > 15
            || self.registers[16] > 15
            || self.registers[17] & 0x40 != 0
            || self.palette.iter().any(|v| v & !0x777 != 0)
            || self.pending_cpu.is_some() != self.commands.cpu_slot().is_some()
            || self
                .commands
                .cpu_slot()
                .is_some_and(|slot| slot <= self.commands.master_clock())
            || self.pending_read.is_some_and(|read| {
                read.ready_at <= self.commands.master_clock()
                    || read.ready_at > self.commands.master_clock().saturating_add(3)
            })
            || self.clock.cycles.checked_mul(6) != Some(self.commands.master_clock())
        {
            return Err(StateError::Invalid("VDP register range"));
        }
        Ok(())
    }
}
