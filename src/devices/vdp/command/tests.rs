use super::*;

struct Fixture {
    engine: CommandEngine,
    regs: [u8; 64],
    vram: Vec<u8>,
}
impl Fixture {
    fn new(mode: u8) -> Self {
        let mut regs = [0; 64];
        regs[0] = match mode {
            5 => 6,
            6 => 8,
            7 => 10,
            8 => 14,
            _ => 0,
        };
        Self {
            engine: CommandEngine::default(),
            regs,
            vram: vec![0; 128 * 1024],
        }
    }
    fn write(&mut self, register: u8, value: u8) {
        self.regs[register as usize] = value;
        self.engine
            .write_register(register, value, &self.regs, &mut self.vram);
    }
    fn word(&mut self, register: u8, value: u16) {
        let [lo, hi] = value.to_le_bytes();
        self.write(register, lo);
        self.write(register + 1, hi);
    }
    fn source(&mut self, x: u16, y: u16) {
        self.word(32, x);
        self.word(34, y);
    }
    fn destination(&mut self, x: u16, y: u16) {
        self.word(36, x);
        self.word(38, y);
    }
    fn size(&mut self, x: u16, y: u16) {
        self.word(40, x);
        self.word(42, y);
    }
    fn advance(&mut self, cycles: u32) {
        self.engine.advance(cycles, &self.regs, &mut self.vram);
    }
    fn finish(&mut self) {
        self.advance(u32::MAX);
    }
    fn point(&self, x: u16, y: u16) -> u8 {
        Layout::decode(&self.regs).unwrap().point(&self.vram, x, y)
    }
    fn plot(&mut self, x: u16, y: u16, value: u8) {
        Layout::decode(&self.regs)
            .unwrap()
            .plot(&mut self.vram, x, y, value, 0);
    }
    fn read(&mut self) -> u8 {
        self.engine.read_color(&self.regs, &mut self.vram)
    }
}

#[test]
fn pset_and_point_use_packed_pixels_and_physical_banks_in_all_bitmap_modes() {
    for (mode, x, y, address, packed, color) in [
        (5, 1, 256, 32768, 0x0b, 11),
        (6, 3, 256, 32768, 3, 3),
        (7, 2, 256, 98304, 0xb0, 11),
        (8, 1, 256, 98304, 0xab, 0xab),
    ] {
        let mut f = Fixture::new(mode);
        f.destination(x, y);
        f.write(44, color);
        f.write(46, 0x50);
        assert_eq!(f.engine.status_bits() & CE, CE);
        f.advance(15);
        assert_eq!(f.vram[address], 0, "mode {mode} must not write early");
        f.advance(1);
        assert_eq!(f.vram[address], packed);
        assert_eq!(f.engine.status_bits() & CE, 0);
        f.source(x, y);
        f.write(46, 0x40);
        f.finish();
        assert_eq!(f.engine.color(), color);
        assert_eq!(f.read(), color);
        assert_eq!(f.engine.commands_completed(), 2);
    }
}

#[test]
fn all_logical_operations_transparency_and_undefined_codes_preserve_other_pixels() {
    for mode in [5, 6, 7, 8] {
        let mask = Layout::decode(&Fixture::new(mode).regs).unwrap().mask();
        for op in 0u8..16 {
            for source in [0, 2, mask] {
                let mut f = Fixture::new(mode);
                f.plot(0, 0, 1);
                f.plot(1, 0, mask);
                f.destination(0, 0);
                f.write(44, source);
                f.write(46, 0x50 | op);
                f.finish();
                let expected = if op & 7 > 4 || op & 8 != 0 && source == 0 {
                    1
                } else {
                    match op & 7 {
                        0 => source,
                        1 => source & 1,
                        2 => source | 1,
                        3 => source ^ 1,
                        4 => !source & mask,
                        _ => unreachable!(),
                    }
                };
                assert_eq!(
                    f.point(0, 0),
                    expected,
                    "mode={mode} op={op} source={source}"
                );
                assert_eq!(f.point(1, 0), mask);
            }
        }
    }
}

