//! Independent equations and behavioral contracts for the native FM device.
//! These do not compare against or execute the C++ implementation.
use sony_msx::devices::ym2413::{EnvelopeStage, MASTER_CLOCK_HZ, MASTER_CYCLES_PER_SAMPLE, Ym2413};

const PURE: [u8; 8] = [0, 0x21, 0x3f, 0, 0, 0xf0, 0, 0x0f];

fn custom(chip: &mut Ym2413, bytes: [u8; 8]) {
    for (index, byte) in bytes.into_iter().enumerate() {
        chip.write_register(index as u8, byte);
    }
}
fn note(chip: &mut Ym2413, channel: u8, fnum: u16, block: u8, key: bool, sustain: bool) {
    chip.write_register(0x10 + channel, fnum as u8);
    chip.write_register(
        0x20 + channel,
        ((fnum >> 8) as u8 & 1)
            | (block << 1)
            | if key { 0x10 } else { 0 }
            | if sustain { 0x20 } else { 0 },
    );
}
fn pure() -> Ym2413 {
    let mut chip = Ym2413::default();
    custom(&mut chip, PURE);
    note(&mut chip, 0, 256, 4, true, false);
    chip.advance(72 * 32);
    chip
}
fn samples(chip: &mut Ym2413, count: usize) -> Vec<i32> {
    (0..count)
        .map(|_| {
            chip.advance(72);
            chip.sample()
        })
        .collect()
}

#[test]
fn reset_restores_complete_device_and_native_clock_starts_at_exact_boundary() {
    assert_eq!(MASTER_CLOCK_HZ, 3_579_545);
    assert_eq!(MASTER_CYCLES_PER_SAMPLE, 72);
    let initial = Ym2413::default();
    let mut chip = initial.clone();
    assert_eq!(chip.advance(71), 0);
    assert_eq!(chip.snapshot().native_samples, 0);
    assert_eq!(chip.snapshot().cycle_remainder, 71);
    assert_eq!(chip.advance(1), 0);
    assert_eq!(chip.snapshot().native_samples, 1);
    assert_eq!(chip.snapshot().cycle_remainder, 0);
    assert_eq!(chip.advance(72 * 1000 + 17), 0);
    assert_eq!(chip.sample(), 0);
    chip = pure();
    chip.select(0xff);
    chip.write(0x71);
    chip.advance(129);
    chip.reset();
    assert_eq!(chip, initial);
    assert_eq!(chip.read(), 0xff);
    assert!(
        chip.snapshot()
            .operators
            .iter()
            .all(|slot| !slot.key && slot.envelope == 127 && slot.stage == EnvelopeStage::Off)
    );
}

#[test]
fn register_aliases_latch_and_unused_fields_match_the_physical_registers() {
    let mut chip = Ym2413::default();
    for (alias, physical) in [
        (0x19, 0x10),
        (0x1a, 0x11),
        (0x1b, 0x12),
        (0x1c, 0x13),
        (0x1d, 0x14),
        (0x1e, 0x15),
        (0x1f, 0x16),
        (0x29, 0x20),
        (0x2f, 0x26),
        (0x39, 0x30),
        (0x3f, 0x36),
    ] {
        chip.select(alias | 0x80);
        chip.write(0xa5);
        assert_eq!(chip.selected(), alias | 0x80);
        let expected = if physical & 0xf0 == 0x20 { 0x25 } else { 0xa5 };
        assert_eq!(chip.registers()[physical as usize], expected);
        assert_eq!(chip.register_value(alias), expected);
        assert_eq!(chip.read(), 0xff);
    }
    chip.select(0xff);
    chip.write(0x4a);
    assert_eq!(chip.registers()[0x36], 0x4a);
    chip.write_register(0x03, 0xff);
    assert_eq!(chip.registers()[3], 0xdf);
    chip.write_register(0x0e, 0xff);
    assert_eq!(chip.registers()[0x0e], 0x3f);
    chip.write_register(0x28, 0xff);
    assert_eq!(chip.registers()[0x28], 0x3f);
    let before = chip.clone();
    for ignored in 8..=13 {
        chip.write_register(ignored, 0xff);
    }
    assert_eq!(chip, before);
}

#[test]
fn all_operator_multiples_blocks_and_frequency_bits_obey_the_phase_equation() {
    const MULT2: [u32; 16] = [1, 2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 20, 24, 24, 30, 30];
    for (multiple, &factor) in MULT2.iter().enumerate() {
        for block in 0..8 {
            for fnum in [0, 1, 255, 256, 511] {
                let mut chip = Ym2413::default();
                let mut patch = PURE;
                patch[1] = (patch[1] & 0xf0) | multiple as u8;
                custom(&mut chip, patch);
                note(&mut chip, 0, fnum, block, true, false);
                chip.advance(72 * 8);
                let before = chip.operator(1).unwrap().phase;
                chip.advance(72 * 37);
                let increment = ((u32::from(fnum) * 2 * factor) << block) >> 2;
                let expected = (before + increment * 37) & 0x7ffff;
                assert_eq!(
                    chip.operator(1).unwrap().phase,
                    expected,
                    "MUL={multiple}, F={fnum}, BLOCK={block}"
                );
            }
        }
    }
}

