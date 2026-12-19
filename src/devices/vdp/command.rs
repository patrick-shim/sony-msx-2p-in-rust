//! Incremental V9958 bitmap commands, operating directly on owned physical VRAM.
//!
//! Costs are expressed in VDP master clocks (six per Z80 T-state), grounded in
//! the project's V9958 fact sheet: HMMV 48, HMMM 88, YMMM 64, LMMV 96,
//! LMMM 120 and LINE 112 per unit, with their documented row/minor overhead.
//! Each source read, destination read and write waits for its actual measured
//! access slot after the command's internal delay. CPU slots have priority.
//! Timing facts, independently implemented from bus measurements:
//! https://openmsx.org/vdp-vram-timing/vdp-timing.html#position-of-access-slots
//! This models the allocation grid, not analog DRAM pins. CPU-transfer
//! costs are inferred read/write analogs, not independently measured timings.

const CE: u8 = 0x01;
const BD: u8 = 0x10;
const TR: u8 = 0x80;
mod slots;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandSnapshot {
    pub command: u8,
    pub status: u8,
    pub color: u8,
    pub source_x: u16,
    pub source_y: u16,
    pub destination_x: u16,
    pub destination_y: u16,
    pub columns_remaining: u16,
    pub rows_remaining: u16,
    pub units_remaining: u32,
    pub next_unit_vdp_clocks: u32,
    pub cpu_data_pending: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layout {
    Screen5,
    Screen6,
    Screen7,
    Screen8,
    NonBitmap,
}

impl Layout {
    fn decode(regs: &[u8; 64]) -> Option<Self> {
        let base = ((regs[0] & 14) << 1) | ((regs[1] & 8) >> 2) | ((regs[1] & 16) >> 4);
        match base {
            0x0c => Some(Self::Screen5),
            0x10 => Some(Self::Screen6),
            0x14 => Some(Self::Screen7),
            0x1c => Some(Self::Screen8),
            _ if regs[25] & 0x40 != 0 => Some(Self::NonBitmap),
            _ => None,
        }
    }
    fn width(self) -> u16 {
        if matches!(self, Self::Screen6 | Self::Screen7) {
            512
        } else {
            256
        }
    }
    fn bits(self) -> u8 {
        match self {
            Self::Screen5 | Self::Screen7 => 4,
            Self::Screen6 => 2,
            _ => 8,
        }
    }
    fn pixels_per_byte(self) -> u16 {
        8 / u16::from(self.bits())
    }
    fn mask(self) -> u8 {
        u8::MAX >> (8 - self.bits())
    }
    fn address(self, x: u16, y: u16) -> usize {
        let x = usize::from(x);
        let y = usize::from(y);
        match self {
            Self::Screen5 => ((y & 1023) << 7) | ((x & 255) >> 1),
            Self::Screen6 => ((y & 1023) << 7) | ((x & 511) >> 2),
            Self::Screen7 => ((x & 2) << 15) | ((y & 511) << 7) | ((x & 511) >> 2),
            Self::Screen8 => ((x & 1) << 16) | ((y & 511) << 7) | ((x & 255) >> 1),
            Self::NonBitmap => ((y & 511) << 8) | (x & 255),
        }
    }
    fn shift(self, x: u16) -> u8 {
        ((!x & (self.pixels_per_byte() - 1)) as u8) * self.bits()
    }
    fn read_byte(self, vram: &[u8], x: u16, y: u16) -> u8 {
        vram.get(self.address(x, y)).copied().unwrap_or(255)
    }
    #[cfg(test)]
    fn point(self, vram: &[u8], x: u16, y: u16) -> u8 {
        (self.read_byte(vram, x, y) >> self.shift(x)) & self.mask()
    }
    fn write_byte(self, vram: &mut [u8], x: u16, y: u16, value: u8) {
        if let Some(byte) = vram.get_mut(self.address(x, y)) {
            *byte = value;
        }
    }
    #[cfg(test)]
    fn plot(self, vram: &mut [u8], x: u16, y: u16, color: u8, op: u8) {
        let source = color & self.mask();
        if op & 7 > 4 || op & 8 != 0 && source == 0 {
            return;
        }
        let shift = self.shift(x);
        let mask = self.mask();
        if let Some(byte) = vram.get_mut(self.address(x, y)) {
            let destination = (*byte >> shift) & mask;
            let result = match op & 7 {
                0 => source,
                1 => source & destination,
                2 => source | destination,
                3 => source ^ destination,
                4 => !source & mask,
                _ => unreachable!(),
            };
            *byte = (*byte & !(mask << shift)) | (result << shift);
        }
    }
}

/// A command latches its working coordinates on R46 writes. Register writes
/// during a command remain in the VDP register file for the next command;
/// R44 retains its live color/CPU-transfer-latch behavior.
#[derive(Debug, Clone)]
pub struct CommandEngine {
    layout: Layout,
    code: u8,
    op: u8,
    arg: u8,
    status: u8,
    color: u8,
    pending_input: bool,
    sx: u16,
    sy: u16,
    dx: u16,
    dy: u16,
    start_sx: u16,
    start_dx: u16,
    nx: u16,
    ny: u16,
    columns: u16,
    columns_left: u16,
    rows_left: u16,
    step_x: i16,
    step_y: i16,
    line_error: u16,
    line_steps: u16,
    asx: u16,
    clock: u64,
    phase: u8,
    ready_at: u64,
    source_byte: u8,
    destination_byte: u8,
    cpu_slot: Option<u64>,
    next_cost: u32,
    issued: u64,
    completed: u64,
    aborted: u64,
    unsupported: u64,
}

impl Default for CommandEngine {
    fn default() -> Self {
        Self {
            layout: Layout::Screen5,
            code: 0,
            op: 0,
            arg: 0,
            status: 0,
            color: 0,
            pending_input: false,
            sx: 0,
            sy: 0,
            dx: 0,
            dy: 0,
            start_sx: 0,
            start_dx: 0,
            nx: 0,
            ny: 0,
            columns: 0,
            columns_left: 0,
            rows_left: 0,
            step_x: 1,
            step_y: 1,
            line_error: 0,
            line_steps: 0,
            asx: 0,
            clock: 0,
            phase: 0,
            ready_at: 0,
            source_byte: 0,
            destination_byte: 0,
            cpu_slot: None,
            next_cost: 0,
            issued: 0,
            completed: 0,
            aborted: 0,
            unsupported: 0,
        }
    }
}

impl CommandEngine {
    pub fn status_bits(&self) -> u8 {
        self.status & (CE | BD | TR)
    }
    pub fn color(&self) -> u8 {
        self.color
    }
    pub fn commands_issued(&self) -> u64 {
        self.issued
    }
    pub fn commands_completed(&self) -> u64 {
        self.completed
    }
    pub fn commands_aborted(&self) -> u64 {
        self.aborted
    }
    pub fn unsupported_commands(&self) -> u64 {
        self.unsupported
    }
    pub fn snapshot(&self) -> CommandSnapshot {
        let (columns, rows) = if self.status & CE == 0 {
            (0, 0)
        } else {
            match self.code {
                4 | 5 => (1, 1),
                6 => (
                    if self.step_x < 0 {
                        self.sx.saturating_add(1)
                    } else {
                        self.layout.width().saturating_sub(self.sx)
                    },
                    1,
                ),
                7 => (self.nx.saturating_sub(self.line_steps).saturating_add(1), 1),
                _ => (self.columns_left, self.rows_left),
            }
        };
        CommandSnapshot {
            command: (self.code << 4) | self.op,
            status: self.status_bits(),
            color: self.color,
            source_x: self.sx,
            source_y: self.sy,
            destination_x: self.dx,
            destination_y: self.dy,
            columns_remaining: columns,
            rows_remaining: rows,
            units_remaining: u32::from(columns)
                + u32::from(rows.saturating_sub(1)) * u32::from(self.columns),
            next_unit_vdp_clocks: self.next_cost,
            cpu_data_pending: self.pending_input,
        }
    }
    pub fn border_x(&self) -> u16 {
        self.asx & 511
    }
    pub fn clear_border_detect(&mut self) {
        self.status &= !BD;
    }

