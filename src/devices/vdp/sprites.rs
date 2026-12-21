//! V9958 sprite selection, color composition and collision status.
//!
//! One evaluated scanline supplies both displayed pixels and CPU-visible
//! collision/overflow state. Call `evaluate_line` once per newly scanned active
//! line, in raster order. `render_line` is a side-effect-free snapshot helper.
//! The caller owns beam scheduling, fields and final RGB palette conversion.
//!
//! Hardware grounding: Yamaha/ASCII V9938 Technical Data Book, sprite chapters
//! pp. 87-98; V9958 retains those sprite functions. In particular p.98 "TP and
//! Sprites" makes COLOR CODE zero visible/collision-eligible with R8.TP=1.
//! A zero PATTERN BIT remains transparent in both TP states. These are distinct:
//! https://map.grauw.nl/resources/video/yamaha_v9938.pdf#page=109
//! https://manuals.plus/m/9a2cd04c658e6be4100ce95edce667cb1f5253529704e563942476793b662f62.pdf#page=109
//! This corrects the contradictory color-zero sentence in the local fact sheet.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpriteLine {
    /// Logical sprite space stays 256 pixels wide in every screen mode.
    /// Some(0) is an opaque color-zero dot; None leaves the background visible.
    /// GRAPHIC5 output splits each nibble into two 2-bit colors; GRAPHIC6
    /// doubles each pixel. Those conversions belong to the RGB renderer.
    pub pixels: [Option<u8>; 256],
}
impl Default for SpriteLine {
    fn default() -> Self {
        Self {
            pixels: [None; 256],
        }
    }
}

#[derive(Default)]
pub struct SpriteEngine {
    status: u8,
    collision_x: u16,
    collision_y: u16,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SpriteMode {
    One,
    Two,
}
impl SpriteMode {
    fn decode(regs: &[u8; 64]) -> Option<Self> {
        let base = ((regs[0] & 14) << 1) | ((regs[1] & 8) >> 2) | ((regs[1] & 16) >> 4);
        match base {
            0 | 2 | 4 => Some(Self::One),
            8 | 12 | 16 | 20 | 28 => Some(Self::Two),
            // Text and undocumented combinations have no sprite plane.
            _ => None,
        }
    }
    fn limit(self) -> usize {
        if self == Self::One { 4 } else { 8 }
    }
    fn terminator(self) -> u8 {
        if self == Self::One { 208 } else { 216 }
    }
}

/// One already-selected sprite, after size, magnification and early clock.
#[derive(Clone, Copy, Default)]
struct Layer {
    pattern: u32,
    x: i16,
    attributes: u8,
}
impl Layer {
    fn color(self) -> u8 {
        self.attributes & 15
    }
    fn color_combine(self) -> bool {
        self.attributes & 0x40 != 0
    }
    fn has_dot(self, x: usize) -> bool {
        let relative = x as i16 - self.x;
        (0..32).contains(&relative) && self.pattern & (0x8000_0000 >> relative as u32) != 0
    }
}

/// Logical-to-physical mapping of the two 64 KiB VRAM banks in GRAPHIC6/7.
fn read(vram: &[u8], address: usize, planar: bool) -> u8 {
    let address = address & 0x1ffff;
    let physical = if planar {
        (address >> 1) | ((address & 1) << 16)
    } else {
        address
    };
    vram.get(physical).copied().unwrap_or(0xff)
}

/// In mode 2, R5's bottom three bits are address AND masks, not a base offset.
fn attribute_address(regs: &[u8; 64], index: usize) -> usize {
    let mask = (usize::from(regs[11] & 3) << 15) | (usize::from(regs[5]) << 7) | 127;
    mask & (!0x3ff | index)
}

impl SpriteEngine {
    pub fn status(&self) -> u8 {
        self.status
    }
    /// Reading S0 acknowledges collision and overflow but keeps its index bits.
    pub fn read_status(&mut self) -> u8 {
        let value = self.status;
        self.status &= 31;
        value
    }
    pub fn collision_x(&self) -> u16 {
        self.collision_x
    }
    pub fn collision_y(&self) -> u16 {
        self.collision_y
    }
    /// The separate S5 acknowledgement clears coordinates, not S0's C flag.
    pub fn clear_collision_coordinates(&mut self) {
        self.collision_x = 0;
        self.collision_y = 0;
    }
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn render_line(regs: &[u8; 64], vram: &[u8], line: u16) -> SpriteLine {
        Self::default().evaluate_line(regs, vram, line)
    }

