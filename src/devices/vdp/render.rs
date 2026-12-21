//! Background scanline conversion from frozen V9958 registers and physical VRAM.
//!
//! Address masks and pixel layouts are hardware facts from Yamaha's V9938
//! programmer's guide (screen modes, table bases, special functions) and the
//! V9958 Technical Data Book §5.1.1/§5.1.4. No upstream emulator code is used.
//! https://www.whtech.com/ftp/YAHOO%20group%20backups/GENEVE/FILES/v9938%20Application%20Manual.htm
//! https://map.grauw.nl/resources/video/yamaha_v9958_ocr.pdf
//! https://map.grauw.nl/articles/yjk/

use super::mode::{DisplayMode, display_height, display_width, yjk_enabled};

pub struct RenderContext<'a> {
    pub registers: &'a [u8; 64],
    /// Stored GRB333 palette words: G in bits 10..8, R in 6..4, B in 2..0.
    pub palette: &'a [u16; 16],
    /// Physical 128 KiB VRAM; G6/G7 addressing rotates logical A0 into A16.
    pub vram: &'a [u8],
    pub field: bool,
    pub blink_on: bool,
}

const fn expand5(value: u8) -> u8 {
    (value << 3) | (value >> 2)
}
const fn expand3(value: u8) -> u8 {
    expand5((value << 2) | (value >> 1))
}

pub const fn palette_rgb(entry: u16) -> [u8; 3] {
    [
        expand3(((entry >> 4) & 7) as u8),
        expand3(((entry >> 8) & 7) as u8),
        expand3((entry & 7) as u8),
    ]
}

pub const fn fixed_rgb(value: u8) -> [u8; 3] {
    let blue = match value & 3 {
        0 => 0,
        1 => 2,
        2 => 4,
        _ => 7,
    };
    [
        expand3((value >> 2) & 7),
        expand3((value >> 5) & 7),
        expand3(blue),
    ]
}

/// G7 sprite colors are fixed by the chip, unlike the writable palette used
/// by YJK/YAE sprites. These GRB333 values are the manual's 16 hardware colors.
pub fn sprite_color_rgb(ctx: &RenderContext<'_>, index: u8) -> [u8; 3] {
    const G7_SPRITES: [u16; 16] = [
        0x000, 0x002, 0x030, 0x032, 0x300, 0x302, 0x330, 0x332, 0x472, 0x007, 0x070, 0x077, 0x700,
        0x707, 0x770, 0x777,
    ];
    if DisplayMode::decode(ctx.registers) == DisplayMode::Graphic7 && !yjk_enabled(ctx.registers) {
        palette_rgb(G7_SPRITES[usize::from(index & 15)])
    } else {
        palette_rgb(ctx.palette[usize::from(index & 15)])
    }
}

pub fn sprite_pixel_rgb(ctx: &RenderContext<'_>, index: u8, subpixel: usize) -> [u8; 3] {
    if DisplayMode::decode(ctx.registers) == DisplayMode::Graphic5 {
        let half = if subpixel & 1 == 0 {
            (index >> 2) & 3
        } else {
            index & 3
        };
        palette_rgb(ctx.palette[usize::from(half)])
    } else {
        sprite_color_rgb(ctx, index)
    }
}

pub fn backdrop_rgb(ctx: &RenderContext<'_>, x: usize) -> [u8; 3] {
    let r = ctx.registers;
    match DisplayMode::decode(r) {
        DisplayMode::Graphic7 if !yjk_enabled(r) => fixed_rgb(r[7]),
        DisplayMode::Graphic5 => {
            let index = if x & 1 == 0 {
                (r[7] >> 2) & 3
            } else {
                r[7] & 3
            };
            palette_rgb(ctx.palette[usize::from(index)])
        }
        _ => palette_rgb(ctx.palette[usize::from(r[7] & 15)]),
    }
}

fn palette_content(ctx: &RenderContext<'_>, index: u8, x: usize) -> [u8; 3] {
    if index == 0 && ctx.registers[8] & 0x20 == 0 {
        backdrop_rgb(ctx, x)
    } else {
        palette_rgb(ctx.palette[usize::from(index & 15)])
    }
}

fn read(ctx: &RenderContext<'_>, address: usize) -> u8 {
    ctx.vram.get(address & 0x1ffff).copied().unwrap_or(0xff)
}

fn bitmap_byte(ctx: &RenderContext<'_>, logical: usize, planar: bool) -> u8 {
    let logical = logical & 0x1ffff;
    let address = if planar {
        (logical >> 1) | ((logical & 1) << 16)
    } else {
        logical
    };
    read(ctx, address)
}

