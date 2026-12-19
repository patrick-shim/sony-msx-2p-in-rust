//! Synthetic V9958 split regressions, independent of commercial game assets.
//! Grounding: https://map.grauw.nl/articles/split_guide.php (measured FH and
//! late mode/BL changes) and the Yamaha display/interrupt registers.
use sony_msx::devices::vdp::{CYCLES_PER_FRAME, Vdp};

fn register(vdp: &mut Vdp, index: u8, value: u8) {
    vdp.write(0x99, value);
    vdp.write(0x99, 0x80 | index);
}
fn bitmap() -> Vdp {
    let mut vdp = Vdp::default();
    for (index, value) in [(0, 6), (1, 0x40), (2, 31), (8, 2), (16, 1)] {
        register(&mut vdp, index, value);
    }
    vdp.write(0x9a, 0x70);
    vdp.write(0x9a, 0); // Palette1 red.
    vdp.debug_load_vram(0, &vec![0x11; 192 * 128]).unwrap();
    vdp
}
#[test]
fn blank_writes_preserve_the_current_row_and_only_change_the_following_row() {
    let mut vdp = bitmap();
    vdp.advance(70 * 228 + 170); // Late in active row0.
    register(&mut vdp, 1, 0);
    vdp.advance(228); // Same phase late in row1, which must remain blank.
    register(&mut vdp, 1, 0x40);
    vdp.advance((CYCLES_PER_FRAME - vdp.cycles()) as u32);
    let frame = vdp.completed_frame().unwrap();
    assert_eq!((frame.width, frame.height), (256, 192));
    assert!(
        frame.pixels[..256 * 3]
            .as_chunks::<3>()
            .0
            .iter()
            .all(|pixel| pixel == &[255, 0, 0])
    );
    assert!(frame.pixels[256 * 3..512 * 3].iter().all(|byte| *byte == 0));
    assert!(
        frame.pixels[512 * 3..768 * 3]
            .as_chunks::<3>()
            .0
            .iter()
            .all(|pixel| pixel == &[255, 0, 0])
    );
}
#[test]
fn late_mode_writes_do_not_reinterpret_pixels_in_the_row_already_being_scanned() {
    let mut vdp = bitmap();
    vdp.advance(70 * 228 + 170);
    register(&mut vdp, 0, 8); // G4 -> G5, 256 ->512 pixels.
    vdp.advance((CYCLES_PER_FRAME - vdp.cycles()) as u32);
    let frame = vdp.completed_frame().unwrap();
    assert_eq!((frame.width, frame.height), (512, 192));
    assert!(
        frame.pixels[..512 * 3]
            .as_chunks::<3>()
            .0
            .iter()
            .all(|pixel| pixel == &[255, 0, 0])
    );
    assert_eq!(
        &frame.pixels[512 * 3..512 * 3 + 12],
        &[0, 0, 0, 255, 0, 0, 0, 0, 0, 255, 0, 0]
    );
}
#[test]
fn line_irq_follows_the_programmed_line_and_compensates_vertical_scroll() {
    let mut vdp = Vdp::default();
    for (index, value) in [(0, 0x10), (9, 0x80), (19, 220), (23, 208)] {
        register(&mut vdp, index, value);
    }
    // 212-line picture starts at physical50. R19-R23=12, FH starts row13.
    vdp.advance(63 * 228 - 1);
    assert!(!vdp.irq());
    vdp.advance(1);
    assert!(vdp.irq());
    assert_eq!(vdp.status(1) & 1, 1);
}
#[test]
fn border_line_interrupts_are_not_clipped_to_the_active_192_or_212_rows() {
    for lines in [192, 212] {
        for selected in [220u8, 255] {
            let mut vdp = Vdp::default();
            register(&mut vdp, 0, 0x10);
            register(&mut vdp, 9, if lines == 212 { 0x80 } else { 0 });
            register(&mut vdp, 19, selected);
            let absolute = (262 - lines + u64::from(selected) + 1) % 262;
            vdp.advance((absolute * 228 - 1) as u32);
            assert_eq!(vdp.status(2) & 0x40, 0x40);
            assert!(!vdp.irq());
            vdp.advance(1);
            assert!(vdp.irq(), "border IRQ line{selected}, height{lines}");
        }
    }
}
#[test]
fn disabled_line_irq_still_exposes_one_line_fh_and_status_read_acknowledges_it() {
    let mut vdp = Vdp::default();
    register(&mut vdp, 19, 5);
    vdp.advance(76 * 228);
    assert!(!vdp.irq());
    assert_eq!(vdp.status(1) & 1, 1);
    register(&mut vdp, 15, 1);
    assert_eq!(vdp.read(0x99) & 1, 1);
    assert_eq!(vdp.status(1) & 1, 0);

    let mut vdp = Vdp::default();
    register(&mut vdp, 0, 0x10);
    register(&mut vdp, 19, 5);
    vdp.advance(76 * 228);
    register(&mut vdp, 0, 0);
    assert!(!vdp.irq());
    assert_eq!(vdp.status(1) & 1, 1);
    register(&mut vdp, 0, 0x10);
    assert!(
        vdp.irq(),
        "IE1 gates the line without erasing FH immediately"
    );
    register(&mut vdp, 0, 0);
    vdp.advance(228);
    assert_eq!(vdp.status(1) & 1, 0);
}

