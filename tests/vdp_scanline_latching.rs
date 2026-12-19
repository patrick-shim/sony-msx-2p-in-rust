//! Beam-ordered pixel contracts exercised through the public V9958 CPU ports.
//! Hardware measurements of BL/mode/SPD sampling in left erase:
//! https://github.com/openMSX/openMSX/issues/1310
//! https://github.com/openMSX/openMSX/commit/b34c13f9a293c5c9452eeb4907fbb8c806f42ac8
//! The tested phases are deliberately far from the measured latch and pixel
//! fetch boundaries. These tests do not prescribe subpixel or sprite-prefetch
//! timing, and expected colors do not call any rendering implementation helper.
use sony_msx::devices::vdp::{CYCLES_PER_FRAME, Vdp};

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const BLACK: [u8; 3] = [0, 0, 0];

fn register(vdp: &mut Vdp, index: u8, value: u8) {
    vdp.write(0x99, value);
    vdp.write(0x99, 0x80 | index);
}

fn palette(vdp: &mut Vdp, index: u8, grb: u16) {
    register(vdp, 16, index);
    vdp.write(0x9a, grb as u8);
    vdp.write(0x9a, (grb >> 8) as u8);
}

fn bitmap() -> Vdp {
    let mut vdp = Vdp::default();
    // SCREEN 5, 192 rows, no sprites, page zero, black backdrop.
    for (index, value) in [(0, 6), (1, 0x40), (2, 31), (7, 0), (8, 2)] {
        register(&mut vdp, index, value);
    }
    palette(&mut vdp, 0, 0);
    palette(&mut vdp, 1, 0x070);
    palette(&mut vdp, 2, 0x700);
    palette(&mut vdp, 3, 0x007);
    vdp.debug_load_vram(0, &vec![0x11; 192 * 128]).unwrap();
    vdp
}

fn phase(vdp: &mut Vdp, row: u64, t_states: u64) {
    // Unadjusted NTSC: 70 physical border rows precede active row zero.
    let target = (70 + row) * 228 + t_states;
    assert!(target >= vdp.cycles());
    vdp.advance((target - vdp.cycles()) as u32);
}

fn finish(vdp: &mut Vdp) {
    vdp.advance((CYCLES_PER_FRAME - vdp.cycles()) as u32);
}

fn pixel(vdp: &Vdp, x: usize, y: usize) -> [u8; 3] {
    let frame = vdp.completed_frame().expect("a complete first frame");
    frame.pixels[(y * frame.width + x) * 3..(y * frame.width + x) * 3 + 3]
        .try_into()
        .unwrap()
}

#[test]
fn early_left_border_blank_write_blanks_the_same_visible_row() {
    let mut vdp = bitmap();
    phase(&mut vdp, 0, 5);
    register(&mut vdp, 1, 0);
    finish(&mut vdp);
    for x in [0, 32, 128, 224, 255] {
        assert_eq!(pixel(&vdp, x, 0), BLACK, "row zero, x={x}");
        assert_eq!(pixel(&vdp, x, 1), BLACK, "row one, x={x}");
    }
}

#[test]
fn blank_write_after_left_erase_latch_preserves_current_row_even_before_active_pixels() {
    let mut vdp = bitmap();
    // The latch has passed, although the active display has not started yet.
    phase(&mut vdp, 0, 40);
    register(&mut vdp, 1, 0);
    finish(&mut vdp);
    for x in [0, 32, 128, 224, 255] {
        assert_eq!(pixel(&vdp, x, 0), RED, "row zero, x={x}");
        assert_eq!(pixel(&vdp, x, 1), BLACK, "row one, x={x}");
    }
}

#[test]
fn mode_write_before_left_erase_latch_changes_the_same_row_pixel_encoding() {
    let mut vdp = bitmap();
    phase(&mut vdp, 0, 5);
    register(&mut vdp, 0, 8); // SCREEN 6: 0x11 becomes black/red/black/red.
    finish(&mut vdp);
    assert_eq!(vdp.completed_frame().unwrap().width, 512);
    for y in [0, 1] {
        assert_eq!(pixel(&vdp, 64, y), BLACK);
        assert_eq!(pixel(&vdp, 65, y), RED);
    }
}

