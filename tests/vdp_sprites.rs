//! Sprite contracts exercised through public register/palette ports, snapshot
//! RGB output and beam-captured completed frames. VRAM scene fixtures are seeded
//! explicitly; zero-time port uploads would overrun the real CPU request latch.
//! Expected RGB values are independent constants, not renderer color helpers.
use sony_msx::devices::vdp::{CYCLES_PER_FRAME, CYCLES_PER_LINE, Vdp, mode::DisplayMode};

fn register(vdp: &mut Vdp, index: u8, value: u8) {
    vdp.write(0x99, value);
    vdp.write(0x99, 0x80 | index);
}
fn palette(vdp: &mut Vdp, index: u8, grb: u16) {
    register(vdp, 16, index);
    vdp.write(0x9a, grb as u8);
    vdp.write(0x9a, (grb >> 8) as u8);
}
fn vram(vdp: &mut Vdp, logical: usize, bytes: &[u8]) {
    // G6/G7 alternate CPU-addressed bytes between the two physical 64 KiB
    // planes. Seed that documented layout without advancing a raster fixture.
    let planar = matches!(
        vdp.display_mode(),
        DisplayMode::Graphic6 | DisplayMode::Graphic7
    );
    for (offset, &byte) in bytes.iter().enumerate() {
        let address = logical + offset;
        let physical = if planar {
            (address >> 1) | ((address & 1) << 16)
        } else {
            address
        };
        vdp.debug_load_vram(physical, &[byte]).unwrap();
    }
}
fn status(vdp: &mut Vdp, index: u8) -> u8 {
    register(vdp, 15, index);
    vdp.read(0x99)
}
fn pixel(bytes: &[u8], width: usize, x: usize, y: usize) -> [u8; 3] {
    bytes[(y * width + x) * 3..(y * width + x) * 3 + 3]
        .try_into()
        .unwrap()
}

struct Scene {
    vdp: Vdp,
    mode2: bool,
}
impl Scene {
    fn new(reg0: u8, mode2: bool) -> Self {
        let mut vdp = Vdp::default();
        register(&mut vdp, 0, reg0);
        register(&mut vdp, 1, 0x40);
        register(&mut vdp, 7, 0);
        register(&mut vdp, 11, 2);
        register(&mut vdp, 5, if mode2 { 7 } else { 0 });
        register(&mut vdp, 6, 0x21);
        for (index, color) in [0x000, 0x070, 0x700, 0x007, 0x770, 0x707, 0x077, 0x777]
            .into_iter()
            .enumerate()
        {
            palette(&mut vdp, index as u8, color);
        }
        vram(
            &mut vdp,
            if mode2 { 0x10200 } else { 0x10000 },
            &[if mode2 { 216 } else { 208 }],
        );
        Self { vdp, mode2 }
    }
    fn sprite(&mut self, index: usize, y: u8, x: u8, attributes: u8) {
        let sat = if self.mode2 { 0x10200 } else { 0x10000 };
        vram(&mut self.vdp, sat + index * 4, &[y, x, 0, attributes]);
        if self.mode2 {
            vram(&mut self.vdp, 0x10000 + index * 16, &[attributes; 16]);
        }
        if index < 31 {
            vram(
                &mut self.vdp,
                sat + (index + 1) * 4,
                &[if self.mode2 { 216 } else { 208 }],
            );
        }
    }
    fn pattern(&mut self, bytes: &[u8]) {
        vram(&mut self.vdp, 0x10800, bytes);
    }
    fn scan_through(&mut self, y: usize) {
        // NTSC, 192-line picture, unadjusted: 70 blank lines then the picture.
        let end = (70 + y as u64 + 1) * CYCLES_PER_LINE;
        assert!(end >= self.vdp.cycles());
        self.vdp.advance((end - self.vdp.cycles()) as u32);
    }
    fn finish_frame(&mut self) {
        self.vdp
            .advance((CYCLES_PER_FRAME - self.vdp.cycles()) as u32);
    }
}