    pub fn write_register(&mut self, index: u8, value: u8, regs: &[u8; 64], _vram: &mut [u8]) {
        match index {
            44 => {
                let waiting = self.waiting_for_cpu();
                self.color = value;
                self.pending_input = true;
                if self.status & CE == 0 || matches!(self.code, 0x0b | 0x0f) {
                    self.status &= !TR;
                }
                if waiting {
                    self.ready_at = self
                        .ready_at
                        .max(self.clock + u64::from(self.phase_delay(self.phase)));
                }
            }
            46 => self.start(value, regs),
            _ => {}
        }
    }

    /// Advances actual command reads/writes by emulated CPU T-states.
    /// Credits never accumulate while a transfer waits for the CPU handshake.
    pub fn advance(&mut self, delta: u32, regs: &[u8; 64], vram: &mut [u8]) {
        self.advance_master(u64::from(delta) * 6, regs, vram);
    }

    pub(super) fn advance_master(&mut self, delta: u64, regs: &[u8; 64], vram: &mut [u8]) {
        let end = self.clock.saturating_add(delta);
        if self.status & CE == 0 {
            self.clock = end;
            return;
        }
        if Layout::decode(regs).is_none() {
            self.aborted = self.aborted.wrapping_add(1);
            self.status &= !(CE | TR);
            self.code = 0;
            self.clock = end;
            return;
        }
        if self.waiting_for_cpu() {
            self.clock = end;
            return;
        }
        while self.status & CE != 0 {
            if self.waiting_for_cpu() {
                break;
            }
            let mut slot = slots::next(self.ready_at, regs);
            if self.cpu_slot == Some(slot) {
                // Preserve a denied request across a stop exactly at the CPU
                // slot. Clearing CPU ownership must not reuse it retroactively.
                self.ready_at = slot + 1;
                slot = slots::next(self.ready_at, regs);
            }
            if slot > end {
                break;
            }
            self.clock = slot;
            let last = self.phase + 1 == self.phase_count();
            if last {
                if self.phase == 0 && matches!(self.code, 0x04 | 0x06 | 0x0a) {
                    self.read_source(vram);
                }
                self.perform_unit(vram);
                self.phase = 0;
                let overhead = self.next_cost.saturating_sub(self.unit_cost());
                self.ready_at = slot + u64::from(self.phase_delay(0) + overhead);
            } else {
                if self.phase == 0 && matches!(self.code, 0x09 | 0x0d | 0x0e) {
                    self.read_source(vram);
                } else {
                    self.destination_byte = self.layout.read_byte(vram, self.dx, self.dy);
                }
                self.phase += 1;
                self.ready_at = slot + u64::from(self.phase_delay(self.phase));
            }
        }
        self.clock = end;
    }

