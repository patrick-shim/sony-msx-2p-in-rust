//! V9988 presentation capture: per-scanline identities of the tiles and
//! sprites that produced each displayed row, for HD replacement by a host.
//!
//! This is presentation data only. The guest never observes it, it is never
//! written to machine state, and it is disabled by default. Enabling it does
//! not change any V9958 register, status, timing or pixel. Keys are FNV-1a 64
//! hashes of the exact VRAM bytes (and, for exact keys, resolved colors) that
//! define a tile or sprite at the moment its scanline is latched, so raster
//! splits and mid-frame table changes are followed line by line.

use std::sync::Arc;

/// Owner value for a sprite-plane pixel that no sprite drew.
pub const NO_OWNER: u8 = 0xff;

/// Stable 64-bit FNV-1a, shared by the core capture and host pack tools.
#[derive(Clone, Copy, Debug)]
pub struct Fnv64(u64);
impl Default for Fnv64 {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}
impl Fnv64 {
    pub fn byte(&mut self, value: u8) {
        self.0 ^= u64::from(value);
        self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
    }
    pub fn bytes(&mut self, values: &[u8]) {
        for &value in values {
            self.byte(value);
        }
    }
    pub fn u64(&mut self, value: u64) {
        self.bytes(&value.to_le_bytes());
    }
    pub fn finish(self) -> u64 {
        self.0
    }
}

/// Which background element kind a key describes. Part of every key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TileKind {
    Graphic1 = 1,
    Graphic2 = 2,
    Graphic3 = 3,
    /// Bitmap modes: a VRAM-aligned 8x8 block of the displayed page.
    Graphic4 = 4,
    Graphic5 = 5,
    Graphic6 = 6,
    Graphic7 = 7,
    Yjk = 8,
}
impl TileKind {
    pub fn is_bitmap(self) -> bool {
        !matches!(self, Self::Graphic1 | Self::Graphic2 | Self::Graphic3)
    }
}

/// One 8x8 background cell crossing a captured scanline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileRef {
    /// Line-pixel coordinate of the cell's left edge; may be negative when
    /// the first visible cell is partially scrolled out.
    pub x: i16,
    /// Pattern row (0..8) of this scanline inside the cell.
    pub row: u8,
    pub kind: TileKind,
    /// Pattern and color-table bytes only: survives palette changes.
    pub pattern_key: u64,
    /// Pattern key plus the RGB of every color the cell can show.
    pub exact_key: u64,
    /// Tile modes: raw 8 pattern bytes and 8 color bytes (G1 repeats its one
    /// color byte). Bitmap modes: the first byte of each block row, for
    /// diagnostics only; the keys cover the whole block.
    pub pattern: [u8; 8],
    pub colors: [u8; 8],
}

/// One displayed sprite (or color-combined group) on a captured scanline,
/// in hardware priority order: index 0 is drawn above every later entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpriteRef {
    /// Sprite-plane X of the left edge (early clock applied), 256-dot space.
    pub x: i16,
    /// Unmagnified pattern row of this scanline.
    pub row: u8,
    /// Magnified sub-row (0 or 1) when `magnified` is set.
    pub row_sub: u8,
    /// 8 or 16 dots.
    pub size: u8,
    pub magnified: bool,
    /// Attribute-table index of the base sprite.
    pub index: u8,
    /// Number of color-combined (CC) sprites merged into this entry.
    pub combined: u8,
    pub pattern_key: u64,
    pub exact_key: u64,
}

/// Everything the host compositor needs for one displayed scanline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineCapture {
    pub line: u16,
    /// 256 or 512 line pixels.
    pub width: u16,
    /// Final displayed row, identical to the beam-ordered frame row.
    pub native: Vec<[u8; 3]>,
    /// Background without sprites, after R25 left masking.
    pub background: Vec<[u8; 3]>,
    pub backdrop: [u8; 3],
    pub tiles: Vec<TileRef>,
    pub sprites: Vec<SpriteRef>,
    /// 256 sprite-plane dots: index into `sprites` or `NO_OWNER`.
    pub owner: Vec<u8>,
    /// Line-pixel offset applied to sprite-plane X (R18 adjust, scaled).
    pub sprite_shift: i16,
    /// Line pixels per sprite-plane dot (1 or 2).
    pub sprite_scale: u8,
    /// R25.MSK: the first 8 sprite-plane dots show the backdrop.
    pub masked: bool,
}