#[test]
fn fills_progress_per_unit_and_stop_preserves_only_completed_work() {
    let mut f = Fixture::new(8);
    f.destination(0, 0);
    f.size(4, 1);
    f.write(44, 0x6a);
    f.write(46, 0xc0);
    f.advance(7);
    assert_eq!(f.point(0, 0), 0);
    f.advance(1);
    assert_eq!(f.point(0, 0), 0x6a);
    assert_eq!(f.point(1, 0), 0);
    f.write(46, 0);
    f.finish();
    assert_eq!(f.point(1, 0), 0);
    assert_eq!(f.engine.status_bits() & CE, 0);
    assert_eq!(f.engine.commands_aborted(), 1);
    assert_eq!(f.engine.commands_completed(), 0);
    f.destination(10, 1);
    f.size(3, 2);
    f.write(44, 0x73);
    f.write(46, 0x80);
    f.finish();
    for y in 1..3 {
        for x in 10..13 {
            assert_eq!(f.point(x, y), 0x73);
        }
    }
    assert_eq!(f.point(13, 2), 0);
    assert_eq!(f.point(10, 3), 0);
}

#[test]
fn logical_fill_uses_pixel_units_and_high_speed_fill_uses_byte_units() {
    for mode in [5, 6, 7, 8] {
        let mut f = Fixture::new(mode);
        let layout = Layout::decode(&f.regs).unwrap();
        f.destination(0, 0);
        f.size(layout.pixels_per_byte(), 1);
        f.write(44, 0xab);
        f.write(46, 0xc0);
        f.finish();
        assert_eq!(f.vram[layout.address(0, 0)], 0xab);
        assert_eq!(f.vram[layout.address(layout.pixels_per_byte(), 0)], 0);
        f.destination(8, 1);
        f.size(1, 1);
        f.write(44, 2);
        f.write(46, 0x80);
        f.finish();
        assert_eq!(f.point(8, 1), 2);
        assert_eq!(f.point(9, 1), 0);
    }
}

#[test]
fn lmmm_and_hmmm_preserve_requested_overlap_direction() {
    for command in [0x90, 0xd0] {
        let mut f = Fixture::new(8);
        for x in 0..5 {
            f.plot(x, 0, x as u8 + 1);
        }
        f.source(3, 0);
        f.destination(4, 0);
        f.size(4, 1);
        f.write(45, 4);
        f.write(46, command);
        f.finish();
        assert_eq!(
            (0..5).map(|x| f.point(x, 0)).collect::<Vec<_>>(),
            [1, 1, 2, 3, 4]
        );
        // The opposite direction deliberately smears overlapping source data.
        let mut f = Fixture::new(8);
        for x in 0..5 {
            f.plot(x, 0, x as u8 + 1);
        }
        f.source(0, 0);
        f.destination(1, 0);
        f.size(4, 1);
        f.write(46, command);
        f.finish();
        assert_eq!(
            (0..5).map(|x| f.point(x, 0)).collect::<Vec<_>>(),
            [1, 1, 1, 1, 1]
        );
    }
}

#[test]
fn copy_respects_pixel_packing_transparency_and_both_axis_directions() {
    let mut f = Fixture::new(5);
    for y in 0..2 {
        for x in 0..4 {
            f.plot(x, y, (x + y * 4) as u8);
            f.plot(x + 10, y + 4, 15);
        }
    }
    f.source(3, 1);
    f.destination(13, 5);
    f.size(4, 2);
    f.write(45, 12);
    f.write(46, 0x98);
    f.finish();
    assert_eq!(f.point(10, 4), 15); // Transparent source zero.
    for y in 0..2 {
        for x in 0..4 {
            if x != 0 || y != 0 {
                assert_eq!(f.point(x + 10, y + 4), (x + y * 4) as u8);
            }
        }
    }
}

#[test]
fn ymmm_ignores_sx_nx_and_copies_from_dx_to_the_border() {
    let mut f = Fixture::new(8);
    f.source(0, 0);
    f.destination(254, 1);
    f.size(1, 1);
    f.plot(254, 0, 0xa1);
    f.plot(255, 0, 0xb2);
    f.plot(0, 0, 0xee);
    f.write(46, 0xe0);
    f.finish();
    assert_eq!(f.point(254, 1), 0xa1);
    assert_eq!(f.point(255, 1), 0xb2);
    assert_eq!(f.point(253, 1), 0);
}