#[test]
fn pure_carrier_matches_analytic_sine_with_documented_integer_quantization() {
    let mut chip = pure();
    for _ in 0..512 {
        chip.advance(72);
        let phase = chip.operator(1).unwrap().phase >> 9;
        let expected =
            -(((f64::from(phase) + 0.5) * std::f64::consts::TAU / 1024.0).sin() * 2048.0);
        assert!(
            (f64::from(chip.sample()) - expected).abs() <= 4.0,
            "phase={phase} actual={} expected={expected}",
            chip.sample()
        );
    }
}

#[test]
fn exact_note_period_and_a440_zero_crossings_validate_audible_pitch() {
    let mut chip = pure();
    let first = samples(&mut chip, 128);
    let second = samples(&mut chip, 128);
    assert_eq!(first, second);
    assert_eq!(first.iter().map(|value| value.abs()).max(), Some(2048));
    note(&mut chip, 0, 290, 4, true, false);
    let waveform = samples(&mut chip, 49_716);
    let cycles = waveform
        .windows(2)
        .filter(|pair| pair[0] <= 0 && pair[1] > 0)
        .count();
    assert!(
        (439..=441).contains(&cycles),
        "A440 crosses {cycles} times per native second"
    );
}

#[test]
fn three_db_volume_law_includes_quiet_nonzero_volume_fifteen() {
    let mut chip = pure();
    let expected = [
        2048, 1448, 1024, 724, 512, 362, 256, 181, 128, 90, 64, 45, 32, 22, 16, 11,
    ];
    for (volume, &peak) in expected.iter().enumerate() {
        chip.write_register(0x30, volume as u8);
        assert_eq!(
            samples(&mut chip, 128)
                .iter()
                .map(|sample| sample.abs())
                .max(),
            Some(peak),
            "VOL={volume}"
        );
    }
}

#[test]
fn half_rectification_changes_waveform_without_changing_pitch_or_retriggering() {
    let mut chip = pure();
    let before = chip.operator(1).unwrap();
    chip.write_register(3, 0x10);
    assert_eq!(chip.operator(1).unwrap(), before);
    let waveform = samples(&mut chip, 128);
    assert!(waveform.iter().all(|&sample| sample <= 0));
    assert_eq!(waveform.iter().filter(|&&sample| sample == 0).count(), 64);
    assert_eq!(waveform.iter().copied().min(), Some(-2048));
}

#[test]
fn held_sample_integrals_are_exact_under_arbitrary_chunking_and_mid_sample_writes() {
    let mut batch = pure();
    let mut scalar = batch.clone();
    for cycles in [0, 1, 70, 1, 73, 503, 18001, 999, 72, 4] {
        let result = batch.advance(cycles);
        let mut reference = 0;
        for _ in 0..cycles {
            reference += i64::from(scalar.sample());
            scalar.advance(1);
        }
        assert_eq!(result, reference);
        assert_eq!(batch, scalar);
        batch.write_register(0x30, (cycles & 15) as u8);
        scalar.write_register(0x30, (cycles & 15) as u8);
    }
    let mut batch = pure();
    let mut split = batch.clone();
    let integral = batch.advance(2_000_003);
    let pieces = [1, 71, 72, 1999, 98765, 1_000_000, 899095];
    assert_eq!(pieces.iter().sum::<u32>(), 2_000_003);
    assert_eq!(
        pieces
            .into_iter()
            .map(|cycles| split.advance(cycles))
            .sum::<i64>(),
        integral
    );
    assert_eq!(batch, split);
}