    pub fn evaluate_line(&mut self, regs: &[u8; 64], vram: &[u8], line: u16) -> SpriteLine {
        let mut output = SpriteLine::default();
        let Some(mode) = SpriteMode::decode(regs) else {
            return output;
        };
        let height = if regs[9] & 128 == 0 { 192 } else { 212 };
        // The Y coordinate names the row before the sprite's top edge. The
        // 8-bit arithmetic below therefore places Y=255 on display line zero.
        // Primary manual p.86 explicitly labels the sprite upper edge Y=255;
        // a blanket first-line exclusion would wrongly discard wrapped sprites.
        if line >= height || regs[1] & 64 == 0 || regs[8] & 2 != 0 {
            return output;
        }

        let planar = mode == SpriteMode::Two && regs[0] & 10 == 10;
        let size = if regs[1] & 2 == 0 { 8usize } else { 16 };
        let scale = if regs[1] & 1 == 0 { 1usize } else { 2 };
        let attribute_base = (usize::from(regs[11] & 3) << 15) | (usize::from(regs[5]) << 7);
        let pattern_base = usize::from(regs[6] & 63) << 11;
        let mut selected = [Layer::default(); 8];
        let mut count = 0;
        let mut end_index = 31;

        for sprite in 0..32usize {
            let entry = |offset| {
                if mode == SpriteMode::Two {
                    attribute_address(regs, 512 + sprite * 4 + offset)
                } else {
                    attribute_base + sprite * 4 + offset
                }
            };
            let y = read(vram, entry(0), planar);
            if y == mode.terminator() {
                end_index = sprite as u8;
                break;
            }
            let row = (line as u8)
                .wrapping_sub(1)
                .wrapping_add(regs[23])
                .wrapping_sub(y) as usize;
            if row >= size * scale {
                continue;
            }
            // Even transparent, empty-pattern, IC/CC and horizontally clipped
            // sprites consume a line slot. Later sprites do not draw/collide.
            if count == mode.limit() {
                if self.status & 0x40 == 0 {
                    self.status = (self.status & 0x20) | 0x40 | sprite as u8;
                }
                break;
            }
            let pattern_row = row / scale;
            let attributes = if mode == SpriteMode::Two {
                read(
                    vram,
                    attribute_address(regs, sprite * 16 + pattern_row),
                    planar,
                )
            } else {
                read(vram, entry(3), false)
            };
            let number = read(vram, entry(2), planar) & if size == 16 { 0xfc } else { 255 };
            let mut pattern = 0;
            for column in 0..size {
                let byte = read(
                    vram,
                    pattern_base + usize::from(number) * 8 + pattern_row + (column / 8) * 16,
                    planar,
                );
                if byte & (0x80 >> (column & 7)) != 0 {
                    for doubled in 0..scale {
                        pattern |= 0x8000_0000 >> (column * scale + doubled);
                    }
                }
            }
            let x = i16::from(read(vram, entry(1), planar))
                - if attributes & 128 != 0 { 32 } else { 0 };
            selected[count] = Layer {
                pattern,
                x,
                attributes,
            };
            count += 1;
        }
        if self.status & 0x40 == 0 {
            self.status = (self.status & 0x20) | end_index;
        }
        let selected = &selected[..count];
        let zero_is_opaque = regs[8] & 0x20 != 0;

        // Collision uses the selected raw pattern dots, independent of visual
        // priority and left-edge display masking. Capture the leftmost overlap
        // on the first colliding line, until S0 acknowledges the C latch.
        if self.status & 0x20 == 0 {
            let mut occupied = [false; 256];
            let mut collision = None;
            for layer in selected {
                if layer.color() == 0 && !zero_is_opaque {
                    continue;
                }
                if mode == SpriteMode::Two && layer.attributes & 0x60 != 0 {
                    continue;
                }
                for (x, occupied) in occupied.iter_mut().enumerate() {
                    if layer.has_dot(x) {
                        if *occupied {
                            collision =
                                Some(collision.map_or(x, |previous: usize| previous.min(x)));
                        }
                        *occupied = true;
                    }
                }
            }
            if let Some(x) = collision {
                self.status |= 0x20;
                self.collision_x = x as u16 + 12;
                self.collision_y = line + 8;
            }
        }

        let first = if mode == SpriteMode::One {
            0
        } else {
            selected
                .iter()
                .position(|layer| !layer.color_combine())
                .unwrap_or(count)
        };
        // Ascending index priority: resolve the first opaque dot at each x.
        // Following contiguous CC layers contribute bitwise-OR color on their
        // overlapping dots; CC dots outside the base silhouette still display.
        for (x, pixel) in output.pixels.iter_mut().enumerate() {
            for (index, layer) in selected.iter().enumerate().skip(first) {
                if !layer.has_dot(x) || (layer.color() == 0 && !zero_is_opaque) {
                    continue;
                }
                let mut color = layer.color();
                if mode == SpriteMode::Two {
                    for combination in &selected[index + 1..] {
                        if !combination.color_combine() {
                            break;
                        }
                        if combination.has_dot(x) {
                            color |= combination.color();
                        }
                    }
                }
                *pixel = Some(color);
                break;
            }
        }
        // R25.MSK is a final display-plane mask. The owner applies it after
        // R18 adjustment and sprite/background composition; masking this raw
        // sprite-coordinate plane too would incorrectly delete shifted dots.
        output
    }
}

/// One selected sprite with the identity data the V9988 capture needs.
#[derive(Clone, Copy)]
struct Captured {
    layer: Layer,
    index: u8,
    y: u8,
    row: u8,
    row_sub: u8,
    pattern_key: u64,
    exact_key: u64,
}

/// V9988 capture for one line: displayed sprites (CC groups merged into their
/// base) in priority order, plus the sprite-plane owner of every dot. Uses the
/// same selection, limit and color rules as `evaluate_line` but never touches
/// status, collision or any other guest-visible state.
pub fn capture_line(
    ctx: &super::render::RenderContext<'_>,
    line: u16,
) -> (Vec<super::capture::SpriteRef>, Vec<u8>) {
    use super::capture::{Fnv64, NO_OWNER, SpriteRef};
    let regs = ctx.registers;
    let vram = ctx.vram;
    let mut owner = vec![NO_OWNER; 256];
    let Some(mode) = SpriteMode::decode(regs) else {
        return (Vec::new(), owner);
    };
    let height = if regs[9] & 128 == 0 { 192 } else { 212 };
    if line >= height || regs[1] & 64 == 0 || regs[8] & 2 != 0 {
        return (Vec::new(), owner);
    }
    let planar = mode == SpriteMode::Two && regs[0] & 10 == 10;
    let size = if regs[1] & 2 == 0 { 8usize } else { 16 };
    let scale = if regs[1] & 1 == 0 { 1usize } else { 2 };
    let attribute_base = (usize::from(regs[11] & 3) << 15) | (usize::from(regs[5]) << 7);
    let pattern_base = usize::from(regs[6] & 63) << 11;
    let zero_is_opaque = regs[8] & 0x20 != 0;
    let mut selected: Vec<Captured> = Vec::with_capacity(8);
    for sprite in 0..32usize {
        let entry = |offset| {
            if mode == SpriteMode::Two {
                attribute_address(regs, 512 + sprite * 4 + offset)
            } else {
                attribute_base + sprite * 4 + offset
            }
        };
        let y = read(vram, entry(0), planar);
        if y == mode.terminator() {
            break;
        }
        let row = (line as u8)
            .wrapping_sub(1)
            .wrapping_add(regs[23])
            .wrapping_sub(y) as usize;
        if row >= size * scale {
            continue;
        }
        if selected.len() == mode.limit() {
            break;
        }
        let pattern_row = row / scale;
        let number = read(vram, entry(2), planar) & if size == 16 { 0xfc } else { 255 };
        let attribute_of = |pattern_row: usize| {
            if mode == SpriteMode::Two {
                read(
                    vram,
                    attribute_address(regs, sprite * 16 + pattern_row),
                    planar,
                )
            } else {
                read(vram, entry(3), false)
            }
        };
        let attributes = attribute_of(pattern_row);
        let mut pattern = 0;
        for column in 0..size {
            let byte = read(
                vram,
                pattern_base + usize::from(number) * 8 + pattern_row + (column / 8) * 16,
                planar,
            );
            if byte & (0x80 >> (column & 7)) != 0 {
                for doubled in 0..scale {
                    pattern |= 0x8000_0000 >> (column * scale + doubled);
                }
            }
        }
        // Identity covers every row of the sprite, not just this line.
        let mut hash = Fnv64::default();
        hash.byte(if mode == SpriteMode::Two { 0x82 } else { 0x81 });
        hash.byte(size as u8);
        hash.byte(scale as u8);
        let mut colors = [0u8; 16];
        for (row, color) in colors.iter_mut().enumerate().take(size) {
            for half in 0..size / 8 {
                hash.byte(read(
                    vram,
                    pattern_base + usize::from(number) * 8 + row + half * 16,
                    planar,
                ));
            }
            // EC moves a sprite; it does not change its appearance.
            *color = attribute_of(row) & 0x7f;
            hash.byte(*color);
        }
        let pattern_key = hash.finish();
        for &color in &colors[..size] {
            hash.bytes(&if color & 15 == 0 && !zero_is_opaque {
                [0, 0, 0]
            } else {
                super::render::sprite_color_rgb(ctx, color & 15)
            });
        }
        let x =
            i16::from(read(vram, entry(1), planar)) - if attributes & 128 != 0 { 32 } else { 0 };
        selected.push(Captured {
            layer: Layer {
                pattern,
                x,
                attributes,
            },
            index: sprite as u8,
            y,
            row: pattern_row as u8,
            row_sub: (row % scale) as u8,
            pattern_key,
            exact_key: hash.finish(),
        });
    }
    let first = if mode == SpriteMode::One {
        0
    } else {
        selected
            .iter()
            .position(|sprite| !sprite.layer.color_combine())
            .unwrap_or(selected.len())
    };
    // Merge each base sprite with its following contiguous CC sprites.
    let mut refs = Vec::new();
    let mut group_of = [NO_OWNER; 8];
    let mut index = first;
    while index < selected.len() {
        let base = selected[index];
        let mut pattern = Fnv64::default();
        let mut exact = Fnv64::default();
        pattern.u64(base.pattern_key);
        exact.u64(base.exact_key);
        let mut end = index + 1;
        while mode == SpriteMode::Two && end < selected.len() && selected[end].layer.color_combine()
        {
            let member = selected[end];
            for hash in [&mut pattern, &mut exact] {
                hash.bytes(&(member.layer.x - base.layer.x).to_le_bytes());
                hash.byte(member.y.wrapping_sub(base.y));
            }
            pattern.u64(member.pattern_key);
            exact.u64(member.exact_key);
            end += 1;
        }
        for slot in group_of.iter_mut().take(end).skip(index) {
            *slot = refs.len() as u8;
        }
        let combined = end - index - 1;
        refs.push(SpriteRef {
            x: base.layer.x,
            row: base.row,
            row_sub: base.row_sub,
            size: size as u8,
            magnified: scale == 2,
            index: base.index,
            combined: combined as u8,
            pattern_key: if combined == 0 {
                base.pattern_key
            } else {
                pattern.finish()
            },
            exact_key: if combined == 0 {
                base.exact_key
            } else {
                exact.finish()
            },
        });
        index = end;
    }
    for (x, owner) in owner.iter_mut().enumerate() {
        for (index, sprite) in selected.iter().enumerate().skip(first) {
            if sprite.layer.has_dot(x) && (sprite.layer.color() != 0 || zero_is_opaque) {
                *owner = group_of[index];
                break;
            }
        }
    }
    (refs, owner)
}

#[cfg(test)]
mod tests {
    use super::*;
    const PATTERNS: usize = 0x2000;
    fn fixture(mode2: bool) -> ([u8; 64], Vec<u8>) {
        let mut regs = [0; 64];
        regs[1] = 0x40;
        regs[6] = 4;
        regs[0] = if mode2 { 6 } else { 0 };
        regs[5] = if mode2 { 0x27 } else { 0x20 };
        let mut vram = vec![0; 0x20000];
        // Table addresses are independently fixed fixture values:
        // mode1 SAT=1000; mode2 colors=1000, SAT=1200.
        vram[if mode2 { 0x1200 } else { 0x1000 }] = if mode2 { 216 } else { 208 };
        (regs, vram)
    }
    fn sprite(
        vram: &mut [u8],
        mode2: bool,
        index: usize,
        y: u8,
        x: u8,
        number: u8,
        attributes: u8,
    ) {
        let sat = if mode2 { 0x1200 } else { 0x1000 };
        vram[sat + index * 4..sat + index * 4 + 4].copy_from_slice(&[y, x, number, attributes]);
        if mode2 {
            vram[0x1000 + index * 16..0x1010 + index * 16].fill(attributes);
        }
        if index < 31 {
            vram[sat + (index + 1) * 4] = if mode2 { 216 } else { 208 };
        }
    }
    fn dot(vram: &mut [u8], number: u8, row: usize, bits: u8) {
        vram[PATTERNS + usize::from(number) * 8 + row] = bits;
    }