/// R18 positive values move left; the signed negative half moves right.
pub fn horizontal_adjust(registers: &[u8; 64]) -> isize {
    let nibble = (registers[18] & 15) as i8;
    let signed = if nibble & 8 != 0 { nibble - 16 } else { nibble };
    -isize::from(signed)
        * if display_width(registers) == 512 {
            2
        } else {
            1
        }
}

/// Applied again after sprite composition by the owner of the completed row.
pub fn mask_left(ctx: &RenderContext<'_>, row: &mut [[u8; 3]]) {
    if ctx.registers[25] & 2 != 0 {
        let width = if display_width(ctx.registers) == 512 {
            16
        } else {
            8
        };
        for (x, pixel) in row.iter_mut().take(width).enumerate() {
            *pixel = backdrop_rgb(ctx, x);
        }
    }
}

fn name_byte(ctx: &RenderContext<'_>, mode: DisplayMode, index: usize, page: bool) -> u8 {
    let counter_bits = if mode == DisplayMode::Text2 { 12 } else { 10 };
    let counter_mask = (1 << counter_bits) - 1;
    let mask = (usize::from(ctx.registers[2] & 0x7f) << 10) | 0x3ff;
    let mut address = mask & ((0x1ffff ^ counter_mask) | (index & counter_mask));
    if ctx.registers[25] & 1 != 0 && ctx.registers[2] & 0x20 != 0 {
        // SP2 switches A15 of the NAME table; pattern/color bases stay fixed.
        address = (address & !0x8000) | (usize::from(page) << 15);
    }
    read(ctx, address)
}

fn tile_pixel(
    ctx: &RenderContext<'_>,
    mode: DisplayMode,
    x: usize,
    line: usize,
    page: bool,
) -> [u8; 3] {
    let r = ctx.registers;
    let pattern_mask = (usize::from(r[4]) << 11) | 0x7ff;
    let color_mask = (usize::from(r[10] & 7) << 14) | (usize::from(r[3]) << 6) | 0x3f;
    if matches!(mode, DisplayMode::Text1 | DisplayMode::Text2) {
        let columns = if mode == DisplayMode::Text2 { 80 } else { 40 };
        let margin = if columns == 80 { 16 } else { 8 };
        if !(margin..margin + columns * 6).contains(&x) {
            return backdrop_rgb(ctx, x);
        }
        let text_x = x - margin;
        let column = text_x / 6;
        // Text's name counter is separate from the scrolled pattern-row bits.
        // TEXT1 wraps its 10-bit name counter when LN extends past entry1023.
        let name_index = (line / 8) * columns + column;
        let code = usize::from(name_byte(ctx, mode, name_index, page));
        let pattern_index = code * 8 + ((line + usize::from(r[23])) & 7);
        let pattern = read(ctx, pattern_mask & (0x1f800 | pattern_index));
        let mut foreground = r[7] >> 4;
        let mut background = r[7] & 15;
        let mut blink = false;
        if mode == DisplayMode::Text2 && ctx.blink_on {
            let color_index = (line / 8) * 10 + column / 8;
            blink = read(ctx, color_mask & (0x1fe00 | color_index)) & (0x80 >> (column & 7)) != 0;
            if blink {
                background = r[12] & 15;
                foreground = if r[12] >> 4 == 0 {
                    background
                } else {
                    r[12] >> 4
                };
            }
        }
        let color = if pattern & (0x80 >> (text_x % 6)) != 0 {
            foreground
        } else {
            background
        };
        return if blink {
            palette_rgb(ctx.palette[usize::from(color)])
        } else {
            palette_content(ctx, color, x)
        };
    }
    let y = (line + usize::from(r[23])) & 255;
    let code = usize::from(name_byte(ctx, mode, (y / 8) * 32 + x / 8, page));
    let (pattern, colors) = match mode {
        DisplayMode::Graphic1 => (
            read(ctx, pattern_mask & (0x1f800 | (code * 8) | (y & 7))),
            read(ctx, color_mask & (0x1ffc0 | (code / 8))),
        ),
        DisplayMode::Graphic2 | DisplayMode::Graphic3 => {
            let index = 0x1e000 | ((y / 64) * 2048) | (code * 8) | (y & 7);
            (
                read(ctx, pattern_mask & index),
                read(ctx, color_mask & index),
            )
        }
        DisplayMode::Multicolor => {
            let colors = read(ctx, pattern_mask & (0x1f800 | (code * 8) | ((y / 4) & 7)));
            return palette_content(ctx, if x & 7 < 4 { colors >> 4 } else { colors & 15 }, x);
        }
        _ => unreachable!("bitmap and invalid modes are dispatched before tiles"),
    };
    palette_content(
        ctx,
        if pattern & (0x80 >> (x & 7)) != 0 {
            colors >> 4
        } else {
            colors & 15
        },
        x,
    )
}

