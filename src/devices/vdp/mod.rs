//! V9958 composition and CPU ports. The device owns its components; none retain
//! references to the CPU, to this owner, or to other mutable components.

pub mod capture;
pub mod command;
mod cpu_vram;
pub mod frame;
pub mod mode;
pub mod render;
pub mod sprites;
pub mod timing;
pub mod trace;

use capture::{CaptureAccumulator, EnhancedFrame, LineCapture};
use command::{CommandEngine, CommandSnapshot};
use cpu_vram::{CpuReadResult, CpuVramRequest};
use frame::{Frame, FrameAccumulator};
use mode::{DisplayMode, mode_base};
use render::RenderContext;
use sprites::{SpriteEngine, SpriteLine};
use timing::{BlinkClock, RasterClock};
pub use timing::{CYCLES_PER_FRAME, CYCLES_PER_LINE, LINES_PER_FRAME};
use trace::{Event, GraphicsTrace, GraphicsTraceConfig};

pub const VRAM_BYTES: usize = 131072;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VramRangeError {
    pub offset: usize,
    pub length: usize,
}
impl std::fmt::Display for VramRangeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "VRAM range offset={} length={} exceeds {VRAM_BYTES} bytes",
            self.offset, self.length
        )
    }
}
impl std::error::Error for VramRangeError {}