    pub fn read_color(&mut self, _regs: &[u8; 64], _vram: &mut [u8]) -> u8 {
        let color = self.color;
        if self.code == 0x0a && self.status & (CE | TR) == CE | TR {
            self.status &= !TR;
            self.phase = 0;
            self.ready_at = self.clock + u64::from(self.phase_delay(0));
            if self.next_rectangle_unit() {
                self.finish(false);
            }
        }
        color
    }

    /// CPU requests reserve their allocation slot sixteen master clocks ahead.
    pub fn reserve_cpu_vram_access(&mut self, regs: &[u8; 64]) -> u64 {
        *self
            .cpu_slot
            .get_or_insert_with(|| slots::next(self.clock + 16, regs))
    }
    pub(super) fn master_clock(&self) -> u64 {
        self.clock
    }
    pub(super) fn cpu_slot(&self) -> Option<u64> {
        self.cpu_slot
    }
    pub(super) fn finish_cpu_access(&mut self) {
        self.cpu_slot = None;
    }
    pub(super) fn update_cpu_allocation(&mut self, regs: &[u8; 64]) {
        // Only unallocated slots may move when display availability changes.
        if self.cpu_slot.is_some_and(|slot| slot >= self.clock + 16) {
            self.cpu_slot = Some(slots::next(self.clock + 16, regs));
        }
    }
    fn phase_count(&self) -> u8 {
        match self.code {
            0x09 => 3,
            0x05 | 0x07 | 0x08 | 0x0b | 0x0d | 0x0e => 2,
            _ => 1,
        }
    }
    fn phase_delay(&self, phase: u8) -> u32 {
        match (self.code, phase) {
            (0x09, 0) | (0x0d, 0) => 64,
            (0x09, 1) => 32,
            (0x0e, 0) => 40,
            (0x05 | 0x08 | 0x0b, 0) => 72,
            (0x07, 0) => 88,
            (0x05 | 0x07 | 0x08 | 0x09 | 0x0b | 0x0d | 0x0e, _) => 24,
            (0x0c | 0x0f, _) => 48,
            _ => 88,
        }
    }
    fn read_source(&mut self, vram: &[u8]) {
        self.source_byte = if self.arg & 0x10 != 0 {
            255
        } else {
            self.layout.read_byte(vram, self.sx, self.sy)
        };
    }