#[test]
fn custom_patch_is_shared_live_and_rom_selection_is_independent() {
    let mut chip = pure();
    note(&mut chip, 1, 256, 4, true, false);
    chip.advance(72 * 32);
    assert_eq!(chip.patch(0), chip.patch(1));
    chip.write_register(0x31, 0x10);
    let rom = chip.patch(1).unwrap();
    assert_eq!(rom, [0x71, 0x61, 0x1e, 0x17, 0xd0, 0x78, 0, 0x17]);
    let phase = chip.operator(1).unwrap().phase;
    chip.write_register(1, 0x22);
    assert_eq!(chip.patch(0).unwrap()[1], 0x22);
    assert_eq!(chip.patch(1).unwrap(), rom);
    chip.advance(72);
    assert_eq!(chip.operator(1).unwrap().phase, (phase + 8192) & 0x7ffff);
    assert_eq!(chip.patch(9), None);
    assert_eq!(chip.operator(18), None);
    let mut waves = std::collections::BTreeSet::new();
    for instrument in 1..=15 {
        let mut voice = Ym2413::default();
        voice.write_register(0x30, instrument << 4);
        note(&mut voice, 0, 290, 4, true, false);
        let waveform = samples(&mut voice, 4000);
        assert!(
            waveform.iter().any(|&value| value != 0),
            "silent preset {instrument}"
        );
        waves.insert(waveform);
    }
    assert_eq!(
        waves.len(),
        15,
        "all selected presets have distinct audible behavior"
    );
}

#[test]
fn envelopes_hold_sustain_release_and_retrigger_through_damping() {
    let mut patch = PURE;
    patch[5] = 0xff;
    patch[7] = 0x3f;
    let mut chip = Ym2413::default();
    custom(&mut chip, patch);
    note(&mut chip, 0, 0, 0, true, false);
    chip.advance(72 * 32);
    assert_eq!(
        (
            chip.operator(1).unwrap().stage,
            chip.operator(1).unwrap().envelope
        ),
        (EnvelopeStage::Sustain, 24)
    );
    chip.advance(72 * 1000);
    assert_eq!(chip.operator(1).unwrap().envelope, 24);
    let held = chip.operator(1).unwrap();
    note(&mut chip, 0, 0, 0, true, false);
    assert_eq!(chip.operator(1).unwrap(), held);
    let mut sustained = chip.clone();
    note(&mut sustained, 0, 0, 0, false, true);
    note(&mut chip, 0, 0, 0, false, false);
    chip.advance(72 * 64);
    sustained.advance(72 * 64);
    assert_eq!(
        (
            chip.operator(1).unwrap().stage,
            chip.operator(1).unwrap().envelope
        ),
        (EnvelopeStage::Off, 127)
    );
    assert_eq!(sustained.operator(1).unwrap().stage, EnvelopeStage::Release);
    assert_eq!(sustained.operator(1).unwrap().envelope, 24);
    let mut retrigger = pure();
    note(&mut retrigger, 0, 256, 4, false, false);
    note(&mut retrigger, 0, 256, 4, true, false);
    assert_eq!(retrigger.operator(1).unwrap().stage, EnvelopeStage::Damp);
    retrigger.advance(72 * 8);
    assert_eq!(retrigger.operator(1).unwrap().stage, EnvelopeStage::Damp);
    assert!(retrigger.operator(1).unwrap().envelope > 0);
    retrigger.advance(72 * 1024);
    assert_eq!(retrigger.operator(1).unwrap().envelope, 0);
}

#[test]
fn percussive_envelope_fades_while_keyed_and_zero_attack_never_sounds() {
    let mut chip = Ym2413::default();
    let mut patch = PURE;
    patch[1] &= !0x20;
    custom(&mut chip, patch);
    note(&mut chip, 0, 256, 4, true, false);
    chip.advance(72 * 512);
    assert!(chip.operator(1).unwrap().key);
    assert_eq!(chip.operator(1).unwrap().envelope, 127);
    assert_eq!(chip.sample(), 0);
    let mut chip = Ym2413::default();
    patch[5] = 0;
    custom(&mut chip, patch);
    note(&mut chip, 0, 256, 4, true, false);
    assert!(samples(&mut chip, 20000).iter().all(|&value| value == 0));
    assert_eq!(chip.operator(1).unwrap().stage, EnvelopeStage::Attack);
}

#[test]
fn ksr_accelerates_attack_and_tremolo_vibrato_keep_independent_global_clocks() {
    let mut patch = PURE;
    patch[5] = 0x40;
    let mut slow = Ym2413::default();
    custom(&mut slow, patch);
    note(&mut slow, 0, 511, 7, true, false);
    patch[1] |= 0x10;
    let mut fast = Ym2413::default();
    custom(&mut fast, patch);
    note(&mut fast, 0, 511, 7, true, false);
    slow.advance(72 * 1500);
    fast.advance(72 * 1500);
    assert!(fast.operator(1).unwrap().envelope < slow.operator(1).unwrap().envelope);
    let mut chip = pure();
    chip.write_register(1, 0xe1);
    let ticks = chip.snapshot().native_samples;
    chip.advance(72 * (1023 - ticks as u32));
    let before = chip.operator(1).unwrap().phase;
    chip.advance(72);
    assert_eq!(chip.snapshot().pm_step, 1);
    // F=256 gives PM=+2 half-LSBs at step1: ((512+2)*2*16)/4=4112.
    assert_eq!(chip.operator(1).unwrap().phase, (before + 4112) & 0x7ffff);
    chip.advance(72 * (6656 - 1024));
    assert_eq!(chip.snapshot().am_level, 13);
    chip.advance(72 * (13440 - 6656));
    assert_eq!(chip.snapshot().am_level, 0);
    assert_eq!(chip.snapshot().pm_step, 5);
}

