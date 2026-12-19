//! Beam-order and diagnostics contracts beyond frozen framebuffer conversion.
use sony_msx::devices::vdp::{CYCLES_PER_FRAME, CYCLES_PER_LINE, Vdp, trace::GraphicsTraceConfig};

fn register(vdp: &mut Vdp, index: u8, value: u8) {
    vdp.write(0x99, value);
    vdp.write(0x99, 0x80 | index);
}
fn palette(vdp: &mut Vdp, index: u8, color: u16) {
    register(vdp, 16, index);
    vdp.write(0x9a, color as u8);
    vdp.write(0x9a, (color >> 8) as u8);
}
fn bitmap(vdp: &mut Vdp) {
    register(vdp, 0, 6);
    register(vdp, 1, 0x60);
    register(vdp, 2, 31);
    register(vdp, 8, 2);
    palette(vdp, 1, 0x070);
    palette(vdp, 2, 0x700);
}

#[test]
fn a_command_cannot_repaint_a_row_the_beam_already_completed() {
    let mut vdp = Vdp::default();
    bitmap(&mut vdp);
    vdp.debug_load_vram(0, &[0x11; 128]).unwrap();
    vdp.advance((71 * CYCLES_PER_LINE) as u32);
    // HMMV repaints the already-scanned first row green, one real byte at a time.
    for (index, value) in [
        (36, 0),
        (37, 0),
        (38, 0),
        (39, 0),
        (40, 0),
        (41, 1),
        (42, 1),
        (43, 0),
        (44, 0x22),
        (45, 0),
        (46, 0xc0),
    ] {
        register(&mut vdp, index, value);
    }
    vdp.advance((CYCLES_PER_FRAME - vdp.cycles()) as u32);
    assert_eq!(vdp.status(2) & 1, 0);
    let frozen = vdp.render_rgb();
    let captured = vdp.completed_frame().unwrap();
    assert_eq!(&frozen.2[..3], &[0, 255, 0]);
    assert_eq!(&captured.pixels[..3], &[255, 0, 0]);
}

#[test]
fn line_irq_can_be_acknowledged_and_rearmed_within_one_frame() {
    let mut vdp = Vdp::default();
    register(&mut vdp, 0, 0x10);
    register(&mut vdp, 19, 3);
    vdp.advance(74 * 228);
    assert!(vdp.irq());
    register(&mut vdp, 15, 1);
    assert_eq!(vdp.read(0x99) & 1, 1);
    assert!(!vdp.irq());
    register(&mut vdp, 19, 7);
    vdp.advance(4 * 228);
    assert!(vdp.irq());
    register(&mut vdp, 0, 0);
    assert!(!vdp.irq());
    vdp.advance(228); // With IE1 off, FH expires at the next line boundary.
    register(&mut vdp, 0, 0x10);
    assert!(!vdp.irq());
}

#[test]
fn pal_and_interlace_change_field_geometry_and_status_independently_of_cpu_speed() {
    let mut vdp = Vdp::default();
    register(&mut vdp, 9, 0x8e);
    vdp.advance(312 * 228);
    assert_eq!(vdp.frames(), 0);
    assert_eq!(vdp.status(2) & 2, 0);
    vdp.advance(228);
    assert_eq!(vdp.frames(), 1);
    assert_eq!(vdp.status(2) & 2, 2);
    assert_eq!(vdp.completed_frame().unwrap().height, 424);
    let snapshot = vdp.render_rgb();
    assert_eq!(snapshot.1, 424);
}

#[test]
fn graphics_tracing_is_bounded_and_observational_even_with_command_and_status_side_effects() {
    let mut plain = Vdp::default();
    let mut traced = Vdp::default();
    traced.set_graphics_trace(Some(GraphicsTraceConfig {
        max_events: 30,
        vram_writes: true,
        scanlines: true,
        ..Default::default()
    }));
    for vdp in [&mut plain, &mut traced] {
        bitmap(vdp);
        for (index, value) in [(36, 0), (38, 0), (40, 16), (42, 8), (44, 0x12), (46, 0xc0)] {
            register(vdp, index, value);
        }
        for _ in 0..600 {
            vdp.advance(228);
            register(vdp, 15, 0);
            let _ = vdp.read(0x99);
        }
    }
    assert_eq!(plain.vram(), traced.vram());
    assert_eq!(plain.registers(), traced.registers());
    assert_eq!(plain.palette(), traced.palette());
    assert_eq!(plain.cycles(), traced.cycles());
    assert_eq!(plain.command_snapshot(), traced.command_snapshot());
    assert_eq!(plain.completed_frame(), traced.completed_frame());
    for status in 0..10 {
        assert_eq!(plain.status(status), traced.status(status));
    }
    assert_eq!(traced.graphics_trace().unwrap().events().len(), 30);
    assert!(traced.graphics_trace().unwrap().dropped() > 0);
    traced.set_graphics_trace(None);
    assert!(traced.graphics_trace().is_none());
}

#[test]
fn indirect_self_pointer_is_ignored_and_palette_reselection_discards_half_a_pair() {
    let mut vdp = Vdp::default();
    register(&mut vdp, 17, 17);
    vdp.write(0x9b, 0xff);
    assert_eq!(vdp.registers()[17], 18);
    register(&mut vdp, 16, 3);
    vdp.write(0x9a, 0x77);
    register(&mut vdp, 16, 4);
    vdp.write(0x9a, 0x01);
    vdp.write(0x9a, 0x02);
    assert_eq!(vdp.palette()[4], 0x201);
    assert_ne!(vdp.palette()[3], 0x277);
}