#[test]
fn cpu_vram_writes_change_future_pixels_without_repainting_passed_pixels() {
    let mut vdp = bitmap();
    vdp.advance(70 * 228 + 128); // Beam has passed x0, but not x200.
    for address in [0u8, 100] {
        vdp.write(0x99, address);
        vdp.write(0x99, 0x40);
        vdp.write(0x98, 0x00); // Change two red pixels to black.
        assert_eq!(vdp.vram()[usize::from(address)], 0x11);
        // CPU requests commit only at an allocated slot. Waiting between the
        // writes avoids overwriting the one-entry request latch; both slots
        // still precede the beam reaching x200 in this SPD-off scanline.
        vdp.advance(20);
        assert_eq!(vdp.vram()[usize::from(address)], 0);
    }
    vdp.advance((CYCLES_PER_FRAME - vdp.cycles()) as u32);
    let frame = vdp.completed_frame().unwrap();
    assert_eq!(&frame.pixels[..6], &[255, 0, 0, 255, 0, 0]);
    assert_eq!(&frame.pixels[200 * 3..202 * 3], &[0; 6]);
    assert_eq!(vdp.vram()[0], 0);
    assert_eq!(vdp.vram()[100], 0);
}

#[test]
fn raster_latches_and_pixel_spans_do_not_depend_on_advance_chunk_sizes() {
    fn advance_to(vdp: &mut Vdp, target: u64, limit: u32) {
        while vdp.cycles() < target {
            vdp.advance((target - vdp.cycles()).min(u64::from(limit)) as u32);
        }
    }
    let mut coarse = bitmap();
    let mut fine = bitmap();
    for (vdp, limit) in [(&mut coarse, u32::MAX), (&mut fine, 1)] {
        let mut bytes = vec![0x11; 192 * 128];
        for row in (1..192).step_by(2) {
            bytes[row * 128..(row + 1) * 128].fill(0);
        }
        vdp.debug_load_vram(0, &bytes).unwrap();
        for (time, index, value) in [
            (70 * 228 + 5, 1, 0),
            (70 * 228 + 45, 1, 0x40),
            (71 * 228 + 128, 23, 1),
            (72 * 228 + 218, 23, 2),
        ] {
            advance_to(vdp, time, limit);
            register(vdp, index, value);
        }
        advance_to(vdp, CYCLES_PER_FRAME, limit);
    }
    assert_eq!(coarse.completed_frame(), fine.completed_frame());
    assert_eq!(coarse.registers(), fine.registers());
    for index in 0..10 {
        assert_eq!(coarse.status(index), fine.status(index));
    }
}