#[test]
fn zero_sizes_cover_full_dimensions_and_horizontal_edges_clip() {
    let mut f = Fixture::new(5);
    f.size(0, 0);
    f.write(44, 0xab);
    f.write(46, 0xc0);
    f.finish();
    assert!(f.vram.iter().all(|byte| *byte == 0xab));
    let mut f = Fixture::new(8);
    f.destination(254, 10);
    f.size(100, 1);
    f.write(44, 7);
    f.write(46, 0x80);
    f.finish();
    assert_eq!(f.point(254, 10), 7);
    assert_eq!(f.point(255, 10), 7);
    assert_eq!(f.point(0, 11), 0);
    let mut f = Fixture::new(8);
    f.destination(1, 0);
    f.size(100, 100);
    f.write(45, 12);
    f.write(44, 8);
    f.write(46, 0x80);
    f.finish();
    assert_eq!(f.point(0, 0), 8);
    assert_eq!(f.point(1, 0), 8);
    assert_eq!(f.point(2, 0), 0);
    assert_eq!(f.point(1, 511), 0);
}

#[test]
fn srch_handles_equal_unequal_both_directions_and_sticky_border_status() {
    let mut f = Fixture::new(8);
    f.plot(3, 4, 0x5a);
    f.source(0, 4);
    f.write(44, 0x5a);
    f.write(46, 0x60);
    f.finish();
    assert_eq!(f.engine.border_x(), 3);
    assert_eq!(f.engine.status_bits() & BD, BD);
    f.source(5, 4);
    f.write(45, 4);
    f.write(46, 0x60);
    f.finish();
    assert_eq!(f.engine.border_x(), 3);
    f.source(3, 4);
    f.write(45, 2);
    f.write(46, 0x60);
    f.finish();
    assert_eq!(f.engine.border_x(), 4);
    f.source(255, 4);
    f.write(45, 0);
    f.write(46, 0x60);
    f.finish();
    assert_eq!(f.engine.border_x(), 256);
    assert_eq!(f.engine.status_bits() & BD, BD);
    f.engine.clear_border_detect();
    assert_eq!(f.engine.status_bits() & BD, 0);
    f.source(0, 4);
    f.write(45, 4);
    f.write(46, 0x60);
    f.finish();
    assert_eq!(f.engine.border_x(), 511);
    assert_eq!(f.engine.status_bits() & BD, 0);
}

#[test]
fn line_draws_bresenham_endpoints_major_axes_and_clips_at_left_edge() {
    for arg in [0, 1] {
        let mut f = Fixture::new(8);
        f.destination(10, 10);
        f.size(4, 2);
        f.write(44, 7);
        f.write(45, arg);
        f.write(46, 0x70);
        f.finish();
        let points = [(0, 0), (1, 1), (2, 1), (3, 2), (4, 2)];
        for (major, minor) in points {
            let (x, y) = if arg == 0 {
                (major, minor)
            } else {
                (minor, major)
            };
            assert_eq!(f.point(10 + x, 10 + y), 7);
        }
        assert_eq!(f.point(15, 12), 0);
    }
    let mut f = Fixture::new(8);
    f.destination(0, 0);
    f.size(0, 0);
    f.write(44, 9);
    f.write(46, 0x70);
    f.finish();
    assert_eq!(f.point(0, 0), 9);
    assert_eq!(f.point(1, 0), 0);
    f.destination(1, 4);
    f.size(8, 0);
    f.write(45, 4);
    f.write(46, 0x70);
    f.finish();
    assert_eq!(f.point(0, 4), 9);
    assert_eq!(f.point(1, 4), 9);
    assert_eq!(f.point(255, 4), 0);
}

