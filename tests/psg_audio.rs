use sony_msx::devices::psg::{DAC_LEVELS, Psg};

fn write(psg: &mut Psg, register: u8, value: u8) {
    psg.select(register);
    psg.write(value);
}

fn fixed_a(period: u16) -> Psg {
    let mut psg = Psg::default();
    write(&mut psg, 0, period as u8);
    write(&mut psg, 1, (period >> 8) as u8);
    write(&mut psg, 7, 0x3e);
    write(&mut psg, 8, 15);
    psg
}

#[test]
fn yamaha_readback_and_msx_io_directions_remain_compatible() {
    let mut psg = Psg::default();
    assert_eq!(psg.registers()[7], 0x80);
    for register in 0..16 {
        for value in [0, 0x55, 0xff] {
            write(&mut psg, register | 0xf0, value);
            assert_eq!(psg.selected(), register);
            assert_eq!(
                psg.read(),
                match register {
                    7 => value & 0x3f | 0x80,
                    14 => 0xff,
                    _ => value,
                }
            );
        }
    }
}

#[test]
fn tone_has_exact_half_clock_and_zero_equals_one() {
    for period in [0, 1, 2, 17, 4095] {
        let mut psg = fixed_a(period);
        let half = 16 * u32::from(period.max(1));
        assert_eq!(psg.sample(), 0);
        assert_eq!(psg.advance(half - 1), 0);
        assert_eq!(psg.sample(), 0);
        assert_eq!(psg.advance(1), 0);
        assert_eq!(psg.sample(), 4095);
        assert_eq!(psg.advance(half), i64::from(4095 * half));
        assert_eq!(psg.sample(), 0);
        assert_eq!(psg.snapshot().tone_count[0], 0);
    }
    let mut psg = fixed_a(0xffff);
    assert_eq!(psg.snapshot().tone_period[0], 4095);
    psg.select(1);
    assert_eq!(psg.read(), 0xff);
}

#[test]
fn mixer_boolean_gates_and_dc_sample_playback_are_immediate() {
    let mut psg = fixed_a(1);
    for tone_disabled in 0..2 {
        for noise_disabled in 0..2 {
            write(&mut psg, 7, 0x36 | tone_disabled | noise_disabled << 3);
            assert_eq!(
                psg.sample(),
                if tone_disabled != 0 && noise_disabled != 0 {
                    4095
                } else {
                    0
                }
            );
        }
    }
    write(&mut psg, 7, 0x3f);
    assert_eq!(psg.advance(7), 4095 * 7);
    write(&mut psg, 8, 0);
    assert_eq!(psg.sample(), 0);
    assert_eq!(psg.advance(3), 0);
    write(&mut psg, 8, 14);
    assert_eq!(psg.sample(), 2896);
    assert_eq!(psg.advance(5), 2896 * 5);
    write(&mut psg, 9, 15);
    write(&mut psg, 10, 15);
    assert_eq!(psg.sample(), 2896 + 2 * 4095);
}

#[test]
fn nominal_dac_is_logarithmic_and_fixed_levels_use_odd_envelope_indices() {
    assert_eq!(DAC_LEVELS[0], 0);
    for (level, &actual) in DAC_LEVELS.iter().enumerate().skip(1) {
        let expected = (4095.0 * 2f64.powf((level as f64 - 31.0) / 4.0)).round() as i32;
        assert_eq!(actual, expected);
    }
    let mut psg = Psg::default();
    write(&mut psg, 7, 0x3f);
    for volume in 0..16 {
        write(&mut psg, 8, volume);
        let expected = if volume == 0 {
            0
        } else {
            DAC_LEVELS[usize::from(2 * volume + 1)]
        };
        assert_eq!(psg.sample(), expected);
    }
    assert_eq!(DAC_LEVELS[27], 2048);
    assert_eq!(DAC_LEVELS[23], 1024);
    assert_eq!(DAC_LEVELS[19], 512);
}

#[test]
fn live_period_changes_preserve_and_clamp_the_upcounter() {
    let mut psg = fixed_a(100);
    psg.advance(80 * 16);
    assert_eq!(psg.snapshot().tone_count[0], 80);
    write(&mut psg, 0, 20);
    assert_eq!(psg.snapshot().tone_count[0], 19);
    psg.advance(15);
    assert_eq!(psg.sample(), 0);
    psg.advance(1);
    assert_eq!(psg.sample(), 4095);
    psg.advance(8 * 16);
    write(&mut psg, 0, 100);
    assert_eq!(psg.snapshot().tone_count[0], 8);
    psg.advance((100 - 8) * 16);
    assert_eq!(psg.sample(), 0);
}

