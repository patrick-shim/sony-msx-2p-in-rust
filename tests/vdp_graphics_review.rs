//! Independent graphics scheduling, capture and diagnostic invariants.
use sony_msx::devices::vdp::{
    CYCLES_PER_FRAME, CYCLES_PER_LINE, Vdp,
    frame::FrameAccumulator,
    trace::{Event, GraphicsTrace, GraphicsTraceConfig},
};

fn pixel(bytes: &[u8], width: usize, x: usize, y: usize) -> [u8; 3] {
    bytes[(y * width + x) * 3..(y * width + x) * 3 + 3]
        .try_into()
        .unwrap()
}
fn register(vdp: &mut Vdp, index: u8, value: u8) {
    vdp.write(0x99, value);
    vdp.write(0x99, index | 0x80);
}

#[test]
fn retained_wide_interlace_field_is_not_downsampled_by_a_new_narrow_field() {
    let mut frame = FrameAccumulator::default();
    let alternating: Vec<_> = (0..512)
        .map(|x| if x & 1 == 0 { [255, 0, 0] } else { [0, 0, 255] })
        .collect();
    frame.record(0, false, true, alternating, 192);
    frame.seal(1, false, [0; 3]);
    frame.record(0, true, true, vec![[0, 255, 0]; 256], 192);
    frame.seal(2, true, [0; 3]);
    let woven = frame.completed().unwrap();
    assert_eq!(woven.width, 512);
    assert_eq!(pixel(&woven.pixels, woven.width, 0, 0), [255, 0, 0]);
    assert_eq!(pixel(&woven.pixels, woven.width, 1, 0), [0, 0, 255]);
    assert_eq!(pixel(&woven.pixels, woven.width, 511, 1), [0, 255, 0]);
}

#[test]
fn interlace_height_carries_the_opposite_field_and_expires_its_own_old_tail() {
    let mut frame = FrameAccumulator::default();
    frame.record(0, false, true, vec![[255, 0, 0]; 256], 212);
    frame.record(211, false, true, vec![[255, 0, 255]; 256], 212);
    frame.seal(1, false, [0; 3]);
    assert_eq!(frame.completed().unwrap().height, 424);
    frame.record(0, true, true, vec![[0, 255, 0]; 256], 192);
    frame.seal(2, true, [0; 3]);
    let mixed = frame.completed().unwrap();
    assert_eq!(mixed.height, 424);
    assert_eq!(pixel(&mixed.pixels, mixed.width, 0, 422), [255, 0, 255]);
    // On the next even field the old 212-line even picture expires. The
    // opposite odd field and this new even field are now both 192 lines tall.
    frame.record(0, false, true, vec![[0, 0, 255]; 256], 192);
    frame.seal(3, false, [0; 3]);
    let short = frame.completed().unwrap();
    assert_eq!(short.height, 384);
    assert_eq!(pixel(&short.pixels, short.width, 0, 0), [0, 0, 255]);
    assert_eq!(pixel(&short.pixels, short.width, 0, 1), [0, 255, 0]);
}

#[test]
fn progressive_frames_do_not_reuse_pixels_from_an_older_geometry() {
    let mut frame = FrameAccumulator::default();
    frame.record(0, false, false, vec![[255, 0, 0]; 512], 212);
    frame.record(211, false, false, vec![[255, 0, 255]; 512], 212);
    frame.seal(1, false, [0; 3]);
    frame.record(0, true, false, vec![[0, 255, 0]; 256], 192);
    frame.seal(2, true, [1, 2, 3]);
    let current = frame.completed().unwrap();
    assert_eq!((current.width, current.height), (256, 192));
    assert_eq!(pixel(&current.pixels, current.width, 0, 0), [0, 255, 0]);
    assert_eq!(pixel(&current.pixels, current.width, 0, 191), [1, 2, 3]);
}