#[test]
fn lmmc_consumes_preloaded_first_pixel_then_waits_for_each_cpu_write() {
    let mut f = Fixture::new(5);
    f.destination(0, 0);
    f.size(3, 1);
    f.write(44, 0x0a);
    f.write(46, 0xb0);
    assert_eq!(f.engine.status_bits() & (CE | TR), CE);
    f.advance(16);
    assert_eq!(f.point(0, 0), 10);
    assert_eq!(f.engine.status_bits() & (CE | TR), CE | TR);
    f.advance(228 * 64 - 16); // Wait for TR on an exact later scanline boundary.
    assert_eq!(f.point(1, 0), 0);
    assert_eq!(f.engine.status_bits() & CE, CE);
    f.write(44, 11);
    assert_eq!(f.engine.status_bits() & TR, 0);
    // The destination was prefetched while TR waited. At phase zero the
    // remaining write is eligible at blanking slot 24, not a new full pixel.
    f.advance(3);
    assert_eq!(f.point(1, 0), 0);
    f.advance(1);
    assert_eq!(f.point(1, 0), 11);
    f.write(44, 12);
    f.advance(17); // Read/write phases cross a measured refresh-slot gap.
    assert_eq!(f.point(2, 0), 12);
    assert_eq!(f.engine.status_bits() & (CE | TR), TR);
}

#[test]
fn hmmc_transfers_full_bytes_and_cpu_wait_does_not_bank_execution_credit() {
    let mut f = Fixture::new(7);
    f.destination(0, 0);
    f.size(4, 1);
    f.write(46, 0xf0);
    assert_eq!(f.engine.status_bits() & (CE | TR), CE | TR);
    f.advance(228 * 64);
    f.write(44, 0xab);
    f.advance(7);
    assert_eq!(f.vram[0], 0);
    f.advance(1);
    assert_eq!(f.vram[0], 0xab);
    assert_eq!(f.engine.status_bits() & TR, TR);
    f.write(44, 0xcd);
    f.advance(8);
    assert_eq!(f.vram[65536], 0xcd);
    assert_eq!(f.engine.status_bits() & CE, 0);
}

#[test]
fn lmcm_prefetches_only_after_time_and_s7_consumes_exactly_one_ready_pixel() {
    let mut f = Fixture::new(5);
    f.plot(0, 0, 10);
    f.plot(1, 0, 11);
    f.plot(0, 1, 12);
    f.plot(1, 1, 13);
    f.source(0, 0);
    f.size(2, 2);
    f.write(46, 0xa0);
    assert_eq!(f.engine.status_bits() & TR, 0);
    f.advance(14);
    assert_eq!(f.engine.status_bits() & TR, 0);
    f.advance(1);
    assert_eq!(f.engine.status_bits() & TR, TR);
    assert_eq!(f.engine.color(), 10);
    f.advance(228 * 64 - 15);
    assert_eq!(f.engine.color(), 10);
    assert_eq!(f.read(), 10);
    assert_eq!(f.engine.status_bits() & TR, 0);
    assert_eq!(f.read(), 10); // Read before ready repeats the color latch.
    for color in [11, 12, 13] {
        f.advance(32); // Includes a possible measured refresh/access-slot gap.
        assert_eq!(f.engine.status_bits() & TR, TR);
        assert_eq!(f.read(), color);
    }
    assert_eq!(f.engine.status_bits() & (CE | TR), 0);
}

#[test]
fn nonbitmap_commands_need_cmd_enable_and_stock_expansion_reads_float() {
    let mut f = Fixture::new(0);
    f.destination(1, 1);
    f.size(1, 1);
    f.write(44, 0xaa);
    f.write(46, 0x50);
    f.finish();
    assert_eq!(f.engine.status_bits() & CE, 0);
    assert!(f.vram.iter().all(|b| *b == 0));
    assert_eq!(f.engine.unsupported_commands(), 1);
    f.write(25, 0x40);
    f.write(46, 0x50);
    f.finish();
    assert_eq!(f.vram[257], 0xaa);
    f.source(1, 1);
    f.write(45, 0x10);
    f.write(46, 0x40);
    f.finish();
    assert_eq!(f.read(), 255);
    f.destination(2, 1);
    f.write(44, 0x55);
    f.write(45, 0x20);
    f.write(46, 0x50);
    f.finish();
    assert_eq!(f.vram[258], 0);
}

