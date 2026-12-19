use super::*;
fn register(vdp: &mut Vdp, index: u8, value: u8) {
    vdp.write(1, value);
    vdp.write(1, 0x80 | index);
}
#[test]
fn buffered_vram_reads_and_cancelled_control_latches() {
    let mut vdp = Vdp::default();
    vdp.write(1, 0x34);
    vdp.write(1, 0x52);
    vdp.write(0, 0xaa);
    vdp.advance(20);
    vdp.write(0, 0xbb);
    vdp.advance(20);
    vdp.write(1, 0x34);
    vdp.write(1, 0x12);
    vdp.advance(20); // Control-port read address requests a delayed prefetch.
    assert_eq!(vdp.read(0), 0xaa);
    vdp.advance(20);
    assert_eq!(vdp.read(0), 0xbb);
    vdp.write(1, 0xfe);
    vdp.read(1);
    register(&mut vdp, 7, 0x61);
    assert_eq!(vdp.registers[7], 0x61);
}
#[test]
fn blanking_toggles_and_vblank_irq_is_level_sensitive() {
    let mut vdp = Vdp::default();
    assert_ne!(vdp.status(2) & 0x40, 0);
    vdp.advance((70 * 228) as u32);
    assert_eq!(vdp.status(2) & 0x40, 0);
    vdp.advance((192 * 228) as u32);
    assert_ne!(vdp.status(0) & 0x80, 0);
    assert!(!vdp.irq());
    register(&mut vdp, 1, 0x20);
    assert!(vdp.irq());
    register(&mut vdp, 1, 0);
    assert!(!vdp.irq());
    register(&mut vdp, 1, 0x20);
    assert!(vdp.irq());
    assert_ne!(vdp.read(1) & 0x80, 0);
    assert!(!vdp.irq());
}
#[test]
fn text_output_comes_from_current_name_table_only() {
    let mut vdp = Vdp::default();
    register(&mut vdp, 1, 0x50);
    register(&mut vdp, 2, 6);
    vdp.vram[0x1800..0x1805].copy_from_slice(b"BASIC");
    assert!(vdp.text_screen().starts_with("BASIC\n"));
}
#[test]
fn indirect_palette_protocol_and_extended_address_rollover() {
    let mut vdp = Vdp::default();
    register(&mut vdp, 16, 15);
    vdp.write(2, 0x47);
    vdp.write(2, 6);
    assert_eq!(vdp.palette[15], 0x647);
    assert_eq!(vdp.registers[16], 0);
    register(&mut vdp, 17, 0x87);
    vdp.write(3, 0x31);
    vdp.write(3, 0x42);
    assert_eq!(vdp.registers[7], 0x42);
    assert_eq!(vdp.registers[17], 0x87);
    register(&mut vdp, 0, 4);
    register(&mut vdp, 14, 3);
    vdp.write(1, 0xff);
    vdp.write(1, 0x7f);
    vdp.write(0, 0xbc);
    vdp.advance(20);
    assert_eq!(vdp.vram[0xffff], 0xbc);
    assert_eq!(vdp.registers[14], 4);
}
#[test]
fn text_pixels_read_pattern_bits_and_palette() {
    let mut vdp = Vdp::default();
    register(&mut vdp, 1, 0x50);
    register(&mut vdp, 2, 6);
    register(&mut vdp, 4, 1);
    register(&mut vdp, 7, 0xf1);
    vdp.vram[0x1800] = b'A';
    vdp.vram[0x800 + usize::from(b'A') * 8] = 0x80;
    let (width, height, pixels) = vdp.render_rgb();
    assert_eq!((width, height), (256, 192));
    assert_eq!(&pixels[8 * 3..9 * 3], &[255, 255, 255]);
    assert_eq!(&pixels[9 * 3..10 * 3], &[0, 0, 0]);
    vdp.vram[0x800 + usize::from(b'A') * 8] = 0;
    assert_eq!(&vdp.render_rgb().2[8 * 3..9 * 3], &[0, 0, 0]);
}
#[test]
fn sprite_collision_requires_overlapping_opaque_pattern_pixels() {
    let mut vdp = Vdp::default();
    register(&mut vdp, 1, 0x40);
    register(&mut vdp, 5, 0x20);
    register(&mut vdp, 6, 1);
    vdp.vram[0x1000..0x1009].copy_from_slice(&[0, 10, 0, 15, 0, 10, 0, 15, 208]);
    vdp.vram[0x800] = 0x80;
    // Sprite status is evaluated when the scanned row completes.
    vdp.advance(72 * 228);
    assert_eq!(vdp.status(0) & 0x20, 0x20);
    assert_eq!((vdp.status(3), vdp.status(5)), (22, 9));
    vdp.read(1);
    assert_eq!(vdp.status(0) & 0x20, 0);
    vdp.advance(228);
    assert_eq!(vdp.status(0) & 0x20, 0);
}
#[test]
fn horizontal_irq_fires_at_line_match_and_read_clears_it() {
    let mut vdp = Vdp::default();
    register(&mut vdp, 0, 0x10);
    register(&mut vdp, 19, 5);
    vdp.advance(75 * 228);
    assert!(!vdp.irq());
    vdp.advance(228);
    assert!(vdp.irq());
    register(&mut vdp, 15, 1);
    assert_eq!(vdp.read(1), 5);
    assert!(!vdp.irq());
    assert_eq!(vdp.status(1), 4);
}
#[test]
fn debugger_vram_load_checks_bounds_before_any_write_and_never_resizes() {
    let mut vdp = Vdp::default();
    vdp.debug_load_vram(VRAM_BYTES - 1, &[0x7a]).unwrap();
    assert_eq!(vdp.vram()[VRAM_BYTES - 1], 0x7a);
    assert!(vdp.debug_load_vram(VRAM_BYTES - 1, &[1, 2]).is_err());
    assert!(vdp.debug_load_vram(usize::MAX, &[1, 2]).is_err());
    assert!(vdp.debug_load_vram(VRAM_BYTES + 1, &[]).is_err());
    assert_eq!(vdp.vram()[VRAM_BYTES - 1], 0x7a);
    assert_eq!(vdp.vram().len(), VRAM_BYTES);
    vdp.debug_load_vram(VRAM_BYTES, &[]).unwrap();
}