#[test]
fn screen6_sprite_nibble_splits_into_two_different_512_dot_palette_pixels() {
    let mut scene = Scene::new(8, true);
    scene.sprite(0, 0, 20, 0x0b);
    scene.pattern(&[0x80]);
    let (width, height, rgb) = scene.vdp.render_rgb();
    assert_eq!((width, height), (512, 192));
    assert_eq!(pixel(&rgb, width, 40, 1), [0, 255, 0]);
    assert_eq!(pixel(&rgb, width, 41, 1), [0, 0, 255]);
    assert_eq!(pixel(&rgb, width, 42, 1), [0, 0, 0]);
    scene.finish_frame();
    let frame = scene.vdp.completed_frame().unwrap();
    assert_eq!((frame.width, frame.height), (512, 192));
    assert_eq!(pixel(&frame.pixels, frame.width, 40, 1), [0, 255, 0]);
    assert_eq!(pixel(&frame.pixels, frame.width, 41, 1), [0, 0, 255]);
}

#[test]
fn screen7_doubles_sprite_pixels_and_clips_at_the_256_sprite_coordinate_boundary() {
    let mut scene = Scene::new(10, true);
    scene.sprite(0, 0, 255, 1);
    scene.pattern(&[0xff]);
    let (width, _, rgb) = scene.vdp.render_rgb();
    assert_eq!(width, 512);
    assert_eq!(pixel(&rgb, width, 509, 1), [0, 0, 0]);
    assert_eq!(pixel(&rgb, width, 510, 1), [255, 0, 0]);
    assert_eq!(pixel(&rgb, width, 511, 1), [255, 0, 0]);
}

#[test]
fn screen8_uses_fixed_sprite_colors_but_yjk_and_yae_use_the_programmable_palette() {
    let mut scene = Scene::new(14, true);
    scene.sprite(0, 0, 20, 2);
    scene.pattern(&[0x80]);
    let (width, _, fixed) = scene.vdp.render_rgb();
    // Manual's fixed G7 sprite color2 is GRB333=030, not writable palette2.
    assert_eq!(pixel(&fixed, width, 20, 1), [107, 0, 0]);
    palette(&mut scene.vdp, 2, 0x007);
    assert_eq!(pixel(&scene.vdp.render_rgb().2, width, 20, 1), [107, 0, 0]);
    for features in [8, 24] {
        register(&mut scene.vdp, 25, features);
        let (width, _, yjk) = scene.vdp.render_rgb();
        assert_eq!(width, 256);
        assert_eq!(pixel(&yjk, width, 20, 1), [0, 0, 255]);
    }
}

#[test]
fn tp_zero_color_and_zero_pattern_bits_remain_distinct_after_rgb_composition() {
    let mut scene = Scene::new(6, true);
    palette(&mut scene.vdp, 0, 0x077); // magenta, different from green bitmap.
    scene.sprite(0, 0, 20, 0);
    scene.pattern(&[0x80]);
    vram(&mut scene.vdp, 128 + 10, &[0x22]);
    let (width, _, rgb) = scene.vdp.render_rgb();
    assert_eq!(pixel(&rgb, width, 20, 1), [0, 255, 0]);
    register(&mut scene.vdp, 8, 0x20);
    let (_, _, rgb) = scene.vdp.render_rgb();
    assert_eq!(pixel(&rgb, width, 20, 1), [255, 0, 255]);
    assert_eq!(pixel(&rgb, width, 21, 1), [0, 255, 0]);
}

#[test]
fn first_display_line_wraps_y255_and_snapshot_rendering_does_not_latch_collision() {
    for (reg0, mode2) in [(0, false), (6, true)] {
        let mut scene = Scene::new(reg0, mode2);
        scene.sprite(0, 255, 20, 1);
        scene.sprite(1, 255, 20, 2);
        scene.pattern(&[0x80]);
        let (width, _, rgb) = scene.vdp.render_rgb();
        assert_eq!(pixel(&rgb, width, 20, 0), [255, 0, 0]);
        assert_eq!(scene.vdp.status(0) & 0x20, 0);
        scene.scan_through(0);
        assert_eq!(scene.vdp.status(0) & 0x20, 0x20);
        assert_eq!(status(&mut scene.vdp, 3), 32);
        assert_eq!(status(&mut scene.vdp, 5), 8);
        assert_eq!(scene.vdp.status(3), 0);
        assert_eq!(scene.vdp.status(5), 0);
        assert_eq!(scene.vdp.status(0) & 0x20, 0x20);
        assert_eq!(status(&mut scene.vdp, 0) & 0x20, 0x20);
        assert_eq!(scene.vdp.status(0) & 0x20, 0);
    }
}