fn bitmap_page(ctx: &RenderContext<'_>, mode: DisplayMode, wrap: bool) -> usize {
    let page_mask = if mode.planar() { 1 } else { 3 };
    let mut page = usize::from(ctx.registers[2] >> 5) & page_mask;
    if page & 1 != 0 {
        if ctx.registers[25] & 1 != 0 {
            page = (page & !1) | (usize::from(ctx.registers[26] & 32 != 0) ^ usize::from(wrap));
        } else if ctx.blink_on {
            page &= !1;
        } else if ctx.registers[9] & 4 != 0 {
            page = (page & !1) | usize::from(ctx.field);
        }
    }
    page
}

fn yjk_rgb(y: i16, j: i16, k: i16) -> [u8; 3] {
    let clamp = |value: i16| expand5(value.clamp(0, 31) as u8);
    [
        clamp(y + j),
        clamp(y + k),
        clamp((5 * y - 2 * j - k + 2) / 4),
    ]
}

fn yjk_pixel(ctx: &RenderContext<'_>, row_base: usize, x: usize) -> [u8; 3] {
    let group = row_base + (x & !3);
    let bytes = [
        bitmap_byte(ctx, group, true),
        bitmap_byte(ctx, group + 1, true),
        bitmap_byte(ctx, group + 2, true),
        bitmap_byte(ctx, group + 3, true),
    ];
    let byte = bytes[x & 3];
    if ctx.registers[25] & 16 != 0 && byte & 8 != 0 {
        return palette_content(ctx, byte >> 4, x);
    }
    let chroma = |low: u8, high: u8| {
        let value = i16::from(low & 7) | (i16::from(high & 7) << 3);
        if value & 32 != 0 { value - 64 } else { value }
    };
    let j = chroma(bytes[2], bytes[3]);
    let k = chroma(bytes[0], bytes[1]);
    let y = i16::from(byte >> 3);
    yjk_rgb(y, j, k)
}

fn bitmap_pixel(
    ctx: &RenderContext<'_>,
    mode: DisplayMode,
    x: usize,
    line: usize,
    wrap: bool,
) -> [u8; 3] {
    let r = ctx.registers;
    let y_mask = (usize::from(r[2] & 31) << 3) | 7;
    let y = (line + usize::from(r[23])) & y_mask;
    let yjk = yjk_enabled(r);
    let mode = if yjk { DisplayMode::Graphic7 } else { mode };
    let stride = mode.bytes_per_line().expect("bitmap layout");
    let row_base = bitmap_page(ctx, mode, wrap) * stride * 256 + y * stride;
    if yjk {
        return yjk_pixel(ctx, row_base, x);
    }
    let bpp = usize::from(mode.bits_per_pixel().expect("bitmap layout"));
    let per_byte = 8 / bpp;
    let packed = bitmap_byte(ctx, row_base + x / per_byte, mode.planar());
    let color = (packed >> (8 - bpp * (x % per_byte + 1))) & ((1u16 << bpp) - 1) as u8;
    if mode == DisplayMode::Graphic7 {
        // G7 stores direct RGB, not a palette index: zero is black. TP still
        // controls sprite color0, but cannot replace a G7 background pixel.
        fixed_rgb(color)
    } else {
        palette_content(ctx, color, x)
    }
}