    #[test]
    fn mode1_priority_status_and_coordinate_acknowledgements() {
        let (regs, mut vram) = fixture(false);
        sprite(&mut vram, false, 0, 0, 10, 0, 3);
        sprite(&mut vram, false, 1, 0, 10, 0, 5);
        dot(&mut vram, 0, 0, 0x80);
        let mut engine = SpriteEngine::default();
        let line = engine.evaluate_line(&regs, &vram, 1);
        assert_eq!(line.pixels[10], Some(3));
        assert_eq!(engine.status(), 0x22);
        assert_eq!((engine.collision_x(), engine.collision_y()), (22, 9));
        assert_eq!(engine.read_status(), 0x22);
        assert_eq!(engine.status(), 2);
        assert_eq!(engine.collision_x(), 22);
        engine.clear_collision_coordinates();
        assert_eq!((engine.collision_x(), engine.collision_y()), (0, 0));
    }
    #[test]
    fn sixteen_pixel_patterns_mask_low_number_bits_and_magnify_both_axes() {
        let (mut regs, mut vram) = fixture(false);
        regs[1] |= 2;
        sprite(&mut vram, false, 0, 0, 20, 3, 6);
        dot(&mut vram, 0, 0, 0x80);
        dot(&mut vram, 2, 0, 1);
        dot(&mut vram, 1, 0, 0x40);
        dot(&mut vram, 3, 7, 0x80);
        let line = SpriteEngine::render_line(&regs, &vram, 1);
        assert_eq!(line.pixels[20], Some(6));
        assert_eq!(line.pixels[35], Some(6));
        assert_eq!(
            line.pixels.iter().filter(|pixel| pixel.is_some()).count(),
            2
        );
        assert_eq!(
            SpriteEngine::render_line(&regs, &vram, 9).pixels[21],
            Some(6)
        );
        assert_eq!(
            SpriteEngine::render_line(&regs, &vram, 16).pixels[28],
            Some(6)
        );
        regs[1] |= 1;
        let first = SpriteEngine::render_line(&regs, &vram, 1);
        assert_eq!(first, SpriteEngine::render_line(&regs, &vram, 2));
        assert_eq!(&first.pixels[20..22], &[Some(6); 2]);
        assert_eq!(&first.pixels[50..52], &[Some(6); 2]);
        assert_eq!(
            SpriteEngine::render_line(&regs, &vram, 32).pixels[36],
            Some(6)
        );
    }
    #[test]
    fn early_clock_and_right_edge_clip_in_sprite_space() {
        let (regs, mut vram) = fixture(false);
        sprite(&mut vram, false, 0, 0, 25, 0, 0x82);
        dot(&mut vram, 0, 0, 1);
        let line = SpriteEngine::render_line(&regs, &vram, 1);
        assert_eq!(line.pixels[0], Some(2));
        assert_eq!(
            line.pixels.iter().filter(|pixel| pixel.is_some()).count(),
            1
        );
        sprite(&mut vram, false, 0, 0, 255, 0, 2);
        dot(&mut vram, 0, 0, 255);
        let line = SpriteEngine::render_line(&regs, &vram, 1);
        assert_eq!(line.pixels[255], Some(2));
        assert_eq!(
            line.pixels.iter().filter(|pixel| pixel.is_some()).count(),
            1
        );
    }
    #[test]
    fn y_wrap_scroll_and_mode_specific_terminators() {
        for mode2 in [false, true] {
            let (mut regs, mut vram) = fixture(mode2);
            sprite(&mut vram, mode2, 0, 254, 30, 0, 9);
            dot(&mut vram, 0, 3, 0x80);
            assert_eq!(SpriteEngine::render_line(&regs, &vram, 1).pixels[30], None);
            regs[23] = 1;
            assert_eq!(
                SpriteEngine::render_line(&regs, &vram, 1).pixels[30],
                Some(9)
            );
            assert!(
                SpriteEngine::render_line(&regs, &vram, 0)
                    .pixels
                    .iter()
                    .all(Option::is_none)
            );
            let sentinel = if mode2 { 216 } else { 208 };
            sprite(&mut vram, mode2, 0, sentinel, 30, 0, 9);
            regs[23] = sentinel;
            dot(&mut vram, 0, 0, 0x80);
            assert_eq!(SpriteEngine::render_line(&regs, &vram, 1).pixels[30], None);
            let ordinary_y = if mode2 { 208 } else { 216 };
            sprite(&mut vram, mode2, 0, ordinary_y, 30, 0, 9);
            regs[23] = ordinary_y;
            assert_eq!(
                SpriteEngine::render_line(&regs, &vram, 1).pixels[30],
                Some(9)
            );
        }
    }
    #[test]
    fn y_255_wraps_the_top_edge_to_display_line_zero_in_both_sprite_modes() {
        for mode2 in [false, true] {
            let (regs, mut vram) = fixture(mode2);
            sprite(&mut vram, mode2, 0, 255, 17, 0, 3);
            sprite(&mut vram, mode2, 1, 255, 17, 0, 4);
            dot(&mut vram, 0, 0, 0x80);
            let mut engine = SpriteEngine::default();
            assert_eq!(engine.evaluate_line(&regs, &vram, 0).pixels[17], Some(3));
            assert_eq!((engine.collision_x(), engine.collision_y()), (29, 8));
            assert_eq!(engine.status() & 0x20, 0x20);
        }
    }
    #[test]
    fn transparent_and_empty_sprites_still_consume_the_four_or_eight_line_slots() {
        for (mode2, limit) in [(false, 4), (true, 8)] {
            let (regs, mut vram) = fixture(mode2);
            for index in 0..limit {
                sprite(&mut vram, mode2, index, 0, 10, 0, 0);
            }
            sprite(&mut vram, mode2, limit, 0, 100, 1, 7);
            dot(&mut vram, 1, 0, 0x80);
            let mut engine = SpriteEngine::default();
            let line = engine.evaluate_line(&regs, &vram, 1);
            assert_eq!(line.pixels[100], None);
            assert_eq!(engine.status(), 0x40 | limit as u8);
            // A quiet later line must not destroy the latched overflow index.
            engine.evaluate_line(&regs, &vram, 100);
            assert_eq!(engine.status(), 0x40 | limit as u8);
            assert_eq!(engine.read_status(), 0x40 | limit as u8);
            assert_eq!(engine.status(), limit as u8);
            engine.evaluate_line(&regs, &vram, 100);
            assert_eq!(engine.status(), (limit + 1) as u8);
        }
    }
    #[test]
    fn tp_controls_color_zero_but_a_zero_pattern_bit_is_always_transparent() {
        for mode2 in [false, true] {
            let (mut regs, mut vram) = fixture(mode2);
            sprite(&mut vram, mode2, 0, 0, 10, 0, 0);
            sprite(&mut vram, mode2, 1, 0, 10, 0, 0);
            dot(&mut vram, 0, 0, 0x80);
            let mut engine = SpriteEngine::default();
            assert_eq!(engine.evaluate_line(&regs, &vram, 1).pixels[10], None);
            assert_eq!(engine.status() & 0x20, 0);
            regs[8] |= 0x20;
            let line = engine.evaluate_line(&regs, &vram, 1);
            assert_eq!(line.pixels[10], Some(0));
            assert_eq!(line.pixels[11], None);
            assert_eq!(engine.status() & 0x20, 0x20);
        }
    }
    #[test]
    fn mode2_per_line_colors_ic_and_cc_have_separate_visual_and_collision_effects() {
        let (regs, mut vram) = fixture(true);
        sprite(&mut vram, true, 0, 0, 10, 0, 1);
        sprite(&mut vram, true, 1, 0, 10, 0, 0x22);
        dot(&mut vram, 0, 0, 0x80);
        dot(&mut vram, 0, 1, 0x80);
        let mut engine = SpriteEngine::default();
        assert_eq!(engine.evaluate_line(&regs, &vram, 1).pixels[10], Some(1));
        assert_eq!(engine.status() & 0x20, 0);
        // IC does not hide its sprite when the preceding pattern has a hole.
        vram[0x1000] = 0;
        assert_eq!(engine.evaluate_line(&regs, &vram, 1).pixels[10], Some(2));
        vram[0x1001] = 4;
        vram[0x1011] = 8;
        assert_eq!(engine.evaluate_line(&regs, &vram, 2).pixels[10], Some(4));
        assert_eq!(engine.status() & 0x20, 0x20);
        engine.read_status();
        vram[0x1000] = 1;
        vram[0x1010] = 0x42;
        assert_eq!(engine.evaluate_line(&regs, &vram, 1).pixels[10], Some(3));
        assert_eq!(engine.status() & 0x20, 0);
    }
    #[test]
    fn cc_chains_render_their_own_shape_or_overlaps_and_stop_at_next_base() {
        let (regs, mut vram) = fixture(true);
        sprite(&mut vram, true, 0, 0, 10, 0, 1);
        sprite(&mut vram, true, 1, 0, 10, 1, 0x42);
        sprite(&mut vram, true, 2, 0, 10, 2, 0x44);
        sprite(&mut vram, true, 3, 0, 10, 0, 8);
        dot(&mut vram, 0, 0, 0x80);
        dot(&mut vram, 1, 0, 0xc0);
        dot(&mut vram, 2, 0, 0x80);
        let line = SpriteEngine::render_line(&regs, &vram, 1);
        assert_eq!(line.pixels[10], Some(7));
        assert_eq!(line.pixels[11], Some(2));
        // Leading CC sprites cannot form a visible group by themselves.
        vram[0x1000] = 0x41;
        vram[0x1030] = 0x48;
        assert!(
            SpriteEngine::render_line(&regs, &vram, 1)
                .pixels
                .iter()
                .all(Option::is_none)
        );
        // A later CC=0 starts the first visible group; earlier CCs stay hidden.
        vram[0x1030] = 8;
        assert_eq!(
            SpriteEngine::render_line(&regs, &vram, 1).pixels[10],
            Some(8)
        );
        assert_eq!(SpriteEngine::render_line(&regs, &vram, 1).pixels[11], None);
    }
    #[test]
    fn collision_latches_earliest_line_leftmost_dot_and_survives_coordinate_clear() {
        let (regs, mut vram) = fixture(false);
        sprite(&mut vram, false, 0, 0, 30, 0, 1);
        sprite(&mut vram, false, 1, 0, 30, 0, 2);
        sprite(&mut vram, false, 2, 0, 10, 0, 3);
        sprite(&mut vram, false, 3, 0, 10, 0, 4);
        dot(&mut vram, 0, 0, 0x80);
        dot(&mut vram, 0, 1, 0x80);
        let mut engine = SpriteEngine::default();
        engine.evaluate_line(&regs, &vram, 1);
        assert_eq!((engine.collision_x(), engine.collision_y()), (22, 9));
        sprite(&mut vram, false, 2, 0, 50, 0, 3);
        sprite(&mut vram, false, 3, 0, 50, 0, 4);
        engine.evaluate_line(&regs, &vram, 2);
        assert_eq!((engine.collision_x(), engine.collision_y()), (22, 9));
        engine.clear_collision_coordinates();
        engine.evaluate_line(&regs, &vram, 2);
        assert_eq!((engine.collision_x(), engine.collision_y()), (0, 0));
        assert_ne!(engine.status() & 0x20, 0);
        engine.read_status();
        engine.evaluate_line(&regs, &vram, 2);
        assert_eq!((engine.collision_x(), engine.collision_y()), (42, 10));
    }
    #[test]
    fn display_sprite_disable_text_modes_and_left_mask_preserve_status_contracts() {
        let (mut regs, mut vram) = fixture(false);
        sprite(&mut vram, false, 0, 0, 0, 0, 1);
        sprite(&mut vram, false, 1, 0, 0, 0, 2);
        dot(&mut vram, 0, 0, 0xff);
        let mut engine = SpriteEngine::default();
        regs[25] = 2;
        assert_eq!(engine.evaluate_line(&regs, &vram, 1).pixels[0], Some(1));
        assert_eq!(engine.status() & 0x20, 0x20);
        assert_eq!(engine.collision_x(), 12);
        let saved = engine.status();
        for (r0, r1, r8) in [
            (0, 0, 0),
            (0, 0x40, 2),
            (0, 0x50, 0),
            (4, 0x50, 0),
            (2, 0x48, 0),
        ] {
            regs[0] = r0;
            regs[1] = r1;
            regs[8] = r8;
            assert!(
                engine
                    .evaluate_line(&regs, &vram, 1)
                    .pixels
                    .iter()
                    .all(Option::is_none)
            );
            assert_eq!(engine.status(), saved);
        }
    }
    #[test]
    fn mode2_attribute_low_bits_are_live_and_masks_not_simple_base_offsets() {
        let (mut regs, mut vram) = fixture(true);
        sprite(&mut vram, true, 0, 0, 10, 0, 3);
        dot(&mut vram, 0, 0, 0x80);
        assert_eq!(
            SpriteEngine::render_line(&regs, &vram, 1).pixels[10],
            Some(3)
        );
        // Clear A9 mask: attributes now alias the color region. Put a sentinel
        // at its actual masked address and leave the old SAT unchanged.
        regs[5] = 0x23;
        vram[0x1000] = 216;
        assert!(
            SpriteEngine::render_line(&regs, &vram, 1)
                .pixels
                .iter()
                .all(Option::is_none)
        );
    }
    #[test]
    fn graphic6_and_graphic7_sprite_tables_use_both_physical_banks() {
        for reg0 in [0x0a, 0x0e] {
            let (mut regs, _) = fixture(true);
            regs[0] = reg0;
            let mut vram = vec![0; 0x20000];
            // Logical SAT1200: Y1200=>physical0900, X1201=>10900,
            // pattern1202=>0901, sentinel1204=>0902. Color1000=>0800;
            // pattern2000=>1000. Incorrect nonplanar fetches see zeros.
            vram[0x0900] = 0;
            vram[0x10900] = 250;
            vram[0x0901] = 0;
            vram[0x0902] = 216;
            vram[0x0800] = 6;
            vram[0x1000] = 0x80;
            let line = SpriteEngine::render_line(&regs, &vram, 1);
            assert_eq!(line.pixels[250], Some(6));
            assert_eq!(
                line.pixels.iter().filter(|pixel| pixel.is_some()).count(),
                1
            );
        }
    }
    #[test]
    fn snapshot_rendering_is_independent_of_live_status_and_horizontal_scroll() {
        let (mut regs, mut vram) = fixture(false);
        sprite(&mut vram, false, 0, 0, 40, 0, 4);
        dot(&mut vram, 0, 0, 0x80);
        let mut engine = SpriteEngine::default();
        let first = engine.evaluate_line(&regs, &vram, 1);
        let before = (engine.status(), engine.collision_x(), engine.collision_y());
        regs[26] = 23;
        regs[27] = 7;
        assert_eq!(first, SpriteEngine::render_line(&regs, &vram, 1));
        assert_eq!(
            before,
            (engine.status(), engine.collision_x(), engine.collision_y())
        );
    }
    #[test]
    fn every_documented_graphics_mode_selects_its_correct_sprite_plane() {
        for (reg0, reg1, mode2) in [
            (0, 0x40, false),
            (2, 0x40, false),
            (0, 0x48, false),
            (4, 0x40, true),
            (6, 0x40, true),
            (8, 0x40, true),
        ] {
            let (mut regs, mut vram) = fixture(mode2);
            regs[0] = reg0;
            regs[1] = reg1;
            sprite(&mut vram, mode2, 0, 0, 20, 0, 3);
            dot(&mut vram, 0, 0, 0x80);
            assert_eq!(
                SpriteEngine::render_line(&regs, &vram, 1).pixels[20],
                Some(3)
            );
        }
        // GRAPHIC6/7 and YJK overlays share the planar mode2 tables.
        for reg0 in [10, 14] {
            for features in [0, 8, 24] {
                let mut regs = [0; 64];
                regs[0] = reg0;
                regs[1] = 0x40;
                regs[25] = features;
                assert_eq!(SpriteMode::decode(&regs).map(SpriteMode::limit), Some(8));
            }
        }
    }
    #[test]
    fn mode1_ignores_mode2_ic_cc_bits_for_both_priority_and_collision() {
        let (regs, mut vram) = fixture(false);
        sprite(&mut vram, false, 0, 0, 15, 0, 0x61);
        sprite(&mut vram, false, 1, 0, 15, 0, 2);
        dot(&mut vram, 0, 0, 0x80);
        let mut engine = SpriteEngine::default();
        assert_eq!(engine.evaluate_line(&regs, &vram, 1).pixels[15], Some(1));
        assert_eq!(engine.status() & 0x20, 0x20);
    }
}

mod state;