#[test]
fn sprite_collision_and_overflow_read_clear_then_relatch_only_on_a_new_scanned_line() {
    for (reg0, mode2, limit) in [(0, false, 4), (6, true, 8)] {
        let mut scene = Scene::new(reg0, mode2);
        for index in 0..=limit {
            scene.sprite(index, 0, 20, 1);
        }
        scene.pattern(&[0x80, 0x80]);
        scene.scan_through(1);
        assert_eq!(status(&mut scene.vdp, 0) & 0x7f, 0x60 | limit as u8);
        assert_eq!(scene.vdp.status(0), limit as u8);
        scene.vdp.render_rgb();
        assert_eq!(scene.vdp.status(0), limit as u8);
        scene.scan_through(2);
        assert_eq!(scene.vdp.status(0) & 0x7f, 0x60 | limit as u8);
        assert_eq!(status(&mut scene.vdp, 3), 32);
        assert_eq!(status(&mut scene.vdp, 5), 10);
    }
}

#[test]
fn completed_frame_keeps_the_palette_and_position_from_already_scanned_rows() {
    let mut scene = Scene::new(6, true);
    scene.sprite(0, 0, 20, 1);
    scene.pattern(&[0x80, 0x80]);
    scene.scan_through(1);
    palette(&mut scene.vdp, 1, 0x007); // future sprite rows become blue.
    scene.sprite(0, 0, 40, 1);
    scene.finish_frame();
    let completed = scene.vdp.completed_frame().unwrap();
    assert_eq!(
        pixel(&completed.pixels, completed.width, 20, 1),
        [255, 0, 0]
    );
    assert_eq!(pixel(&completed.pixels, completed.width, 40, 1), [0, 0, 0]);
    assert_eq!(pixel(&completed.pixels, completed.width, 20, 2), [0, 0, 0]);
    assert_eq!(
        pixel(&completed.pixels, completed.width, 40, 2),
        [0, 0, 255]
    );
    let (width, _, snapshot) = scene.vdp.render_rgb();
    assert_eq!(pixel(&snapshot, width, 20, 1), [0, 0, 0]);
    assert_eq!(pixel(&snapshot, width, 40, 1), [0, 0, 255]);
}

#[test]
fn background_horizontal_scroll_never_moves_sprites_but_display_adjust_moves_both() {
    let mut scene = Scene::new(6, true);
    scene.sprite(0, 0, 20, 1);
    scene.pattern(&[0x80]);
    register(&mut scene.vdp, 26, 23);
    register(&mut scene.vdp, 27, 7);
    let (width, _, rgb) = scene.vdp.render_rgb();
    assert_eq!(pixel(&rgb, width, 20, 1), [255, 0, 0]);
    register(&mut scene.vdp, 18, 0x0f); // signed -1 => one dot right.
    let (_, _, adjusted) = scene.vdp.render_rgb();
    assert_eq!(pixel(&adjusted, width, 20, 1), [0, 0, 0]);
    assert_eq!(pixel(&adjusted, width, 21, 1), [255, 0, 0]);
}

#[test]
fn left_mask_is_applied_after_display_adjust_in_final_screen_coordinates() {
    let mut scene = Scene::new(6, true);
    scene.sprite(0, 0, 7, 1);
    scene.pattern(&[0x80]);
    register(&mut scene.vdp, 18, 0x0f); // logical x7 becomes visible canvas x8.
    register(&mut scene.vdp, 25, 2);
    let (width, _, rgb) = scene.vdp.render_rgb();
    assert_eq!(pixel(&rgb, width, 7, 1), [0, 0, 0]);
    assert_eq!(pixel(&rgb, width, 8, 1), [255, 0, 0]);
}