/// One current field's active row. The owner composes sprites and then calls
/// mask_left again. R18 vertical position belongs to raster scheduling, not VRAM.
pub fn render_line(ctx: &RenderContext<'_>, line: usize) -> Vec<[u8; 3]> {
    let r = ctx.registers;
    let mode = DisplayMode::decode(r);
    let width = display_width(r);
    let mut row: Vec<_> = (0..width).map(|x| backdrop_rgb(ctx, x)).collect();
    if line >= display_height(r) || r[1] & 64 == 0 {
        return row;
    }
    if mode == DisplayMode::Invalid {
        // Undefined V9958 mode combinations produce its invalid-mode blank.
        // They remain explicitly identified as Invalid, never a supported mode.
        row.fill(palette_rgb(ctx.palette[15]));
        mask_left(ctx, &mut row);
        return row;
    }
    let text = matches!(mode, DisplayMode::Text1 | DisplayMode::Text2);
    let scale = if width == 512 { 2 } else { 1 };
    let fine = if text {
        0
    } else {
        usize::from(r[27] & 7) * scale
    };
    let coarse = if text {
        0
    } else {
        usize::from(r[26] & 31) * 8 * scale
    };
    // No emulator-specific four-dot YJK offset: the primary manual defines
    // pixel groups, not an extra horizontal display displacement.
    let shift = horizontal_adjust(r) + fine as isize;
    for (x, pixel) in row.iter_mut().enumerate() {
        let position = x as isize - shift;
        if !(0..width as isize).contains(&position) {
            continue;
        }
        let source = position as usize + coarse;
        let wrap = source >= width;
        let source = source % width;
        *pixel = if mode.is_bitmap() {
            bitmap_pixel(ctx, mode, source, line, wrap)
        } else {
            let page = (r[26] & 32 != 0) ^ wrap;
            tile_pixel(ctx, mode, source, line, page)
        };
    }
    mask_left(ctx, &mut row);
    row
}

/// V9988 capture: the 8x8 cells crossing one line, with the same scroll,
/// adjust, page and table masking as `render_line`. Tile modes identify name
/// table cells; bitmap modes identify the VRAM-aligned 8x8 block of the shown
/// page (games that blit aligned tiles into a bitmap page reuse identical
/// blocks). Text and multicolor have no cell identity and return nothing.
/// Presentation only; reads no state that `render_line` does not.
pub fn tile_refs(ctx: &RenderContext<'_>, line: usize) -> Vec<super::capture::TileRef> {
    use super::capture::{Fnv64, TileKind, TileRef};
    let r = ctx.registers;
    let mode = DisplayMode::decode(r);
    let yjk = yjk_enabled(r);
    let kind = match mode {
        DisplayMode::Graphic1 => TileKind::Graphic1,
        DisplayMode::Graphic2 => TileKind::Graphic2,
        DisplayMode::Graphic3 => TileKind::Graphic3,
        _ if yjk => TileKind::Yjk,
        DisplayMode::Graphic4 => TileKind::Graphic4,
        DisplayMode::Graphic5 => TileKind::Graphic5,
        DisplayMode::Graphic6 => TileKind::Graphic6,
        DisplayMode::Graphic7 => TileKind::Graphic7,
        _ => return Vec::new(),
    };
    if line >= display_height(r) || r[1] & 64 == 0 {
        return Vec::new();
    }
    let width = display_width(r);
    let scale = if width == 512 { 2 } else { 1 };
    let fine = usize::from(r[27] & 7) * scale;
    let coarse = usize::from(r[26] & 31) * 8 * scale;
    let shift = horizontal_adjust(r) + fine as isize;
    let bitmap = mode.is_bitmap();
    let y = if bitmap {
        (line + usize::from(r[23])) & ((usize::from(r[2] & 31) << 3) | 7)
    } else {
        (line + usize::from(r[23])) & 255
    };
    let pattern_mask = (usize::from(r[4]) << 11) | 0x7ff;
    let color_mask = (usize::from(r[10] & 7) << 14) | (usize::from(r[3]) << 6) | 0x3f;
    let mut refs: Vec<TileRef> = Vec::new();
    let mut last = None;
    for x in 0..width {
        let position = x as isize - shift;
        if !(0..width as isize).contains(&position) {
            continue;
        }
        let source = position as usize + coarse;
        let wrap = source >= width;
        let source = source % width;
        let page = if bitmap {
            bitmap_page(ctx, if yjk { DisplayMode::Graphic7 } else { mode }, wrap)
        } else {
            usize::from((r[26] & 32 != 0) ^ wrap)
        };
        if last == Some((source / 8, page)) {
            continue;
        }
        last = Some((source / 8, page));
        let mut hash = Fnv64::default();
        hash.byte(kind as u8);
        let mut pattern = [0; 8];
        let mut colors = [0; 8];
        if bitmap {
            let layout = if yjk { DisplayMode::Graphic7 } else { mode };
            let stride = layout.bytes_per_line().expect("bitmap layout");
            let bpp = usize::from(layout.bits_per_pixel().expect("bitmap layout"));
            for (row, first_byte) in pattern.iter_mut().enumerate() {
                let row_base = page * stride * 256 + ((y & !7) | row) * stride;
                let first = row_base + source / 8 * bpp;
                for offset in 0..bpp {
                    let byte = bitmap_byte(ctx, first + offset, layout.planar());
                    hash.byte(byte);
                    if offset == 0 {
                        *first_byte = byte;
                    }
                }
            }
        } else {
            let code = usize::from(name_byte(ctx, mode, (y / 8) * 32 + source / 8, page != 0));
            for row in 0..8 {
                let row_y = (y & !7) | row;
                (pattern[row], colors[row]) = match kind {
                    TileKind::Graphic1 => (
                        read(ctx, pattern_mask & (0x1f800 | (code * 8) | row)),
                        read(ctx, color_mask & (0x1ffc0 | (code / 8))),
                    ),
                    _ => {
                        let index = 0x1e000 | ((row_y / 64) * 2048) | (code * 8) | row;
                        (
                            read(ctx, pattern_mask & index),
                            read(ctx, color_mask & index),
                        )
                    }
                };
            }
            hash.bytes(&pattern);
            hash.bytes(&colors);
        }
        let pattern_key = hash.finish();
        if bitmap {
            // Exact identity: every palette entry and the color-0 backdrop.
            for &entry in ctx.palette {
                hash.bytes(&entry.to_le_bytes());
            }
            hash.bytes(&backdrop_rgb(ctx, 1));
            hash.byte(r[8] & 0x20);
        } else {
            for &color in &colors {
                hash.bytes(&palette_content(ctx, color >> 4, 1));
                hash.bytes(&palette_content(ctx, color & 15, 1));
            }
        }
        refs.push(TileRef {
            x: (x as isize - (source % 8) as isize) as i16,
            row: (y & 7) as u8,
            kind,
            pattern_key,
            exact_key: hash.finish(),
            pattern,
            colors,
        });
    }
    refs
}