#[test]
fn graphics_trace_window_is_half_open_and_filtered_events_do_not_consume_the_cap() {
    let mut vdp = Vdp::default();
    vdp.set_graphics_trace(Some(GraphicsTraceConfig {
        start_cycle: 300,
        end_cycle: Some(500),
        max_events: 2,
        vram_writes: false,
        scanlines: false,
    }));
    vdp.advance(299);
    register(&mut vdp, 7, 1); // before the window
    vdp.advance(1);
    register(&mut vdp, 7, 2); // inclusive start
    vdp.advance(1);
    register(&mut vdp, 7, 3);
    vdp.write(0x98, 0xa7); // excluded event class, even at the cap
    vdp.advance(99);
    register(&mut vdp, 7, 4); // one dropped event inside the window
    vdp.advance(100);
    register(&mut vdp, 7, 5); // exclusive end
    let trace = vdp.graphics_trace().unwrap();
    assert_eq!(trace.events().len(), 2);
    assert_eq!(trace.events()[0].cycle, 300);
    assert_eq!(trace.events()[1].cycle, 301);
    assert_eq!(trace.dropped(), 1);
    assert!(
        trace
            .events()
            .iter()
            .all(|entry| matches!(entry.event, Event::Register { register: 7, .. }))
    );
}

#[test]
fn zero_trace_capacity_is_a_valid_all_dropped_capture_without_hidden_allocation_growth() {
    let mut trace = GraphicsTrace::new(GraphicsTraceConfig {
        max_events: 0,
        ..Default::default()
    });
    for cycle in 0..1000 {
        trace.record(
            cycle,
            Event::StatusRead {
                register: 2,
                value: 0,
            },
        );
    }
    trace.record(1000, Event::Scanline { line: 0 });
    trace.record(
        1000,
        Event::VramWrite {
            physical_address: 0,
            value: 1,
        },
    );
    assert!(trace.events().is_empty());
    assert_eq!(trace.dropped(), 1000);
}

#[test]
fn enabling_graphics_capture_does_not_change_ports_irq_or_captured_frame_pixels() {
    let mut plain = Vdp::default();
    let mut traced = Vdp::default();
    traced.set_graphics_trace(Some(GraphicsTraceConfig {
        max_events: 12,
        vram_writes: true,
        scanlines: true,
        ..Default::default()
    }));
    for vdp in [&mut plain, &mut traced] {
        register(vdp, 1, 0x60);
        register(vdp, 7, 0xf1);
        register(vdp, 15, 2);
        vdp.advance(CYCLES_PER_FRAME as u32);
        vdp.write(0x98, 0xa5);
        vdp.advance(85);
        vdp.read(0x99);
    }
    assert_eq!(plain.vram(), traced.vram());
    assert_eq!(plain.registers(), traced.registers());
    assert_eq!(plain.palette(), traced.palette());
    assert_eq!(plain.cycles(), traced.cycles());
    assert_eq!(plain.frames(), traced.frames());
    assert_eq!(plain.irq(), traced.irq());
    assert_eq!(plain.completed_frame(), traced.completed_frame());
    for index in 0..10 {
        assert_eq!(plain.status(index), traced.status(index));
    }
    assert!(plain.graphics_trace().is_none());
    assert_eq!(traced.graphics_trace().unwrap().events().len(), 12);
    assert!(traced.graphics_trace().unwrap().dropped() > 0);
    traced.set_graphics_trace(None);
    assert!(traced.graphics_trace().is_none());
}

#[test]
fn a_mid_picture_vertical_adjust_moves_future_line_irq_and_vblank_edges() {
    let mut vdp = Vdp::default();
    register(&mut vdp, 0, 0x10);
    register(&mut vdp, 1, 0x20);
    register(&mut vdp, 19, 100);
    vdp.advance((100 * CYCLES_PER_LINE) as u32);
    register(&mut vdp, 18, 0x20); // up2: active start68, IRQ after line100, end260
    let irq_at = 169 * CYCLES_PER_LINE;
    vdp.advance((irq_at - 1 - vdp.cycles()) as u32);
    assert!(!vdp.irq());
    vdp.advance(1);
    assert!(vdp.irq());
    register(&mut vdp, 15, 1);
    assert_eq!(vdp.read(0x99) & 1, 1);
    assert!(!vdp.irq());
    let blank_at = 260 * CYCLES_PER_LINE;
    vdp.advance((blank_at - 1 - vdp.cycles()) as u32);
    assert_eq!(vdp.status(0) & 128, 0);
    vdp.advance(1);
    assert_eq!(vdp.status(0) & 128, 128);
    assert!(vdp.irq());
    register(&mut vdp, 15, 0);
    assert_eq!(vdp.read(0x99) & 128, 128);
    assert!(!vdp.irq());
}