#[test]
fn noise_clock_zero_divisor_and_seventeen_bit_polynomial() {
    let expected = [
        0x10000, 0x08000, 0x04000, 0x02000, 0x01000, 0x00800, 0x00400, 0x00200, 0x00100, 0x00080,
        0x00040, 0x00020, 0x00010, 0x00008, 0x10004, 0x08002, 0x04001, 0x12000,
    ];
    for period in [0, 1, 2, 31] {
        let mut psg = Psg::default();
        write(&mut psg, 6, period | 0xe0);
        let clock = 32 * u32::from(period.max(1));
        assert_eq!(psg.snapshot().noise_lfsr, 1);
        psg.advance(clock - 1);
        assert_eq!(psg.snapshot().noise_lfsr, 1);
        psg.advance(1);
        assert_eq!(psg.snapshot().noise_lfsr, expected[0]);
        for &lfsr in &expected[1..] {
            psg.advance(clock);
            assert_eq!(psg.snapshot().noise_lfsr, lfsr);
            assert_eq!(psg.snapshot().noise_output, lfsr & 1 != 0);
        }
    }
    let mut psg = Psg::default();
    psg.advance(32 * 131_070);
    assert_ne!(psg.snapshot().noise_lfsr, 1);
    psg.advance(32);
    assert_eq!(psg.snapshot().noise_lfsr, 1);
}

fn envelope_level(shape: u8, tick: u32) -> u8 {
    let ramp = (tick % 32) as u8;
    match shape {
        0..=3 | 9 => 31u32.saturating_sub(tick) as u8,
        4..=7 | 15 => {
            if tick < 32 {
                tick as u8
            } else {
                0
            }
        }
        8 => 31 - ramp,
        10 => {
            if tick % 64 < 32 {
                31 - ramp
            } else {
                ramp
            }
        }
        11 => {
            if tick < 32 {
                31 - tick as u8
            } else {
                31
            }
        }
        12 => ramp,
        13 => tick.min(31) as u8,
        14 => {
            if tick % 64 < 32 {
                ramp
            } else {
                31 - ramp
            }
        }
        _ => unreachable!(),
    }
}

#[test]
fn all_sixteen_envelope_shapes_have_thirty_two_levels_and_correct_endpoints() {
    for shape in 0..16 {
        let mut psg = Psg::default();
        write(&mut psg, 7, 0x3f);
        write(&mut psg, 8, 0x10);
        write(&mut psg, 11, 3);
        write(&mut psg, 13, shape | 0xf0);
        for tick in 0..193 {
            let level = envelope_level(shape, tick);
            assert_eq!(
                psg.snapshot().envelope_volume,
                level,
                "shape {shape:X} tick {tick}"
            );
            assert_eq!(psg.sample(), DAC_LEVELS[usize::from(level)]);
            assert_eq!(
                psg.advance(48),
                i64::from(DAC_LEVELS[usize::from(level)]) * 48
            );
        }
    }
}

#[test]
fn envelope_zero_is_half_period_one_and_shape_writes_always_restart() {
    let mut psg = Psg::default();
    write(&mut psg, 7, 0x3f);
    write(&mut psg, 8, 0x10);
    write(&mut psg, 13, 12);
    assert_eq!(psg.sample(), 0);
    assert_eq!(psg.advance(7), 0);
    assert_eq!(psg.snapshot().envelope_volume, 0);
    assert_eq!(psg.advance(1), 0);
    assert_eq!(psg.snapshot().envelope_volume, 1);
    assert_eq!(psg.advance(8), 23 * 8);
    assert_eq!(psg.snapshot().envelope_volume, 2);
    write(&mut psg, 13, 12);
    assert_eq!(psg.snapshot().envelope_volume, 0);
    write(&mut psg, 11, 1);
    psg.advance(15);
    assert_eq!(psg.snapshot().envelope_volume, 0);
    psg.advance(1);
    assert_eq!(psg.snapshot().envelope_volume, 1);
    write(&mut psg, 13, 0);
    psg.advance(32 * 16);
    assert_eq!(psg.sample(), 0);
    assert!(psg.snapshot().envelope_holding);
    write(&mut psg, 13, 0);
    assert_eq!(psg.sample(), 4095);
    assert!(!psg.snapshot().envelope_holding);
}

#[test]
fn integration_is_invariant_under_arbitrary_cpu_step_boundaries_and_writes() {
    let mut bulk = Psg::default();
    let mut fine = Psg::default();
    let mut state = 0x1985_2149u32;
    for index in 0..300 {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let cycles = (state >> 16) % 2001;
        let total = bulk.advance(cycles);
        let split: i64 = (0..cycles).map(|_| fine.advance(1)).sum();
        assert_eq!(total, split, "interval {index}");
        assert_eq!(bulk.snapshot(), fine.snapshot());
        let register = ((state >> 8) & 15) as u8;
        let value = state as u8;
        write(&mut bulk, register, value);
        write(&mut fine, register, value);
    }
    let before = bulk.snapshot();
    assert_eq!(bulk.advance(0), 0);
    assert_eq!(before, bulk.snapshot());
    bulk.reset();
    assert_eq!(bulk.snapshot(), Psg::default().snapshot());
    assert_eq!(bulk.sample(), 0);
}