/// Frozen current-field image. Temporal weaving belongs to the raster owner.
pub fn render_rgb(ctx: &RenderContext<'_>) -> (usize, usize, Vec<u8>) {
    let width = display_width(ctx.registers);
    let height = display_height(ctx.registers);
    let mut pixels = Vec::with_capacity(width * height * 3);
    for line in 0..height {
        for pixel in render_line(ctx, line) {
            pixels.extend_from_slice(&pixel);
        }
    }
    (width, height, pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scene {
        registers: [u8; 64],
        palette: [u16; 16],
        vram: Vec<u8>,
        field: bool,
        blink_on: bool,
    }
    impl Scene {
        fn new(base: u8) -> Self {
            let mut registers = [0; 64];
            registers[0] = (base >> 1) & 14;
            registers[1] = 64 | ((base & 1) << 4) | ((base & 2) << 2);
            registers[2] = if matches!(base, 12 | 16 | 20 | 28) {
                31
            } else {
                6
            };
            registers[3] = 0x80;
            registers[4] = 0;
            registers[7] = 0x21;
            registers[8] = 0x20;
            Self {
                registers,
                palette: [
                    0x000, 0x000, 0x070, 0x700, 0x007, 0x777, 0x330, 0x333, 0x077, 0x707, 0x770,
                    0x444, 0x555, 0x666, 0x222, 0x111,
                ],
                vram: vec![0; 131072],
                field: false,
                blink_on: false,
            }
        }
        fn context(&self) -> RenderContext<'_> {
            RenderContext {
                registers: &self.registers,
                palette: &self.palette,
                vram: &self.vram,
                field: self.field,
                blink_on: self.blink_on,
            }
        }
        fn line(&self, line: usize) -> Vec<[u8; 3]> {
            render_line(&self.context(), line)
        }
        fn color(&self, index: usize) -> [u8; 3] {
            palette_rgb(self.palette[index])
        }
        fn logical(&mut self, address: usize, value: u8) {
            self.vram[(address >> 1) | ((address & 1) << 16)] = value;
        }
    }

    #[test]
    fn palette_uses_physical_five_bit_dac_expansion_and_fixed_rgb_is_grb() {
        assert_eq!(palette_rgb(0x123), [74, 33, 107]);
        assert_eq!(fixed_rgb(0x1c), [255, 0, 0]);
        assert_eq!(fixed_rgb(0xe0), [0, 255, 0]);
        assert_eq!(fixed_rgb(3), [0, 0, 255]);
    }

    #[test]
    fn text40_reads_six_pattern_bits_inside_eight_dot_margins() {
        let mut scene = Scene::new(1);
        scene.vram[0x1800] = 1;
        scene.vram[8] = 0x84;
        let row = scene.line(0);
        assert_eq!(row.len(), 256);
        assert_eq!(row[7], scene.color(1));
        assert_eq!(row[8], scene.color(2));
        assert_eq!(row[9], scene.color(1));
        assert_eq!(row[13], scene.color(2));
        assert_eq!(row[248], scene.color(1));
    }

    #[test]
    fn text80_name_and_blink_table_masks_are_live_and_blink_colors_are_raw() {
        let mut scene = Scene::new(9);
        scene.registers[2] = 7; // All twelve name-counter bits enabled.
        scene.registers[3] = 0x87;
        scene.registers[12] = 0x34;
        scene.vram[0x1000] = 1;
        scene.vram[8] = 0x80;
        scene.vram[0x2000] = 0x80;
        scene.blink_on = true;
        let row = scene.line(0);
        assert_eq!(row.len(), 512);
        assert_eq!(row[16], scene.color(3));
        assert_eq!(row[17], scene.color(4));
        scene.blink_on = false;
        assert_eq!(scene.line(0)[16], scene.color(2));
    }

    #[test]
    fn graphic1_color_groups_and_multicolor_four_dot_cells() {
        let mut scene = Scene::new(0);
        scene.vram[0x1800] = 8;
        scene.vram[64] = 0x80;
        scene.vram[0x2001] = 0x23;
        let row = scene.line(0);
        assert_eq!((row[0], row[1]), (scene.color(2), scene.color(3)));
        let mut scene = Scene::new(2);
        scene.vram[0x1800] = 1;
        scene.vram[8] = 0x23;
        let row = scene.line(0);
        assert_eq!(&row[..4], &[scene.color(2); 4]);
        assert_eq!(&row[4..8], &[scene.color(3); 4]);
    }

    #[test]
    fn screen2_and_screen4_quarter_indices_are_anded_with_table_masks() {
        for base in [4, 8] {
            let mut scene = Scene::new(base);
            scene.registers[3] = 0xff;
            scene.registers[4] = 3;
            scene.vram[0x1800 + 8 * 32] = 1;
            scene.vram[0x808] = 0x80;
            scene.vram[0x2808] = 0x23;
            assert_eq!(scene.line(64)[0], scene.color(2));
            scene.registers[4] = 2; // Clear A11 mask: middle quarter mirrors first.
            scene.vram[8] = 0;
            assert_eq!(scene.line(64)[0], scene.color(3));
        }
    }

    #[test]
    fn every_bitmap_layout_unpacks_pixels_in_display_order() {
        let mut scene = Scene::new(12);
        scene.vram[0] = 0x23;
        assert_eq!(&scene.line(0)[..2], &[scene.color(2), scene.color(3)]);
        let mut scene = Scene::new(16);
        scene.vram[0] = 0b01_10_11_00;
        assert_eq!(
            &scene.line(0)[..4],
            &[
                scene.color(1),
                scene.color(2),
                scene.color(3),
                scene.color(0)
            ]
        );
        let mut scene = Scene::new(20);
        scene.vram[0] = 0x23;
        scene.vram[0x10000] = 0x45;
        assert_eq!(
            &scene.line(0)[..4],
            &[
                scene.color(2),
                scene.color(3),
                scene.color(4),
                scene.color(5)
            ]
        );
        let mut scene = Scene::new(28);
        scene.vram[0] = 0x1c;
        scene.vram[0x10000] = 0xe0;
        assert_eq!(&scene.line(0)[..2], &[[255, 0, 0], [0, 255, 0]]);
    }

    #[test]
    fn bitmap_row_mask_and_vertical_scroll_wrap_without_carrying_into_page() {
        let mut scene = Scene::new(12);
        scene.registers[23] = 255;
        scene.vram[255 * 128] = 0x22;
        scene.vram[0] = 0x33;
        assert_eq!(scene.line(0)[0], scene.color(2));
        assert_eq!(scene.line(1)[0], scene.color(3));
        scene.registers[2] = 0;
        scene.registers[23] = 8;
        assert_eq!(
            scene.line(0)[0],
            scene.color(3),
            "R2 low bits mask the line index"
        );
    }

    #[test]
    fn tile_fine_scroll_and_two_page_wrap_change_names_without_moving_pattern_base() {
        let mut scene = Scene::new(0);
        scene.registers[2] = 0x26;
        scene.registers[25] = 1;
        scene.registers[26] = 31;
        scene.registers[27] = 2;
        scene.vram[0x1800 + 31] = 1;
        scene.vram[0x9800] = 2;
        scene.vram[8] = 0xff;
        scene.vram[16] = 0xff;
        scene.vram[0x2000] = 0x23;
        let row = scene.line(0);
        assert_eq!(&row[..2], &[scene.color(1); 2]);
        assert_eq!(row[2], scene.color(2));
        assert_eq!(row[10], scene.color(2));
        // Distinct pattern3 is selected from the wrapped page's name entry.
        scene.vram[0x9800] = 24;
        scene.vram[24 * 8] = 0xff;
        scene.vram[0x2003] = 0x43;
        assert_eq!(scene.line(0)[10], scene.color(4));
    }

    #[test]
    fn bitmap_two_page_scroll_selects_both_page_order_and_wrap_tail() {
        let mut scene = Scene::new(12);
        scene.registers[2] = 0x3f;
        scene.registers[25] = 1;
        scene.registers[26] = 31;
        scene.vram[..0x8000].fill(0x22);
        scene.vram[0x8000..0x10000].fill(0x33);
        let row = scene.line(0);
        assert_eq!(row[0], scene.color(2));
        assert_eq!(row[8], scene.color(3));
        scene.registers[26] |= 32;
        let row = scene.line(0);
        assert_eq!(row[0], scene.color(3));
        assert_eq!(row[8], scene.color(2));
    }

    #[test]
    fn interlaced_fields_select_even_and_odd_pages_in_every_bitmap_layout() {
        for base in [12, 16, 20, 28] {
            let mut scene = Scene::new(base);
            scene.registers[2] = 0x3f;
            scene.registers[9] = 0x8c;
            let logical_page = if base < 20 { 0x8000 } else { 0x10000 };
            if base < 20 {
                scene.vram[0] = 0xff;
                scene.vram[logical_page] = 0;
            } else {
                scene.logical(0, 0xff);
                scene.logical(logical_page, 0);
            }
            let even = scene.line(0)[0];
            scene.field = true;
            let odd = scene.line(0)[0];
            assert_ne!(even, odd, "modebase={base}");
            scene.blink_on = true;
            assert_eq!(scene.line(0)[0], even, "blink ON displays the even page");
            let (_, height, _) = render_rgb(&scene.context());
            assert_eq!(height, 212);
        }
    }

    #[test]
    fn transparency_g5_alternating_backdrop_and_display_blank_are_mode_aware() {
        let mut scene = Scene::new(16);
        scene.registers[7] = 0x0b;
        scene.registers[8] = 0;
        assert_eq!(&scene.line(0)[..2], &[scene.color(2), scene.color(3)]);
        scene.registers[8] = 0x20;
        assert_eq!(&scene.line(0)[..2], &[scene.color(0); 2]);
        scene.registers[1] &= !64;
        assert_eq!(&scene.line(0)[..2], &[scene.color(2), scene.color(3)]);
        let mut scene = Scene::new(28);
        scene.registers[7] = 0xe0;
        scene.registers[8] = 0;
        assert_eq!(scene.line(0)[0], [0, 0, 0]);
    }

    #[test]
    fn yjk_groups_share_signed_chroma_and_clamp_all_rgb_channels() {
        let mut scene = Scene::new(28);
        scene.registers[25] = 8;
        // Y=10; K=-32, J=31. The first member can only be decoded after p3.
        for (x, byte) in [80, 84, 87, 83].into_iter().enumerate() {
            scene.logical(x, byte);
        }
        let row = scene.line(0);
        assert_eq!(&row[..4], &[[255, 0, 41]; 4]); // B=(50-62+32+2)/4=5.
        // Extreme negative J and positive K exercise both clamp directions.
        for (x, byte) in [7, 3, 0, 4].into_iter().enumerate() {
            scene.logical(x, byte);
        }
        assert_eq!(scene.line(0)[0], [0, 255, 66]);
    }

    #[test]
    fn yae_palette_attributes_do_not_change_the_chroma_shared_by_yjk_neighbors() {
        let mut scene = Scene::new(28);
        scene.registers[25] = 0x18;
        for (x, byte) in [0x28, 0x80, 0x80, 0x80].into_iter().enumerate() {
            scene.logical(x, byte);
        }
        let row = scene.line(0);
        assert_eq!(row[0], scene.color(2));
        assert_eq!(row[1], [132, 132, 165]);
        scene.palette[2] = 0x007;
        let changed = scene.line(0);
        assert_ne!(changed[0], row[0]);
        assert_eq!(changed[1], row[1]);
        assert_ne!(
            sprite_color_rgb(&scene.context(), 2),
            sprite_color_rgb(&Scene::new(28).context(), 2)
        );
    }

    #[test]
    fn horizontal_adjust_and_wide_left_mask_clip_with_backdrop() {
        let mut scene = Scene::new(12);
        scene.vram[0] = 0x23;
        scene.registers[18] = 15; // signed-1 means move right one pixel.
        assert_eq!(scene.line(0)[0], scene.color(1));
        assert_eq!(scene.line(0)[1], scene.color(2));
        scene.registers[18] = 1;
        assert_eq!(scene.line(0)[0], scene.color(3));
        let mut scene = Scene::new(20);
        scene.vram.fill(0x22);
        scene.registers[25] = 2;
        let row = scene.line(0);
        assert_eq!(&row[..16], &[scene.color(1); 16]);
        assert_eq!(row[16], scene.color(2));
    }

    #[test]
    fn invalid_mode_is_explicit_and_produces_the_v9958_blank_not_another_mode() {
        let scene = Scene::new(5);
        assert_eq!(DisplayMode::decode(&scene.registers), DisplayMode::Invalid);
        assert_eq!(scene.line(0), vec![scene.color(15); 256]);
    }

    #[test]
    fn full_yjk_and_yae_color_spaces_have_the_documented_unique_color_counts() {
        let mut yjk = std::collections::HashSet::new();
        let mut yae = std::collections::HashSet::new();
        for y in 0..32 {
            for j in -32..32 {
                for k in -32..32 {
                    let color = yjk_rgb(y, j, k);
                    yjk.insert(color);
                    if y & 1 == 0 {
                        yae.insert(color);
                    }
                }
            }
        }
        assert_eq!(yjk.len(), 19_268);
        assert_eq!(yae.len(), 12_499);
    }

    #[test]
    fn g5_sprite_halves_are_distinct_and_g7_sprite_colors_ignore_palette_writes() {
        let scene = Scene::new(16);
        assert_eq!(
            sprite_pixel_rgb(&scene.context(), 0b10_11, 0),
            scene.color(2)
        );
        assert_eq!(
            sprite_pixel_rgb(&scene.context(), 0b10_11, 1),
            scene.color(3)
        );
        let mut scene = Scene::new(28);
        let color = sprite_color_rgb(&scene.context(), 4);
        scene.palette.fill(0x777);
        assert_eq!(sprite_color_rgb(&scene.context(), 4), color);
        assert_eq!(color, [0, 107, 0]);
        scene.registers[25] = 8;
        assert_eq!(sprite_color_rgb(&scene.context(), 4), [255, 255, 255]);
    }

    #[test]
    fn direct_rgb_zero_stays_black_for_both_tp_states_while_the_border_uses_r7() {
        let mut scene = Scene::new(28);
        scene.registers[7] = 0xe0;
        for tp in [0, 0x20] {
            scene.registers[8] = tp;
            let row = scene.line(0);
            assert_eq!(row[0], [0, 0, 0]);
            assert_eq!(backdrop_rgb(&scene.context(), 0), [0, 255, 0]);
            scene.registers[1] &= !64;
            assert_eq!(scene.line(0)[0], [0, 255, 0]);
            scene.registers[1] |= 64;
        }
    }

    #[test]
    fn il_alone_repeats_one_page_and_eo_alternates_only_an_enabled_odd_page_pair() {
        let mut scene = Scene::new(12);
        scene.vram[0] = 0x22;
        scene.vram[0x8000] = 0x33;
        scene.registers[2] = 0x3f;
        scene.registers[9] = 8;
        for field in [false, true] {
            scene.field = field;
            assert_eq!(scene.line(0)[0], scene.color(3));
        }
        scene.registers[9] = 4; // EO also alternates pages without interlaced sync.
        scene.field = false;
        assert_eq!(scene.line(0)[0], scene.color(2));
        scene.field = true;
        assert_eq!(scene.line(0)[0], scene.color(3));
        scene.registers[2] = 31; // An even page cannot select its odd neighbor.
        assert_eq!(scene.line(0)[0], scene.color(2));
    }

    #[test]
    fn text1_extended_lines_wrap_the_name_counter_and_scroll_only_pattern_row_bits() {
        let mut scene = Scene::new(1);
        scene.registers[9] = 128;
        scene.vram[0x1810] = 1; // Name index26*40=1040 wraps to16.
        scene.vram[8] = 0x80;
        scene.vram[9] = 0;
        assert_eq!(scene.line(208)[8], scene.color(2));
        scene.registers[23] = 1;
        assert_eq!(scene.line(208)[8], scene.color(1));
        scene.registers[23] = 8; // Coarse vertical bits do not move text names.
        scene.registers[26] = 13;
        scene.registers[27] = 7;
        assert_eq!(scene.line(208)[8], scene.color(2));
    }
}