pub struct Vdp {
    vram: Box<[u8; VRAM_BYTES]>,
    registers: [u8; 64],
    palette: [u16; 16],
    pointer: u16,
    data_buffer: u8,
    pending_cpu: Option<CpuVramRequest>,
    pending_read: Option<CpuReadResult>,
    data_latch: u8,
    control_latch: bool,
    palette_latch: bool,
    vertical_irq: bool,
    horizontal_irq: bool,
    /// Mode, BL and SPD sampled in left erase, before this line's pixels.
    /// CPU register readback and immediate palette/table updates stay separate.
    line_mode: [u8; 3],
    scanline: Option<ScannedLine>,
    clock: RasterClock,
    blink: BlinkClock,
    commands: CommandEngine,
    sprites: SpriteEngine,
    frame: FrameAccumulator,
    trace: Option<GraphicsTrace>,
    /// V9988 presentation capture; never guest-visible or saved.
    capture: Option<CaptureAccumulator>,
}
#[derive(Default)]
struct ScannedLine {
    line: u16,
    width: usize,
    pixels: Vec<[u8; 3]>,
    scanned: usize,
    display_lines: usize,
    interlaced: bool,
}
impl Default for Vdp {
    fn default() -> Self {
        let mut registers = [0; 64];
        registers[21] = 0x3b;
        registers[22] = 5;
        Self {
            vram: Box::new([0; VRAM_BYTES]),
            registers,
            palette: [
                0x000, 0x000, 0x611, 0x733, 0x117, 0x327, 0x151, 0x627, 0x171, 0x373, 0x661, 0x664,
                0x411, 0x265, 0x555, 0x777,
            ],
            pointer: 0,
            data_buffer: 0,
            pending_cpu: None,
            pending_read: None,
            data_latch: 0,
            control_latch: false,
            palette_latch: false,
            vertical_irq: false,
            horizontal_irq: false,
            line_mode: [0; 3],
            scanline: None,
            clock: RasterClock::default(),
            blink: BlinkClock::default(),
            commands: CommandEngine::default(),
            sprites: SpriteEngine::default(),
            frame: FrameAccumulator::default(),
            trace: None,
            capture: None,
        }
    }
}
impl Vdp {
    pub fn vram(&self) -> &[u8] {
        self.vram.as_slice()
    }
    pub fn registers(&self) -> &[u8; 64] {
        &self.registers
    }
    pub fn palette(&self) -> &[u16; 16] {
        &self.palette
    }
    pub fn cycles(&self) -> u64 {
        self.clock.cycles
    }
    pub fn frames(&self) -> u64 {
        self.clock.frames
    }
    pub fn display_mode(&self) -> DisplayMode {
        DisplayMode::decode(&self.registers)
    }
    pub fn display_lines(&self) -> usize {
        timing::display_lines(&self.registers)
    }
    pub fn command_snapshot(&self) -> CommandSnapshot {
        self.commands.snapshot()
    }
    pub fn commands_issued(&self) -> u64 {
        self.commands.commands_issued()
    }
    pub fn commands_completed(&self) -> u64 {
        self.commands.commands_completed()
    }
    pub fn unsupported_command_count(&self) -> u64 {
        self.commands.unsupported_commands()
    }
    pub fn completed_frame(&self) -> Option<&Frame> {
        self.frame.completed()
    }
    pub fn set_graphics_trace(&mut self, config: Option<GraphicsTraceConfig>) {
        self.trace = config.map(GraphicsTrace::new);
    }
    pub fn graphics_trace(&self) -> Option<&GraphicsTrace> {
        self.trace.as_ref()
    }
    /// Turn V9988 per-line tile/sprite capture on or off. Presentation only:
    /// no register, status, timing or pixel changes either way.
    pub fn set_enhanced_capture(&mut self, enabled: bool) {
        if enabled != self.capture.is_some() {
            self.capture = enabled.then(CaptureAccumulator::default);
        }
    }
    pub fn enhanced_capture(&self) -> bool {
        self.capture.is_some()
    }
    /// The most recently sealed captured field, when capture is enabled.
    pub fn enhanced_frame(&self) -> Option<&std::sync::Arc<EnhancedFrame>> {
        self.capture.as_ref()?.completed()
    }
    fn record(&mut self, event: Event) {
        if let Some(trace) = &mut self.trace {
            trace.record(self.clock.cycles, event);
        }
    }
    pub fn debug_load_vram(&mut self, offset: usize, bytes: &[u8]) -> Result<(), VramRangeError> {
        let end = offset
            .checked_add(bytes.len())
            .filter(|&end| end <= VRAM_BYTES)
            .ok_or(VramRangeError {
                offset,
                length: bytes.len(),
            })?;
        self.flush_scanned_pixels();
        self.vram[offset..end].copy_from_slice(bytes);
        Ok(())
    }
    pub fn irq(&self) -> bool {
        self.registers[1] & 0x20 != 0 && self.vertical_irq
            || self.registers[0] & 0x10 != 0 && self.horizontal_irq
    }
    fn command_transition(&mut self, previous: u8) {
        if self.commands.status_bits() != previous {
            self.record(Event::CommandStatus {
                status: self.commands.status_bits(),
                color: self.commands.color(),
                border_x: self.commands.border_x(),
            });
        }
    }
    fn display_registers(&self) -> [u8; 64] {
        let mut registers = self.registers;
        registers[0] = (registers[0] & !0x0e) | (self.line_mode[0] & 0x0e);
        registers[1] = (registers[1] & !0x58) | (self.line_mode[1] & 0x58);
        registers[8] = (registers[8] & !2) | (self.line_mode[2] & 2);
        registers
    }
    /// Preserve pixels already passed before an immediate table, scroll,
    /// palette or CPU VRAM change. Unscanned pixels use the later state.
    /// This samples CPU instruction boundaries, not the VRAM fetch pipeline.
    fn flush_scanned_pixels(&mut self) {
        self.render_scanned_pixels(false);
    }
    fn render_scanned_pixels(&mut self, latch_sprites: bool) {
        self.render_scanned_pixels_at(latch_sprites, self.clock.line_cycle() * 6);
    }
    fn render_scanned_pixels_at(&mut self, latch_sprites: bool, master_phase: u32) {
        let Some(scanline) = &self.scanline else {
            return;
        };
        let registers = self.display_registers();
        let width = scanline.width;
        let elapsed = master_phase
            .saturating_sub(timing::ACTIVE_START_MASTER)
            .min(1024);
        let end = elapsed as usize * width / 1024;
        if end <= scanline.scanned && !latch_sprites {
            return;
        }
        let line = scanline.line;
        let context = RenderContext {
            registers: &registers,
            palette: &self.palette,
            vram: self.vram.as_slice(),
            field: self.clock.field,
            blink_on: self.blink.on,
        };
        let mut pixels = render::render_line(&context, usize::from(line));
        let old_status = self.sprites.status();
        let sprites = if latch_sprites {
            self.sprites
                .evaluate_line(&registers, self.vram.as_slice(), line)
        } else {
            SpriteEngine::render_line(&registers, self.vram.as_slice(), line)
        };
        composite_sprites(&context, &sprites, &mut pixels);
        let Some(scanline) = self.scanline.as_mut() else {
            return;
        };
        scanline.pixels.resize(width, [0; 3]);
        for x in scanline.scanned..end {
            scanline.pixels[x] = pixels[x * pixels.len() / width];
        }
        scanline.scanned = end;
        if self.sprites.status() != old_status {
            self.record(Event::SpriteStatus {
                status: self.sprites.status(),
                collision_x: self.sprites.collision_x(),
                collision_y: self.sprites.collision_y(),
            });
        }
    }
    fn finish_scanline(&mut self) {
        self.render_scanned_pixels(true);
        let Some(scanline) = self.scanline.take() else {
            return;
        };
        if self.capture.is_some() {
            let capture = self.capture_line(&scanline);
            if let Some(accumulator) = &mut self.capture {
                accumulator.record(capture);
            }
        }
        self.frame.record(
            usize::from(scanline.line),
            self.clock.field,
            scanline.interlaced,
            scanline.pixels,
            scanline.display_lines,
        );
    }
    /// Split elapsed CPU time at the display latch, active end and line end.
    /// Mode/BL/SPD latch in left erase; immediate changes preserve past pixels.
    /// Host CPU accesses still occur at instruction boundaries, not bus pins.
    pub fn advance(&mut self, mut delta: u32) {
        while delta != 0 {
            let phase = self.clock.line_cycle();
            let boundary = if phase < timing::DISPLAY_LATCH_CYCLE {
                timing::DISPLAY_LATCH_CYCLE
            } else if phase < timing::ACTIVE_END_CYCLE {
                timing::ACTIVE_END_CYCLE
            } else {
                CYCLES_PER_LINE as u32
            };
            let chunk = delta.min(boundary - phase);
            let reached = chunk == boundary - phase;
            let at_end = reached && boundary == CYCLES_PER_LINE as u32;
            let line = self.clock.display_line(&self.registers);
            let previous = self.commands.status_bits();
            let mut command_registers = self.registers;
            command_registers[1] = (command_registers[1] & !0x40) | (self.line_mode[1] & 0x40);
            command_registers[8] = (command_registers[8] & !2) | (self.line_mode[2] & 2);
            if line.is_none() {
                command_registers[1] &= !0x40;
            }
            self.advance_command_bus(chunk, &command_registers);
            let field = self.clock.field;
            let frame_end = self.clock.advance(chunk, &self.registers);
            self.command_transition(previous);
            if reached && boundary == timing::DISPLAY_LATCH_CYCLE {
                self.line_mode = [self.registers[0], self.registers[1], self.registers[8]];
                self.scanline = line.map(|line| ScannedLine {
                    line,
                    width: mode::display_width(&self.display_registers()),
                    pixels: Vec::new(),
                    scanned: 0,
                    display_lines: self.display_lines(),
                    interlaced: self.registers[9] & 8 != 0,
                });
            }
            if reached && boundary == timing::ACTIVE_END_CYCLE {
                self.finish_scanline();
            }
            if at_end {
                if let Some(line) = line {
                    self.record(Event::Scanline { line });
                    if usize::from(line) + 1 == self.display_lines() {
                        self.vertical_irq = true;
                    }
                }
                // FH comparison retains its existing line-level schedule.
                // The left-erase display latch is a separate event.
                let target = u16::from(self.registers[19].wrapping_sub(self.registers[23])) + 1;
                let matched = self.clock.interrupt_line(&self.registers) == target;
                self.horizontal_irq =
                    self.horizontal_irq && self.registers[0] & 0x10 != 0 || matched;
            }
            if frame_end {
                let context = RenderContext {
                    registers: &self.registers,
                    palette: &self.palette,
                    vram: self.vram.as_slice(),
                    field,
                    blink_on: self.blink.on,
                };
                let backdrop = render::backdrop_rgb(&context, 0);
                self.frame.seal(self.clock.frames, field, backdrop);
                let interlaced = self.registers[9] & 8 != 0;
                let display_lines = self.display_lines();
                if let Some(capture) = &mut self.capture {
                    capture.seal(self.clock.frames, interlaced, display_lines);
                }
                self.blink.frame(self.registers[13]);
                self.record(Event::Frame {
                    number: self.clock.frames,
                    field,
                });
            }
            delta -= chunk;
        }
    }
    fn capture_line(&self, scanline: &ScannedLine) -> LineCapture {
        let registers = self.display_registers();
        let context = RenderContext {
            registers: &registers,
            palette: &self.palette,
            vram: self.vram.as_slice(),
            field: self.clock.field,
            blink_on: self.blink.on,
        };
        let line = usize::from(scanline.line);
        let background = render::render_line(&context, line);
        let (sprites, owner) = sprites::capture_line(&context, scanline.line);
        let scale = (scanline.width / 256).max(1);
        LineCapture {
            line: scanline.line,
            width: scanline.width as u16,
            native: scanline.pixels.clone(),
            background: (0..scanline.width)
                .map(|x| background[x * background.len() / scanline.width])
                .collect(),
            backdrop: render::backdrop_rgb(&context, 1),
            tiles: render::tile_refs(&context, line),
            sprites,
            owner,
            sprite_shift: -timing::signed_nibble(registers[18]) * scale as i16,
            sprite_scale: scale as u8,
            masked: registers[25] & 2 != 0,
        }
    }
    pub fn text_columns(&self) -> Option<usize> {
        match self.display_mode() {
            DisplayMode::Text1 => Some(40),
            DisplayMode::Text2 => Some(80),
            DisplayMode::Graphic1 | DisplayMode::Graphic2 | DisplayMode::Graphic3 => Some(32),
            _ => None,
        }
    }
    pub fn name_table_address(&self) -> usize {
        let mask = if self.display_mode() == DisplayMode::Text2 {
            0x7c
        } else {
            0x7f
        };
        usize::from(self.registers[2] & mask) << 10
    }
    /// Decode actual name-table bytes; bitmap pixels never fabricate text.
    pub fn text_screen(&self) -> String {
        let Some(columns) = self.text_columns() else {
            return String::new();
        };
        let mut output = String::new();
        let base = self.name_table_address();
        for row in 0..self.display_lines() / 8 {
            let line: String = (0..columns)
                .map(|column| {
                    let code = self.vram[(base + row * columns + column) & 0x1ffff];
                    if (32..=126).contains(&code) {
                        char::from(code)
                    } else {
                        ' '
                    }
                })
                .collect();
            output.push_str(line.trim_end());
            output.push('\n');
        }
        output
    }
    /// Side-effect-free frozen-state inspection, including sprites and woven
    /// interlace. Live presentation should use the completed beam-ordered frame.
    pub fn render_rgb(&self) -> (usize, usize, Vec<u8>) {
        let interlaced = self.registers[9] & 8 != 0;
        let height = self.display_lines() * if interlaced { 2 } else { 1 };
        let width = mode::display_width(&self.registers);
        let mut rgb = Vec::with_capacity(width * height * 3);
        for output_line in 0..height {
            let line = if interlaced {
                output_line / 2
            } else {
                output_line
            };
            let context = RenderContext {
                registers: &self.registers,
                palette: &self.palette,
                vram: self.vram.as_slice(),
                field: if interlaced {
                    output_line & 1 != 0
                } else {
                    self.clock.field
                },
                blink_on: self.blink.on,
            };
            let mut pixels = render::render_line(&context, line);
            let sprites =
                SpriteEngine::render_line(&self.registers, self.vram.as_slice(), line as u16);
            composite_sprites(&context, &sprites, &mut pixels);
            for pixel in pixels {
                rgb.extend_from_slice(&pixel);
            }
        }
        (width, height, rgb)
    }
    fn planar(&self) -> bool {
        mode_base(&self.registers) & 0x14 == 0x14
    }
    fn extended_mode(&self) -> bool {
        mode_base(&self.registers) & 0x18 != 0
    }
    fn address(&self) -> usize {
        let address =
            ((usize::from(self.registers[14] & 7) << 14) | usize::from(self.pointer)) & 0x1ffff;
        if self.planar() {
            (address >> 1) | ((address & 1) << 16)
        } else {
            address
        }
    }
    fn advance_pointer(&mut self) {
        self.pointer = (self.pointer + 1) & 0x3fff;
        if self.pointer == 0 && self.extended_mode() {
            self.registers[14] = self.registers[14].wrapping_add(1) & 7;
        }
    }
    fn read_data(&mut self) -> u8 {
        let value = self.data_buffer;
        self.queue_cpu_vram(false, 0);
        self.advance_pointer();
        value
    }
    pub fn read(&mut self, port: u8) -> u8 {
        self.control_latch = false;
        match port & 3 {
            0 => self.read_data(),
            1 => self.read_status(self.registers[15] & 15),
            _ => 255,
        }
    }
    pub fn write(&mut self, port: u8, value: u8) {
        match port & 3 {
            0 => {
                self.queue_cpu_vram(true, value);
                self.data_buffer = value;
                self.advance_pointer();
                self.control_latch = false;
            }
            1 => {
                if std::mem::take(&mut self.control_latch) {
                    let low = self.data_latch;
                    if value & 128 != 0 {
                        self.write_register(value & 63, low);
                    } else {
                        self.pointer = ((u16::from(value) << 8) | u16::from(low)) & 0x3fff;
                        if value & 64 == 0 {
                            self.read_data();
                        }
                    }
                } else {
                    self.data_latch = value;
                    self.control_latch = true;
                }
            }
            2 => {
                if std::mem::take(&mut self.palette_latch) {
                    let first = self.data_latch;
                    let index = self.registers[16] & 15;
                    let color = ((u16::from(value) << 8) | u16::from(first)) & 0x777;
                    self.flush_scanned_pixels();
                    self.palette[usize::from(index)] = color;
                    self.registers[16] = index.wrapping_add(1) & 15;
                    self.record(Event::Palette { index, color });
                } else {
                    self.data_latch = value;
                    self.palette_latch = true;
                }
            }
            _ => {
                self.data_latch = value;
                let pointer = self.registers[17];
                if pointer & 63 != 17 {
                    self.write_register(pointer & 63, value);
                }
                if pointer & 128 == 0 {
                    self.registers[17] = pointer.wrapping_add(1) & 63;
                }
            }
        }
    }
    pub fn write_register(&mut self, register: u8, value: u8) {
        let register = register & 63;
        if !matches!(register,0..=23|25..=27|32..=46) {
            return;
        }
        let value = value
            & match register {
                0 => 0x7e,
                1 => 0x7b,
                2 => 0x7f,
                4 | 6 | 26 => 0x3f,
                8 => 0xfb,
                9 | 17 => 0xbf,
                10 | 14 | 27 => 7,
                11 | 35 | 39 | 41 | 43 => 3,
                15 | 16 => 15,
                25 => 0x7f,
                33 | 37 => 1,
                _ => 255,
            };
        let old = self.registers[usize::from(register)];
        if old != value && matches!(register, 0..=13 | 18 | 23 | 25..=27)
            || matches!(register, 44 | 46)
        {
            self.flush_scanned_pixels();
        }
        self.registers[usize::from(register)] = value;
        self.record(Event::Register {
            register,
            old,
            value,
        });
        match register {
            13 => self.blink.configure(value),
            16 => self.palette_latch = false,
            32..=46 => {
                if register == 46 {
                    let mut parameters = [0; 15];
                    parameters.copy_from_slice(&self.registers[32..47]);
                    self.record(Event::Command {
                        code: value,
                        parameters,
                    });
                }
                let previous = self.commands.status_bits();
                self.commands.write_register(
                    register,
                    value,
                    &self.registers,
                    self.vram.as_mut_slice(),
                );
                self.command_transition(previous);
            }
            _ => {}
        }
    }
    pub fn status(&self, register: u8) -> u8 {
        match register {
            0 => (if self.vertical_irq { 128 } else { 0 }) | self.sprites.status(),
            1 => 4 | u8::from(self.horizontal_irq),
            2 => {
                0x0c | self.commands.status_bits()
                    | if self.clock.field { 2 } else { 0 }
                    | if self.clock.display_line(&self.registers).is_none() {
                        0x40
                    } else {
                        0
                    }
                    | if self.clock.horizontal_blank(&self.registers) {
                        0x20
                    } else {
                        0
                    }
            }
            3 => self.sprites.collision_x() as u8,
            4 => 0xfe | ((self.sprites.collision_x() >> 8) as u8 & 1),
            5 => self.sprites.collision_y() as u8,
            6 => 0xfc | ((self.sprites.collision_y() >> 8) as u8 & 3),
            7 => self.commands.color(),
            8 => self.commands.border_x() as u8,
            9 => 0xfe | ((self.commands.border_x() >> 8) as u8 & 1),
            _ => 255,
        }
    }
    fn read_status(&mut self, register: u8) -> u8 {
        let result = if register == 7 {
            let previous = self.commands.status_bits();
            let color = self
                .commands
                .read_color(&self.registers, self.vram.as_mut_slice());
            self.command_transition(previous);
            color
        } else {
            self.status(register)
        };
        match register {
            0 => {
                self.vertical_irq = false;
                self.sprites.read_status();
            }
            1 => self.horizontal_irq = false,
            5 => self.sprites.clear_collision_coordinates(),
            9 => self.commands.clear_border_detect(),
            _ => {}
        }
        self.record(Event::StatusRead {
            register,
            value: result,
        });
        result
    }
}

fn composite_sprites(context: &RenderContext<'_>, sprites: &SpriteLine, pixels: &mut [[u8; 3]]) {
    let scale = pixels.len() / 256;
    let shift = -timing::signed_nibble(context.registers[18]) * scale as i16;
    for (x, color) in sprites.pixels.iter().enumerate() {
        if let Some(color) = color {
            for subpixel in 0..scale {
                let target = (x * scale + subpixel) as i16 + shift;
                if let Some(pixel) = usize::try_from(target).ok().and_then(|x| pixels.get_mut(x)) {
                    *pixel = render::sprite_pixel_rgb(context, *color, subpixel);
                }
            }
        }
    }
    if context.registers[25] & 2 != 0 {
        for (x, pixel) in pixels.iter_mut().enumerate().take(8 * scale) {
            *pixel = render::backdrop_rgb(context, x);
        }
    }
}

#[cfg(test)]
mod tests;

mod state;