#[test]
fn mode_write_after_left_erase_latch_changes_only_the_following_row() {
    let mut vdp = bitmap();
    phase(&mut vdp, 0, 40);
    register(&mut vdp, 0, 8);
    finish(&mut vdp);
    assert_eq!(vdp.completed_frame().unwrap().width, 512);
    // The captured 256-dot first row expands into the mixed-width frame.
    assert_eq!(pixel(&vdp, 64, 0), RED);
    assert_eq!(pixel(&vdp, 65, 0), RED);
    assert_eq!(pixel(&vdp, 64, 1), BLACK);
    assert_eq!(pixel(&vdp, 65, 1), RED);
}

fn sprite_on_red_bitmap() -> Vdp {
    let mut vdp = bitmap();
    for (index, value) in [(8, 0), (11, 2), (5, 7), (6, 0x21)] {
        register(&mut vdp, index, value);
    }
    // One solid green sprite at x=40, starting at row zero (Y=255 wraps).
    vdp.debug_load_vram(0x10000, &[2; 16]).unwrap();
    vdp.debug_load_vram(0x10200, &[255, 40, 0, 0, 216, 0, 0, 0])
        .unwrap();
    vdp.debug_load_vram(0x10800, &[0xff; 8]).unwrap();
    vdp
}

#[test]
fn early_sprite_disable_blanks_the_sprite_in_the_same_row() {
    let mut vdp = sprite_on_red_bitmap();
    phase(&mut vdp, 0, 5);
    register(&mut vdp, 8, 2);
    finish(&mut vdp);
    assert_eq!(pixel(&vdp, 43, 0), RED);
    assert_eq!(pixel(&vdp, 43, 1), RED);
}

#[test]
fn sprite_disable_after_latch_preserves_current_row_and_disables_next_row() {
    let mut vdp = sprite_on_red_bitmap();
    phase(&mut vdp, 0, 40);
    register(&mut vdp, 8, 2);
    finish(&mut vdp);
    assert_eq!(pixel(&vdp, 43, 0), GREEN);
    assert_eq!(pixel(&vdp, 43, 1), RED);
}

#[test]
fn visible_palette_write_preserves_scanned_left_pixels_and_changes_right_pixels() {
    let mut vdp = bitmap();
    phase(&mut vdp, 0, 128);
    palette(&mut vdp, 1, 0x700);
    finish(&mut vdp);
    assert_eq!(pixel(&vdp, 32, 0), RED);
    assert_eq!(pixel(&vdp, 224, 0), GREEN);
    assert_eq!(pixel(&vdp, 32, 1), GREEN);
}

#[test]
fn visible_page_write_preserves_scanned_left_pixels_and_changes_right_pixels() {
    let mut vdp = bitmap();
    vdp.debug_load_vram(0x8000, &vec![0x22; 192 * 128]).unwrap();
    phase(&mut vdp, 0, 128);
    register(&mut vdp, 2, 63); // SCREEN 5 page one.
    finish(&mut vdp);
    assert_eq!(pixel(&vdp, 32, 0), RED);
    assert_eq!(pixel(&vdp, 224, 0), GREEN);
    assert_eq!(pixel(&vdp, 32, 1), GREEN);
}

fn three_colored_rows() -> Vdp {
    let mut vdp = bitmap();
    vdp.debug_load_vram(128, &[0x22; 128]).unwrap();
    vdp.debug_load_vram(256, &[0x33; 128]).unwrap();
    vdp
}

#[test]
fn visible_scroll_write_preserves_left_pixels_but_changes_the_remaining_row() {
    let mut vdp = three_colored_rows();
    phase(&mut vdp, 0, 128);
    register(&mut vdp, 23, 1);
    finish(&mut vdp);
    assert_eq!(pixel(&vdp, 32, 0), RED);
    assert_eq!(pixel(&vdp, 224, 0), GREEN);
    assert_eq!(pixel(&vdp, 32, 1), BLUE);
}

#[test]
fn scroll_write_after_active_display_cannot_repaint_the_finished_row() {
    let mut vdp = three_colored_rows();
    phase(&mut vdp, 0, 218);
    register(&mut vdp, 23, 1);
    finish(&mut vdp);
    for x in [0, 32, 128, 224, 255] {
        assert_eq!(pixel(&vdp, x, 0), RED, "finished row zero, x={x}");
        assert_eq!(pixel(&vdp, x, 1), BLUE, "new scroll on row one, x={x}");
    }
}