#[test]
fn command_restart_aborts_old_work_and_illegal_mode_change_terminates() {
    let mut f = Fixture::new(8);
    f.size(4, 1);
    f.write(44, 3);
    f.write(46, 0xc0);
    f.advance(8);
    f.destination(10, 0);
    f.size(1, 1);
    f.write(44, 4);
    f.write(46, 0x80);
    f.finish();
    assert_eq!(f.point(0, 0), 3);
    assert_eq!(f.point(1, 0), 0);
    assert_eq!(f.point(10, 0), 4);
    assert_eq!(f.engine.commands_issued(), 2);
    assert_eq!(f.engine.commands_completed(), 1);
    assert_eq!(f.engine.commands_aborted(), 1);
    f.size(4, 1);
    f.write(46, 0xc0);
    f.regs[0] = 0;
    f.advance(8);
    assert_eq!(f.engine.status_bits() & CE, 0);
    assert_eq!(f.engine.commands_aborted(), 2);
}

#[test]
fn timing_accounts_for_display_slots_row_overheads_and_cpu_contention() {
    // YMMM: 40 clocks to source read, then 24 to write, each rounded to
    // measured slots. The active sprite grid waits until 92 then 162.
    for (display, sprites, cycles) in [(false, false, 11), (true, false, 12), (true, true, 27)] {
        let mut f = Fixture::new(8);
        f.regs[1] = if display { 0x40 } else { 0 };
        f.regs[8] = if sprites { 0 } else { 2 };
        f.plot(255, 0, 7);
        f.source(0, 0);
        f.destination(255, 1);
        f.size(1, 1);
        f.write(46, 0xe0);
        f.advance(cycles - 1);
        assert_eq!(f.point(255, 1), 0);
        f.advance(1);
        assert_eq!(f.point(255, 1), 7);
    }
    let mut f = Fixture::new(8);
    f.size(1, 2);
    f.write(44, 8);
    f.write(46, 0xc0);
    f.advance(8);
    assert_eq!(f.point(0, 0), 8);
    f.advance(19);
    assert_eq!(f.point(0, 1), 0);
    f.advance(1);
    assert_eq!(f.point(0, 1), 8);
    let mut f = Fixture::new(8);
    f.size(1, 1);
    f.write(44, 9);
    f.write(46, 0xc0);
    f.advance(5);
    assert_eq!(f.engine.reserve_cpu_vram_access(&f.regs), 48);
    f.advance(3);
    assert_eq!(f.point(0, 0), 0);
    f.advance(2);
    assert_eq!(f.point(0, 0), 9);
}

#[test]
fn command_reads_are_latched_at_their_own_slots_before_the_write_slot() {
    let mut f = Fixture::new(8);
    f.plot(0, 0, 0x12);
    f.source(0, 0);
    f.destination(1, 0);
    f.size(1, 1);
    f.write(46, 0xd0); // HMMM: source at64, write at88 master clocks.
    f.advance(11);
    f.plot(0, 0, 0x99);
    assert_eq!(f.point(1, 0), 0);
    f.advance(4);
    assert_eq!(
        f.point(1, 0),
        0x12,
        "copy the byte actually read before the external change"
    );
    let mut f = Fixture::new(8);
    f.plot(0, 0, 0xf3);
    f.size(1, 1);
    f.write(44, 15);
    f.write(46, 0x83); // LMMV XOR: destination read72, write96.
    f.advance(12);
    f.plot(0, 0, 0x55);
    f.advance(4);
    assert_eq!(f.point(0, 0), 0xfc, "RMW uses its saved destination byte");
}

#[test]
fn advancing_in_chunks_matches_a_single_advance_and_short_vram_never_panics() {
    let mut one = Fixture::new(7);
    one.destination(3, 2);
    one.size(15, 9);
    one.write(44, 13);
    one.write(46, 0x80);
    let mut chunks = Fixture {
        engine: one.engine.clone(),
        regs: one.regs,
        vram: one.vram.clone(),
    };
    one.advance(10_000);
    for _ in 0..10_000 {
        chunks.advance(1);
    }
    assert_eq!(one.vram, chunks.vram);
    assert_eq!(one.engine.snapshot(), chunks.engine.snapshot());
    let mut f = Fixture::new(8);
    f.vram.clear();
    f.destination(255, 511);
    f.size(1, 1);
    f.write(46, 0x80);
    f.finish();
    f.source(255, 511);
    f.write(46, 0x40);
    f.finish();
    assert_eq!(f.read(), 255);
}