/// One sealed field of captured scanlines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnhancedFrame {
    pub number: u64,
    pub interlaced: bool,
    /// Indexed by display line; `None` for a line that was not displayed.
    pub lines: Vec<Option<LineCapture>>,
}

#[derive(Default)]
pub(super) struct CaptureAccumulator {
    lines: Vec<Option<LineCapture>>,
    completed: Option<Arc<EnhancedFrame>>,
}
impl CaptureAccumulator {
    pub(super) fn record(&mut self, capture: LineCapture) {
        let line = usize::from(capture.line);
        if line >= 212 {
            return;
        }
        if self.lines.len() <= line {
            self.lines.resize(line + 1, None);
        }
        self.lines[line] = Some(capture);
    }
    pub(super) fn seal(&mut self, number: u64, interlaced: bool, display_lines: usize) {
        let mut lines = std::mem::take(&mut self.lines);
        lines.resize(display_lines.min(212), None);
        self.completed = Some(Arc::new(EnhancedFrame {
            number,
            interlaced,
            lines,
        }));
    }
    pub(super) fn completed(&self) -> Option<&Arc<EnhancedFrame>> {
        self.completed.as_ref()
    }
    pub(super) fn discard_partial(&mut self) {
        self.lines.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        Vdp,
        render::{RenderContext, tile_refs},
        sprites::{SpriteEngine, capture_line},
        timing::CYCLES_PER_FRAME,
    };
    use super::*;

    /// G3 with sprite mode 2: names 0x1800, patterns 0x0000, colors 0x2000,
    /// sprite colors 0x1000, attributes 0x1200, sprite patterns 0x3000.
    fn g3_scene() -> ([u8; 64], Vec<u8>, [u16; 16]) {
        let mut r = [0u8; 64];
        r[0] = 4;
        r[1] = 0x40;
        r[2] = 0x06;
        r[3] = 0xff;
        r[4] = 0x03;
        r[5] = 0x27;
        r[6] = 6;
        r[7] = 0x01;
        let mut vram = vec![0u8; 0x20000];
        for code in [1usize, 2] {
            for row in 0..8 {
                vram[code * 8 + row] = 0xf0 ^ row as u8;
                vram[0x2000 + code * 8 + row] = 0x4c;
            }
        }
        // Row 0 of names: 1 1 2 1 ...
        for column in 0..32 {
            vram[0x1800 + column] = if column == 2 { 2 } else { 1 };
        }
        // Tile 2 differs from tile 1 only in one pattern row.
        vram[2 * 8 + 3] = 0x0f;
        // Two 8x8 sprites at y=0 (line 1..8): sprite 0 x=20, sprite 1 x=24.
        vram[0x1200..0x1208].copy_from_slice(&[0, 20, 0, 0, 0, 24, 1, 0]);
        vram[0x1208] = 216;
        vram[0x1000..0x1010].fill(0x0a);
        vram[0x1010..0x1020].fill(0x05);
        vram[0x3000..0x3010].fill(0xff);
        let palette = [
            0x000, 0x000, 0x611, 0x733, 0x117, 0x327, 0x151, 0x627, 0x171, 0x373, 0x661, 0x664,
            0x411, 0x265, 0x555, 0x777,
        ];
        (r, vram, palette)
    }