#[test]
fn cli_rejects_invalid_graphics_trace_windows_limits_and_unbound_detail_flags() {
    for arguments in [
        vec![
            "boot",
            "--vdp-trace-start-cycle",
            "20",
            "--vdp-trace-end-cycle",
            "20",
        ],
        vec!["boot", "--vdp-trace-limit", "1000001"],
        vec!["boot", "--vdp-trace-lines"],
        vec!["boot", "--vdp-trace-vram"],
    ] {
        let result = std::process::Command::new(env!("CARGO_BIN_EXE_sony-msx"))
            .args(&arguments)
            .output()
            .unwrap();
        assert!(!result.status.success(), "{arguments:?}");
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(
            !error.contains("boot: Sony"),
            "parser must fail before ROM execution: {error}"
        );
    }
}

#[test]
fn palette_first_byte_shares_the_control_and_indirect_write_data_latch() {
    // Hardware programming guidance explicitly documents this interference:
    // https://map.grauw.nl/articles/vdp_tut.php (palette-access paragraph).
    let mut vdp = Vdp::default();
    register(&mut vdp, 16, 0);
    vdp.write(0x9a, 0x12);
    register(&mut vdp, 7, 0x34); // an intervening interrupt handler's OUT99 pair
    vdp.write(0x9a, 5);
    assert_eq!(vdp.palette()[0], 0x534);

    register(&mut vdp, 16, 1);
    register(&mut vdp, 17, 0x87);
    vdp.write(0x9a, 0x12);
    vdp.write(0x9b, 0x46); // indirect writes replace the same data latch
    vdp.write(0x9a, 3);
    assert_eq!(vdp.palette()[1], 0x346);
}

#[test]
fn a_palette_first_byte_can_replace_a_pending_control_write_data_byte() {
    let mut vdp = Vdp::default();
    register(&mut vdp, 16, 0);
    vdp.write(0x99, 0x12);
    vdp.write(0x9a, 0x34);
    vdp.write(0x99, 0x87);
    assert_eq!(vdp.registers()[7], 0x34);
    vdp.write(0x9a, 5);
    assert_eq!(vdp.palette()[0], 0x534);
}

#[test]
fn cpu_expansion_ram_selection_does_not_alias_installed_vram() {
    // V9938 Technical Data Book, Basic I/O section4: R45.MXC chooses the
    // optional expansion RAM. The HB-F1XV has no such additional 64KiB bank.
    let mut vdp = Vdp::default();
    vdp.write(0x99, 0x40);
    vdp.write(0x99, 0x40);
    vdp.write(0x98, 0x27);
    // These accesses use the real CPU request latch. In blanking, sixteen
    // CPU cycles cover allocation, the longest blanking slot gap and read
    // data delivery; inspect memory only after the pending access completes.
    vdp.advance(16);
    assert_eq!(vdp.vram()[0x40], 0x27);
    register(&mut vdp, 45, 0x40);
    vdp.write(0x99, 0x40);
    vdp.write(0x99, 0x40);
    vdp.write(0x98, 0xaa);
    vdp.advance(16);
    assert_eq!(
        vdp.vram()[0x40],
        0x27,
        "absent expansion writes must not damage normal VRAM"
    );
    vdp.write(0x99, 0x40);
    vdp.write(0x99, 0); // prefetch the absent bank
    vdp.advance(16);
    assert_eq!(vdp.read(0x98), 0xff);
    vdp.advance(16); // finish the read-ahead before selecting normal VRAM
    register(&mut vdp, 45, 0);
    vdp.write(0x99, 0x40);
    vdp.write(0x99, 0);
    vdp.advance(16);
    assert_eq!(vdp.read(0x98), 0x27);
}
