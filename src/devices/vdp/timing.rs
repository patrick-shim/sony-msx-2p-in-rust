//! Raster positions in CPU T-states (six VDP master clocks per T-state).
//! Phase zero is the start of the lower border for the unadjusted picture.
pub const CYCLES_PER_LINE: u64 = 228;
pub const LINES_PER_FRAME: u64 = 262;
pub const CYCLES_PER_FRAME: u64 = CYCLES_PER_LINE * LINES_PER_FRAME;
/// V9958 mode/BL/SPD sampling in the left erase interval. Measurements fit
/// 175..180 master clocks; use 178, rounded up to our whole CPU T-state clock.
/// https://github.com/openMSX/openMSX/issues/1310#issuecomment-751824522
/// https://github.com/openMSX/openMSX/commit/9248f90da4d4441c662d4a4420580992ca84e6e4
pub const DISPLAY_LATCH_CYCLE: u32 = 178u32.div_ceil(6);
/// Fixed captured-picture window, excluding analog borders. R18 shifts content
/// within this window in the renderer; it must not shift the beam index twice.
pub const ACTIVE_START_MASTER: u32 = 258;
pub const ACTIVE_END_CYCLE: u32 = (ACTIVE_START_MASTER + 1024).div_ceil(6);

pub fn signed_nibble(value: u8) -> i16 {
    i16::from(value & 15) - if value & 8 != 0 { 16 } else { 0 }
}
pub fn display_lines(registers: &[u8; 64]) -> usize {
    if registers[9] & 128 != 0 { 212 } else { 192 }
}
pub fn frame_lines(registers: &[u8; 64]) -> u64 {
    if registers[9] & 2 != 0 { 313 } else { 262 }
}

#[derive(Debug, Default)]
pub struct RasterClock {
    pub cycles: u64,
    pub frames: u64,
    pub field: bool,
    frame_cycle: u64,
}
impl RasterClock {
    pub fn line(&self) -> u64 {
        self.frame_cycle / CYCLES_PER_LINE
    }
    pub fn cycles_to_line_end(&self) -> u32 {
        (CYCLES_PER_LINE - self.frame_cycle % CYCLES_PER_LINE) as u32
    }
    pub fn line_cycle(&self) -> u32 {
        (self.frame_cycle % CYCLES_PER_LINE) as u32
    }
    pub fn display_line(&self, registers: &[u8; 64]) -> Option<u16> {
        let y = self.interrupt_line(registers);
        (usize::from(y) < display_lines(registers)).then_some(y)
    }
    /// The line comparator continues counting through the vertical border;
    /// active-picture clipping must not suppress bottom-border line IRQs.
    pub fn interrupt_line(&self, registers: &[u8; 64]) -> u16 {
        let lines = frame_lines(registers);
        // R18 positive values shift UP; negative values shift DOWN.
        let start =
            lines as i16 - display_lines(registers) as i16 - signed_nibble(registers[18] >> 4);
        let y = (self.line() as i16 - start).rem_euclid(lines as i16);
        y as u16
    }
    pub fn horizontal_blank(&self, registers: &[u8; 64]) -> bool {
        let master = (self.frame_cycle % CYCLES_PER_LINE) as i16 * 6;
        let left = 258 - signed_nibble(registers[18]) * 4;
        !(left..left + 1024).contains(&master)
    }
    /// Caller splits at line ends, so one call crosses at most one frame edge.
    pub fn advance(&mut self, cycles: u32, registers: &[u8; 64]) -> bool {
        self.cycles += u64::from(cycles);
        self.frame_cycle += u64::from(cycles);
        let frame = frame_lines(registers) * CYCLES_PER_LINE;
        if self.frame_cycle >= frame {
            self.frame_cycle %= frame;
            self.frames += 1;
            self.field = !self.field;
            true
        } else {
            false
        }
    }
}

#[derive(Default)]
pub struct BlinkClock {
    pub on: bool,
    remaining: u16,
}
impl BlinkClock {
    pub fn configure(&mut self, value: u8) {
        self.on = value & 0xf0 != 0;
        self.remaining = if value & 0xf0 != 0 && value & 15 != 0 {
            u16::from(value >> 4) * 10
        } else {
            0
        };
    }
    pub fn frame(&mut self, value: u8) {
        if self.remaining == 0 {
            return;
        }
        self.remaining -= 1;
        if self.remaining == 0 {
            self.on = !self.on;
            self.remaining = u16::from(if self.on { value >> 4 } else { value & 15 }) * 10;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn line_geometry_adjust_and_pal_do_not_depend_on_wall_clock() {
        let mut clock = RasterClock::default();
        let mut registers = [0; 64];
        assert_eq!(clock.display_line(&registers), None);
        for _ in 0..70 {
            clock.advance(228, &registers);
        }
        assert_eq!(clock.display_line(&registers), Some(0));
        registers[18] = 0x10;
        assert_eq!(clock.display_line(&registers), Some(1));
        registers[18] = 0xf0;
        assert_eq!(clock.display_line(&registers), None);
        registers[9] = 0x82;
        registers[18] = 0;
        assert_eq!(frame_lines(&registers), 313);
        assert_eq!(display_lines(&registers), 212);
    }
    #[test]
    fn blink_zero_periods_freeze_and_rewrites_restart_the_counter() {
        let mut blink = BlinkClock::default();
        blink.configure(0x12);
        for _ in 0..9 {
            blink.frame(0x12);
        }
        assert!(blink.on);
        blink.frame(0x12);
        assert!(!blink.on);
        for _ in 0..20 {
            blink.frame(0x12);
        }
        assert!(blink.on);
        blink.configure(0x01);
        assert!(!blink.on);
        blink.configure(0x10);
        for _ in 0..100 {
            blink.frame(0x10);
        }
        assert!(blink.on);
    }
}

mod state;