    fn context<'a>(r: &'a [u8; 64], vram: &'a [u8], palette: &'a [u16; 16]) -> RenderContext<'a> {
        RenderContext {
            registers: r,
            palette,
            vram,
            field: false,
            blink_on: false,
        }
    }

    #[test]
    fn identical_cells_share_keys_and_palette_only_changes_exact_keys() {
        let (r, vram, mut palette) = g3_scene();
        let refs = tile_refs(&context(&r, &vram, &palette), 0);
        assert_eq!(refs.len(), 32);
        assert_eq!(refs[0].exact_key, refs[1].exact_key);
        assert_ne!(
            refs[1].pattern_key, refs[2].pattern_key,
            "one differing row"
        );
        assert_eq!(refs[3].x, 24);
        assert_eq!(refs[0].row, 0);
        palette[12] = 0x123;
        let recolored = tile_refs(&context(&r, &vram, &palette), 0);
        assert_eq!(recolored[0].pattern_key, refs[0].pattern_key);
        assert_ne!(recolored[0].exact_key, refs[0].exact_key);
    }

    #[test]
    fn horizontal_scroll_moves_cells_by_their_left_edge() {
        let (mut r, vram, palette) = g3_scene();
        r[27] = 3; // fine scroll right by 3 dots
        let refs = tile_refs(&context(&r, &vram, &palette), 0);
        assert_eq!(refs[0].x, 3);
        assert_eq!(refs[1].x, 11);
    }

    #[test]
    fn bitmap_blocks_share_keys_when_vram_blocks_match() {
        let (mut r, mut vram, palette) = g3_scene();
        r[0] = 6; // G4, SCREEN 5
        r[2] = 0x1f;
        vram.fill(0);
        for row in 0..8 {
            for byte in 0..4 {
                vram[row * 128 + byte] = 0x12 + row as u8;
                vram[row * 128 + 8 + byte] = 0x12 + row as u8;
            }
        }
        let refs = tile_refs(&context(&r, &vram, &palette), 0);
        assert_eq!(refs[0].kind, TileKind::Graphic4);
        assert_eq!(refs[0].exact_key, refs[2].exact_key);
        assert_ne!(refs[0].exact_key, refs[1].exact_key);
    }

    #[test]
    fn sprite_owners_match_displayed_sprite_dots() {
        let (r, vram, palette) = g3_scene();
        for line in 0..12u16 {
            let (sprites, owner) = capture_line(&context(&r, &vram, &palette), line);
            let shown = SpriteEngine::render_line(&r, &vram, line);
            for (x, (&dot, shown)) in owner.iter().zip(&shown.pixels).enumerate() {
                assert_eq!(dot != NO_OWNER, shown.is_some(), "line {line} x {x}");
            }
            if (1..9).contains(&line) {
                assert_eq!(sprites.len(), 2);
                assert_eq!(sprites[0].row, (line - 1) as u8);
                assert_eq!(owner[20], 0);
                assert_eq!(owner[27], 0, "sprite 0 has priority over sprite 1");
                assert_eq!(owner[30], 1);
            }
        }
    }

    #[test]
    fn color_combined_sprites_merge_into_their_base() {
        let (r, mut vram, palette) = g3_scene();
        vram[0x1010..0x1020].fill(0x45); // sprite 1: CC + color 5
        let (sprites, owner) = capture_line(&context(&r, &vram, &palette), 2);
        assert_eq!(sprites.len(), 1);
        assert_eq!(sprites[0].combined, 1);
        assert_eq!(owner[30], 0, "CC dots outside the base belong to its group");
    }

    #[test]
    fn capture_changes_no_frame_pixels_or_status() {
        let mut plain = Vdp::default();
        let mut captured = Vdp::default();
        captured.set_enhanced_capture(true);
        let (r, vram, _) = g3_scene();
        for vdp in [&mut plain, &mut captured] {
            vdp.debug_load_vram(0, &vram).unwrap();
            for (index, value) in r.iter().enumerate().take(12) {
                vdp.write_register(index as u8, *value);
            }
            vdp.advance(CYCLES_PER_FRAME as u32 * 2);
        }
        assert_eq!(plain.completed_frame(), captured.completed_frame());
        assert_eq!(plain.status(0), captured.status(0));
        assert!(plain.enhanced_frame().is_none());
        let frame = captured.enhanced_frame().expect("captured field");
        assert_eq!(frame.number, captured.frames());
        let line = frame.lines[0].as_ref().expect("line 0");
        assert_eq!(line.tiles.len(), 32);
        assert_eq!(line.native.len(), 256);
    }
}