    fn waiting_for_cpu(&self) -> bool {
        match self.code {
            0x0a => self.status & TR != 0,
            // LMMC may fetch the next destination byte while waiting for the
            // CPU's color latch. Only its write phase depends on that data.
            0x0b => self.phase == 1 && !self.pending_input,
            0x0f => !self.pending_input,
            _ => false,
        }
    }
    fn word(regs: &[u8; 64], low: usize, mask: u16) -> u16 {
        u16::from_le_bytes([regs[low], regs[low + 1]]) & mask
    }
    fn start(&mut self, command: u8, regs: &[u8; 64]) {
        self.issued = self.issued.wrapping_add(1);
        if self.status & CE != 0 {
            self.aborted = self.aborted.wrapping_add(1);
        }
        self.code = command >> 4;
        self.op = command & 15;
        self.status &= BD;
        self.phase = 0;
        let Some(layout) = Layout::decode(regs) else {
            if self.code != 0 {
                self.unsupported = self.unsupported.wrapping_add(1);
            }
            self.code = 0;
            return;
        };
        self.layout = layout;
        if self.code < 4 {
            if self.code != 0 {
                self.unsupported = self.unsupported.wrapping_add(1);
            }
            self.code = 0;
            return;
        }
        self.status |= CE;
        self.arg = regs[45];
        self.sx = Self::word(regs, 32, 511);
        self.sy = Self::word(regs, 34, 1023);
        self.dx = Self::word(regs, 36, 511);
        self.dy = Self::word(regs, 38, 1023);
        self.nx = Self::word(regs, 40, 1023);
        self.ny = Self::word(regs, 42, 1023);
        // R44 is forwarded on each write, including preloaded transfer data.
        // POINT/LMCM also update this live color latch, independently of the
        // write-only register-array mirror retained by the frontend.
        self.start_sx = self.sx;
        self.start_dx = self.dx;
        self.asx = self.sx;
        self.step_x = if self.arg & 4 != 0 { -1 } else { 1 };
        self.step_y = if self.arg & 8 != 0 { -1 } else { 1 };
        self.line_error = self.nx.wrapping_sub(1) >> 1;
        self.line_steps = 0;
        let byte_command = self.code >= 0x0c;
        let unit = if byte_command {
            layout.pixels_per_byte()
        } else {
            1
        };
        self.step_x *= unit as i16;
        let mut width = if byte_command {
            self.nx / unit
        } else {
            self.nx
        };
        let screen_units = layout.width() / unit;
        if width == 0 {
            width = screen_units;
        }
        let source = self.sx / unit;
        let destination = self.dx / unit;
        let reverse = self.arg & 4 != 0;
        let clip = |position: u16| -> u16 {
            if position >= screen_units {
                1
            } else if reverse {
                position + 1
            } else {
                screen_units - position
            }
        };
        width = match self.code {
            0x09 | 0x0d => width.min(clip(source)).min(clip(destination)),
            0x0a => width.min(clip(source)),
            0x0e => {
                self.sx = self.dx;
                self.start_sx = self.dx;
                clip(destination)
            }
            _ => width.min(clip(destination)),
        };
        self.columns = width;
        self.columns_left = width;
        self.rows_left = if self.ny == 0 { 1024 } else { self.ny };
        if self.arg & 8 != 0 {
            let limit = match self.code {
                0x09 | 0x0d | 0x0e => self.sy.min(self.dy),
                0x0a => self.sy,
                _ => self.dy,
            };
            self.rows_left = self.rows_left.min(limit + 1);
        }
        if matches!(self.code, 0x0b | 0x0f) && !self.pending_input {
            self.status |= TR;
        }
        self.next_cost = self.unit_cost();
        self.ready_at = self.clock + u64::from(self.phase_delay(0));
    }
    fn unit_cost(&self) -> u32 {
        match self.code {
            0x04 | 0x06 | 0x0a => 88,
            0x05 | 0x08 | 0x0b => 96,
            0x07 => 112,
            0x09 => 120,
            0x0c | 0x0f => 48,
            0x0d => 88,
            0x0e => 64,
            _ => 8,
        }
    }
    fn finish(&mut self, transfer_ready: bool) {
        if self.status & CE != 0 {
            self.completed = self.completed.wrapping_add(1);
        }
        self.status &= !(CE | TR);
        if transfer_ready {
            self.status |= TR;
        }
        self.code = 0;
        self.phase = 0;
    }
    fn source_pixel(&self, _vram: &[u8]) -> u8 {
        if self.arg & 0x10 != 0 {
            self.layout.mask()
        } else {
            (self.source_byte >> self.layout.shift(self.sx)) & self.layout.mask()
        }
    }
    fn plot(&self, vram: &mut [u8], color: u8) {
        // Stock HB-F1XV has no expansion VRAM: reads float and writes vanish.
        if self.arg & 0x20 == 0 {
            let shift = self.layout.shift(self.dx);
            let mask = self.layout.mask();
            let source = color & mask;
            if self.op & 7 > 4 || self.op & 8 != 0 && source == 0 {
                return;
            }
            let old = (self.destination_byte >> shift) & mask;
            let result = match self.op & 7 {
                0 => source,
                1 => source & old,
                2 => source | old,
                3 => source ^ old,
                4 => !source & mask,
                _ => unreachable!(),
            };
            self.layout.write_byte(
                vram,
                self.dx,
                self.dy,
                (self.destination_byte & !(mask << shift)) | (result << shift),
            );
        }
    }
    fn perform_unit(&mut self, vram: &mut [u8]) {
        self.next_cost = self.unit_cost();
        match self.code {
            0x04 => {
                self.color = self.source_pixel(vram);
                self.finish(false);
            }
            0x05 => {
                self.plot(vram, self.color);
                self.finish(false);
            }
            0x06 => {
                let found = (self.source_pixel(vram) == self.color & self.layout.mask())
                    != (self.arg & 2 != 0);
                self.asx = self.sx;
                if found {
                    self.status |= BD;
                    self.finish(false);
                } else {
                    self.sx = self.sx.wrapping_add_signed(self.step_x);
                    self.asx = self.sx;
                    if self.sx & self.layout.width() != 0 {
                        self.finish(false);
                    }
                }
            }
            0x07 => self.line_unit(vram),
            0x08 => {
                self.plot(vram, self.color);
                if self.next_rectangle_unit() {
                    self.finish(false);
                }
            }
            0x09 => {
                let color = self.source_pixel(vram);
                self.plot(vram, color);
                if self.next_rectangle_unit() {
                    self.finish(false);
                }
            }
            0x0a => {
                self.color = self.source_pixel(vram);
                self.asx = self.sx;
                self.status |= TR;
            }
            0x0b => {
                self.plot(vram, self.color);
                self.pending_input = false;
                if self.next_rectangle_unit() {
                    self.finish(true);
                } else {
                    self.status |= TR;
                }
            }
            0x0c..=0x0f => {
                let color = if matches!(self.code, 0x0d | 0x0e) {
                    if self.arg & 0x10 != 0 {
                        255
                    } else {
                        self.source_byte
                    }
                } else {
                    self.color
                };
                if self.arg & 0x20 == 0 {
                    self.layout.write_byte(vram, self.dx, self.dy, color);
                }
                let input = self.code == 0x0f;
                if input {
                    self.pending_input = false;
                }
                if self.next_rectangle_unit() {
                    self.finish(input);
                } else if input {
                    self.status |= TR;
                }
            }
            _ => self.finish(false),
        }
    }
    /// Advances counters only after a unit has actually reached VRAM or the CPU.
    fn next_rectangle_unit(&mut self) -> bool {
        self.sx = self.sx.wrapping_add_signed(self.step_x);
        self.dx = self.dx.wrapping_add_signed(self.step_x);
        self.asx = self.sx;
        self.columns_left -= 1;
        if self.columns_left != 0 {
            return false;
        }
        self.rows_left -= 1;
        self.sy = self.sy.wrapping_add_signed(self.step_y) & 1023;
        self.dy = self.dy.wrapping_add_signed(self.step_y) & 1023;
        self.sx = self.start_sx;
        self.dx = self.start_dx;
        self.asx = self.sx;
        self.columns_left = self.columns;
        if self.rows_left == 0 {
            return true;
        }
        self.next_cost += match self.code {
            0x0c => 56,
            0x08 | 0x09 | 0x0d => 64,
            _ => 0,
        };
        false
    }
    fn line_unit(&mut self, vram: &mut [u8]) {
        self.plot(vram, self.color);
        if self.line_steps == self.nx {
            self.finish(false);
            return;
        }
        self.line_steps += 1;
        let major_y = self.arg & 1 != 0;
        if major_y {
            self.dy = self.dy.wrapping_add_signed(self.step_y);
        } else {
            self.dx = self.dx.wrapping_add_signed(self.step_x);
        }
        if self.line_error < self.ny {
            self.line_error = self.line_error.wrapping_add(self.nx);
            if major_y {
                self.dx = self.dx.wrapping_add_signed(self.step_x);
            } else {
                self.dy = self.dy.wrapping_add_signed(self.step_y);
            }
            self.next_cost += 32;
        }
        self.line_error = self.line_error.wrapping_sub(self.ny) & 1023;
        if self.dx & self.layout.width() != 0 || self.step_y < 0 && self.dy == 0xffff {
            self.finish(false);
        }
    }
}

#[cfg(test)]
#[path = "command/tests.rs"]
mod tests;

mod state;