fn rhythm() -> Ym2413 {
    let mut chip = Ym2413::default();
    for (register, value) in [
        (0x16, 0x20),
        (0x17, 0x50),
        (0x18, 0xc0),
        (0x26, 5),
        (0x27, 5),
        (0x28, 1),
    ] {
        chip.write_register(register, value);
    }
    chip.write_register(0x0e, 0x20);
    chip
}

#[test]
fn five_drums_have_distinct_deterministic_signals_and_documented_operator_keys() {
    let mut waves = std::collections::BTreeSet::new();
    for (key, slots) in [
        (0x10, vec![12, 13]),
        (8, vec![15]),
        (4, vec![16]),
        (2, vec![17]),
        (1, vec![14]),
    ] {
        let mut chip = rhythm();
        chip.write_register(0x0e, 0x20 | key);
        let keys = chip
            .snapshot()
            .operators
            .iter()
            .enumerate()
            .filter(|(_, slot)| slot.key)
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        assert_eq!(keys, slots);
        let mut repeat = chip.clone();
        let waveform = samples(&mut chip, 4096);
        assert!(
            waveform.iter().any(|&value| value != 0),
            "silent drum {key}"
        );
        assert_eq!(waveform, samples(&mut repeat, 4096));
        assert!(
            chip.snapshot().channels[..6]
                .iter()
                .all(|&value| value == 0)
        );
        waves.insert(waveform);
        chip.write_register(0x0e, 0x20);
        chip.advance(72 * 30000);
        assert_eq!(chip.sample(), 0, "drum tail {key}");
    }
    assert_eq!(waves.len(), 5);
}

#[test]
fn rhythm_keys_or_with_melody_keys_and_restore_programmed_instruments_on_exit() {
    let mut chip = rhythm();
    assert_eq!(
        chip.patch(7).unwrap(),
        [1, 1, 0, 0, 0xc8, 0xd8, 0xa7, 0x48],
        "YM2413 snare sustain differs from VRC7"
    );
    chip.write_register(0x36, 0x70);
    assert_eq!(
        chip.patch(6).unwrap(),
        [1, 1, 0x18, 0x0f, 0xdf, 0xf8, 0x6a, 0x6d]
    );
    note(&mut chip, 6, 288, 2, true, false);
    assert!(chip.operator(12).unwrap().key);
    assert!(chip.operator(13).unwrap().key);
    chip.write_register(0x0e, 0x30);
    chip.write_register(0x0e, 0x20);
    assert!(chip.operator(13).unwrap().key);
    note(&mut chip, 6, 288, 2, false, false);
    assert!(!chip.operator(13).unwrap().key);
    chip.write_register(0x0e, 0);
    assert_eq!(
        chip.patch(6).unwrap(),
        [0x21, 0x61, 0x1d, 7, 0x82, 0x81, 0x11, 7]
    );
    chip.write_register(0x0e, 0x1f);
    assert!(!chip.rhythm_mode());
    assert!(chip.snapshot().operators.iter().all(|slot| !slot.key));
}

#[test]
fn hihat_and_cymbal_phases_are_not_reset_by_drum_key_edges() {
    let mut chip = rhythm();
    chip.advance(72 * 100);
    let before = chip.snapshot();
    chip.write_register(0x0e, 0x2b);
    chip.advance(72 * 2);
    let after = chip.snapshot();
    assert_eq!(
        after.operators[14].phase,
        (before.operators[14].phase + 2 * 1344) & 0x7ffff
    );
    assert_eq!(
        after.operators[17].phase,
        (before.operators[17].phase + 2 * 448) & 0x7ffff
    );
    assert_eq!(
        after.operators[15].phase, 1344,
        "snare uses a separately restarted phase generator"
    );
}

#[test]
fn nine_voice_sum_has_no_hidden_clipping_or_cross_channel_patch_state() {
    let mut chip = pure();
    for channel in 1..9 {
        note(&mut chip, channel, 256, 4, true, false);
    }
    chip.advance(72 * 32);
    for _ in 0..256 {
        chip.advance(72);
        let state = chip.snapshot();
        assert_eq!(chip.sample(), state.channels.iter().sum::<i32>());
        assert!(chip.sample().abs() <= 9 * 2048);
    }
    assert!(
        samples(&mut chip, 128)
            .iter()
            .any(|sample| sample.abs() > 8 * 2048)
    );
}
