//! Independent audio checks through public chip and timeline APIs.
//! Fixtures are synthetic. Expected periods/ratios come from hardware formulas
//! and attributed measurements, rather than copied PCM from another emulator.
use sony_msx::{
    audio::{
        AudioError, AudioSystem,
        capture::CaptureConfig,
        clock::MASTER_CLOCK_HZ,
        mixer::MixConfig,
        trace::{AudioTraceConfig, Chip, Event},
    },
    devices::{psg::Psg, scc::Scc, ym2413::Ym2413},
    machine::{BiosImages, Machine},
};

fn psg_write(chip: &mut Psg, register: u8, value: u8) {
    chip.select(register);
    chip.write(value);
}
fn psg_tone() -> Psg {
    let mut chip = Psg::default();
    psg_write(&mut chip, 0, 13);
    psg_write(&mut chip, 7, 0x3e);
    psg_write(&mut chip, 8, 15);
    chip
}
fn scc_wave() -> Scc {
    let mut chip = Scc::default();
    for offset in 0..32 {
        chip.write(offset, (i16::from(offset) * 7 - 110) as u8);
    }
    chip.write(0x8a, 11);
    chip.write(0x80, 23);
    chip.write(0x81, 0);
    chip.write(0x8f, 1);
    chip
}
fn fm_sine() -> Ym2413 {
    let mut chip = Ym2413::default();
    // Sustained custom patch, fast attack, zero decay, no AM/PM/feedback,
    // heavily attenuated modulator and a single full-sine carrier.
    for (register, value) in [0x21, 0x21, 0x3f, 0, 0xf0, 0xf0, 0, 0]
        .into_iter()
        .enumerate()
    {
        chip.write_register(register as u8, value);
    }
    chip.write_register(0x10, 0);
    chip.write_register(0x20, 0x19); // fnum=256, block=4, key on.
    chip
}
fn unity_mix() -> MixConfig {
    MixConfig {
        psg_gain: 256,
        scc_gain: 256,
        ym2413_gain: 256,
        master_gain: 256,
        dc_block: false,
    }
}
fn recorded_audio(rate: u32) -> AudioSystem {
    let mut audio = AudioSystem::new(rate, unity_mix()).unwrap();
    audio
        .configure_capture(Some(CaptureConfig {
            max_samples: 200_000,
            ..Default::default()
        }))
        .unwrap();
    audio
}
fn timeline_psg(audio: &mut AudioSystem, register: u8, value: u8, now: u64) {
    audio.psg_select(register, now);
    audio.psg_write(value, now);
}
fn timeline_fm(audio: &mut AudioSystem, register: u8, value: u8, now: u64) {
    audio.ym2413_select(register, now);
    audio.ym2413_write(value, now);
}
fn program_timeline(audio: &mut AudioSystem) {
    timeline_psg(audio, 0, 17, 0);
    timeline_psg(audio, 7, 0x3e, 0);
    timeline_psg(audio, 8, 15, 0);
    audio.attach_scc(0);
    for offset in 0..32 {
        audio.scc_write(offset, (i16::from(offset) * 5 - 80) as u8, 0);
    }
    audio.scc_write(0x8a, 9, 0);
    audio.scc_write(0x80, 29, 0);
    audio.scc_write(0x8f, 1, 0);
    timeline_fm(audio, 0x30, 0x10, 0);
    timeline_fm(audio, 0x10, 0xa5, 0);
    timeline_fm(audio, 0x20, 0x18, 0);
}

#[test]
fn psg_fixed_volume_is_logarithmic_and_all_channels_have_equal_mono_weight() {
    let mut chip = Psg::default();
    psg_write(&mut chip, 7, 0x3f); // logical high mixer gates, volume PCM.
    psg_write(&mut chip, 8, 15);
    let loud = chip.sample();
    psg_write(&mut chip, 8, 13);
    let quiet = chip.sample();
    assert!(loud > 0 && quiet > 0);
    assert!((1.9..2.1).contains(&(f64::from(loud) / f64::from(quiet))));
    psg_write(&mut chip, 8, 0);
    psg_write(&mut chip, 9, 15);
    assert_eq!(chip.sample(), loud);
    psg_write(&mut chip, 9, 0);
    psg_write(&mut chip, 10, 15);
    assert_eq!(chip.sample(), loud);
    psg_write(&mut chip, 10, 0);
    assert_eq!(chip.sample(), 0);
}

#[test]
fn psg_tone_edges_use_the_msx_half_clock_and_twelve_bit_period() {
    let mut chip = psg_tone();
    psg_write(&mut chip, 1, 0xf0); // Upper coarse bits do not change period 13.
    let mut edges = Vec::new();
    let mut previous = chip.sample();
    for cycle in 1..=13 * 16 * 6 {
        chip.advance(1);
        if chip.sample() != previous {
            edges.push(cycle);
            previous = chip.sample();
        }
    }
    assert_eq!(edges.len(), 6);
    assert!(edges.windows(2).all(|pair| pair[1] - pair[0] == 13 * 16));
    assert_eq!(chip.registers()[1], 0xf0); // Yamaha retains unused bits.
}

#[test]
fn ym2149_envelope_has_thirty_two_levels_at_the_documented_nonzero_period() {
    let mut chip = Psg::default();
    psg_write(&mut chip, 7, 0x3f);
    psg_write(&mut chip, 8, 0x10);
    psg_write(&mut chip, 11, 3);
    psg_write(&mut chip, 13, 12); // repeating ascending sawtooth.
    let first = chip.sample();
    let mut levels = Vec::new();
    for _ in 0..32 {
        levels.push(chip.sample());
        chip.advance(16 * 3);
    }
    assert_eq!(chip.sample(), first);
    assert!(levels.windows(2).all(|pair| pair[1] > pair[0]));
    psg_write(&mut chip, 13, 12); // writing the same shape still retriggers.
    chip.advance(16 * 3 * 7);
    assert!(chip.sample() > first);
    psg_write(&mut chip, 13, 12);
    assert_eq!(chip.sample(), first);
}

#[test]
fn chip_integrals_equal_single_cycle_sampling_and_do_not_depend_on_chunks() {
    let (mut psg_bulk, mut psg_unit) = (psg_tone(), psg_tone());
    let (mut scc_bulk, mut scc_unit) = (scc_wave(), scc_wave());
    let (mut fm_bulk, mut fm_unit) = (fm_sine(), fm_sine());
    let cycles = 12_347;
    let mut expected = [0i64; 3];
    for _ in 0..cycles {
        let samples = [psg_unit.sample(), scc_unit.sample(), fm_unit.sample()];
        let integrals = [psg_unit.advance(1), scc_unit.advance(1), fm_unit.advance(1)];
        for index in 0..3 {
            assert_eq!(integrals[index], i64::from(samples[index]));
            expected[index] += integrals[index];
        }
    }
    assert_eq!(psg_bulk.advance(cycles), expected[0]);
    assert_eq!(scc_bulk.advance(cycles), expected[1]);
    assert_eq!(fm_bulk.advance(cycles), expected[2]);
    assert_eq!(psg_bulk.snapshot(), psg_unit.snapshot());
    assert_eq!(scc_bulk.snapshot(), scc_unit.snapshot());
    assert_eq!(fm_bulk.snapshot(), fm_unit.snapshot());
}

#[test]
fn scc_signed_products_are_truncated_per_channel_before_summing() {
    let mut chip = Scc::default();
    for channel in 0..3 {
        for index in 0..32 {
            chip.write(channel * 32 + index, 1);
        }
        chip.write(0x8a + channel, 15);
        chip.write(0x80 + channel * 2, 9);
    }
    chip.write(0x8f, 7);
    assert_eq!(chip.sample(), 0); // Each (1*15)>>4 is zero before summation.
    chip.write(0x8f, 1);
    for index in 0..32 {
        chip.write(index, 0xff); // signed -1.
    }
    chip.write(0x80, 9); // frequency write refreshes held output.
    assert_eq!(chip.sample(), -1); // Arithmetic discard rounds toward negative infinity.
}

#[test]
fn scc_volume_and_wave_changes_wait_for_a_step_and_period_eight_holds_output() {
    let mut chip = Scc::default();
    for offset in 0..32 {
        chip.write(offset, 64);
    }
    chip.write(0x8a, 15);
    chip.write(0x80, 31);
    chip.write(0x8f, 1);
    assert_eq!(chip.sample(), 60);
    chip.write(0x8a, 8);
    assert_eq!(chip.sample(), 60);
    chip.advance(31);
    assert_eq!(chip.sample(), 60);
    chip.advance(1);
    assert_eq!(chip.sample(), 32);
    chip.write(0x80, 8);
    for offset in 0..32 {
        chip.write(offset, 0x80);
    }
    chip.advance(1000);
    assert_eq!(chip.sample(), 32);
    chip.write(0x80, 31);
    assert_eq!(chip.sample(), -64);
}

#[test]
fn ym2413_measured_aliases_and_native_clock_are_observable_publicly() {
    let mut chip = Ym2413::default();
    for group in [0x10, 0x20, 0x30] {
        for index in 0..7 {
            chip.write_register(group + 9 + index, 0x11 + index);
            assert_eq!(chip.registers()[usize::from(group + index)], 0x11 + index);
        }
    }
    assert_eq!(chip.read(), 0xff);
    chip.advance(71);
    assert_eq!(chip.snapshot().native_samples, 0);
    chip.advance(1);
    assert_eq!(chip.snapshot().native_samples, 1);
    assert_eq!(chip.snapshot().cycle_remainder, 0);
}

#[test]
fn ym2413_phase_increment_obeys_fnumber_block_and_half_multiplier() {
    let mut chip = fm_sine();
    chip.advance(72 * 100); // finish damp/attack before measuring steady pitch.
    let phase = chip.operator(1).unwrap().phase;
    chip.advance(72);
    assert_eq!(
        chip.operator(1).unwrap().phase.wrapping_sub(phase) & 0x7ffff,
        4096
    );
    chip.write_register(1, 0x20); // Multiplier zero means one half.
    let phase = chip.operator(1).unwrap().phase;
    chip.advance(72);
    assert_eq!(
        chip.operator(1).unwrap().phase.wrapping_sub(phase) & 0x7ffff,
        2048
    );
}

#[test]
fn ym2413_measured_am_histogram_spans_exactly_one_full_lfo_period() {
    // andete, 2015-11-28: 210-entry triangle, low bit discarded, 64 samples/entry.
    let mut chip = Ym2413::default();
    let mut histogram = [0; 14];
    for _ in 0..210 * 64 {
        chip.advance(72);
        let level = usize::from(chip.snapshot().am_level);
        assert!(level < histogram.len());
        histogram[level] += 1;
    }
    assert_eq!(histogram[0], 15 * 64);
    assert_eq!(histogram[13], 3 * 64);
    assert!(histogram[1..13].iter().all(|&samples| samples == 16 * 64));
}

#[test]
fn ym2413_channel_attenuation_follows_three_db_steps_without_pcm_gain() {
    let mut chip = fm_sine();
    chip.advance(72 * 100);
    let peak = |chip: &mut Ym2413| {
        let mut peak = 0;
        for _ in 0..256 {
            chip.advance(72);
            peak = peak.max(chip.sample().abs());
        }
        peak
    };
    let full = peak(&mut chip);
    chip.write_register(0x30, 2); // Two volume steps = 6 dB, about half voltage.
    let attenuated = peak(&mut chip);
    assert!(full > 0 && attenuated > 0);
    assert!((0.47..0.53).contains(&(f64::from(attenuated) / f64::from(full))));
}

#[test]
fn ym2413_rhythm_keys_are_independent_and_preserve_melodic_key_sources() {
    let mut chip = Ym2413::default();
    chip.write_register(0x27, 0x10);
    chip.write_register(0x0e, 0x20);
    assert!(chip.operator(14).unwrap().key);
    assert!(chip.operator(15).unwrap().key);
    chip.write_register(0x27, 0);
    for (bit, keyed) in [
        (1, &[14][..]),
        (2, &[17][..]),
        (4, &[16][..]),
        (8, &[15][..]),
        (16, &[12, 13][..]),
    ] {
        chip.write_register(0x0e, 0x20 | bit);
        for operator in 12..18 {
            assert_eq!(
                chip.operator(operator).unwrap().key,
                keyed.contains(&operator)
            );
        }
    }
    chip.write_register(0x0e, 0x1f); // Drum keys have no effect when rhythm is off.
    assert!((12..18).all(|operator| !chip.operator(operator).unwrap().key));
}

#[test]
fn all_five_ym2413_drums_generate_nonzero_distinct_native_waveforms() {
    let mut waves = Vec::new();
    for bit in [1, 2, 4, 8, 16] {
        let mut chip = Ym2413::default();
        for channel in 6..9 {
            chip.write_register(0x10 + channel, 0x65 + channel);
            chip.write_register(0x20 + channel, 8);
            chip.write_register(0x30 + channel, 0);
        }
        chip.write_register(0x0e, 0x20 | bit);
        let mut samples = Vec::new();
        for _ in 0..2048 {
            chip.advance(72);
            samples.push(chip.sample());
        }
        assert!(
            samples.iter().any(|&value| value != 0),
            "drum bit {bit} is silent"
        );
        assert!(
            waves.iter().all(|previous| *previous != samples),
            "drum bit {bit} duplicates another instrument"
        );
        waves.push(samples);
    }
}

#[test]
fn opll_pcm_windows_match_a_cycle_oracle_across_native_ticks_and_register_changes() {
    let mut audio = recorded_audio(48_000);
    audio
        .set_trace(Some(AudioTraceConfig {
            registers: false,
            samples: true,
            ..Default::default()
        }))
        .unwrap();
    for (register, value) in [0x21, 0x21, 0x3f, 0, 0xf0, 0xf0, 0, 0]
        .into_iter()
        .enumerate()
    {
        timeline_fm(&mut audio, register as u8, value, 0);
    }
    timeline_fm(&mut audio, 0x10, 0, 0);
    timeline_fm(&mut audio, 0x20, 0x19, 0);
    timeline_fm(&mut audio, 0x10, 0x91, 271);
    timeline_fm(&mut audio, 0x30, 2, 310);
    audio.advance_to(1200);

    let mut oracle = fm_sine();
    let mut integral = 0i64;
    let mut start = 0;
    let mut frame = 1;
    let mut levels = Vec::new();
    for cycle in 0..1200 {
        if cycle == 271 {
            oracle.write_register(0x10, 0x91);
        }
        if cycle == 310 {
            oracle.write_register(0x30, 2);
        }
        integral += i64::from(oracle.sample());
        oracle.advance(1);
        let end = cycle + 1;
        if end == (frame * u64::from(MASTER_CLOCK_HZ)).div_ceil(48_000) {
            let width = (end - start) as i64;
            let level = if integral >= 0 {
                (integral + width / 2) / width
            } else {
                -((-integral + width / 2) / width)
            };
            levels.push(level as i32);
            integral = 0;
            start = end;
            frame += 1;
        }
    }
    let observed: Vec<_> = audio
        .trace()
        .unwrap()
        .events()
        .iter()
        .filter_map(|event| {
            if let Event::Frame { levels, .. } = event.event {
                Some(levels.ym2413)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(observed, levels);
    assert!(levels.iter().any(|&level| level != 0));
    assert_eq!(audio.ym2413().snapshot(), oracle.snapshot());
    assert_eq!(
        audio.capture().unwrap().samples(),
        levels.iter().map(|&value| value as i16).collect::<Vec<_>>()
    );
}

#[test]
fn timeline_integrates_multiple_psg_changes_inside_a_single_pcm_window() {
    let mut audio = recorded_audio(48_000);
    timeline_psg(&mut audio, 7, 0x3f, 0);
    timeline_psg(&mut audio, 8, 15, 10);
    let amplitude = audio.psg().sample();
    timeline_psg(&mut audio, 8, 0, 20);
    audio.advance_to(75); // ceil(3579545/48000); output was high for only ten clocks.
    let expected = ((i64::from(amplitude) * 10 + 75 / 2) / 75) as i16;
    assert_eq!(audio.capture().unwrap().samples(), [expected]);
    assert!(expected > 0);
    assert_eq!(audio.snapshot().frames, 1);
}

#[test]
fn rational_timeline_produces_the_exact_sample_count_for_one_second() {
    for rate in [8_000, 44_100, 48_000, 96_000] {
        let mut audio = recorded_audio(rate);
        audio.advance_to(u64::from(MASTER_CLOCK_HZ));
        assert_eq!(audio.snapshot().frames, u64::from(rate));
        assert_eq!(audio.capture().unwrap().samples().len(), rate as usize);
        assert!(
            audio
                .capture()
                .unwrap()
                .samples()
                .iter()
                .all(|&value| value == 0)
        );
        assert_eq!(
            audio.capture().unwrap().last_cycle(),
            Some(u64::from(MASTER_CLOCK_HZ))
        );
    }
}

#[test]
fn optional_capture_trace_windows_and_caps_do_not_change_evolution_or_pcm() {
    let mut plain = recorded_audio(48_000);
    let mut traced = recorded_audio(48_000);
    let mut disabled = AudioSystem::new(48_000, unity_mix()).unwrap();
    traced
        .set_trace(Some(AudioTraceConfig {
            start_cycle: 80,
            end_cycle: Some(1000),
            max_events: 4,
            registers: true,
            reads: true,
            samples: true,
        }))
        .unwrap();
    for audio in [&mut plain, &mut traced, &mut disabled] {
        program_timeline(audio);
        timeline_psg(audio, 8, 10, 91);
        timeline_fm(audio, 0x10, 0xc4, 137);
        audio.scc_write(0x8a, 4, 251);
        audio.advance_to(10_001);
    }
    assert_eq!(plain.snapshot(), traced.snapshot());
    assert_eq!(plain.snapshot(), disabled.snapshot());
    assert_eq!(
        plain.capture().unwrap().samples(),
        traced.capture().unwrap().samples()
    );
    assert_eq!(plain.psg().snapshot(), disabled.psg().snapshot());
    assert_eq!(plain.ym2413().snapshot(), disabled.ym2413().snapshot());
    assert_eq!(
        plain.scc().unwrap().snapshot(),
        disabled.scc().unwrap().snapshot()
    );
    assert!(disabled.capture().is_none() && disabled.trace().is_none());
    let trace = traced.trace().unwrap();
    assert_eq!(trace.events().len(), 4);
    assert!(trace.dropped() > 0);
    assert!(
        trace
            .events()
            .iter()
            .all(|event| (80..1000).contains(&event.cycle))
    );
    assert!(trace.events().iter().any(|event| matches!(
        event.event,
        Event::Write {
            chip: Chip::Psg,
            ..
        }
    )));
}

#[test]
fn arbitrary_timeline_chunking_preserves_every_pcm_sample_and_chip_state() {
    let (mut bulk, mut small) = (recorded_audio(44_100), recorded_audio(44_100));
    for audio in [&mut bulk, &mut small] {
        program_timeline(audio);
    }
    bulk.advance_to(24_019);
    let mut now = 0;
    while now < 24_019 {
        now = (now + 1 + now % 113).min(24_019);
        small.advance_to(now);
    }
    assert_eq!(bulk.snapshot(), small.snapshot());
    assert_eq!(bulk.psg().snapshot(), small.psg().snapshot());
    assert_eq!(bulk.ym2413().snapshot(), small.ym2413().snapshot());
    assert_eq!(
        bulk.scc().unwrap().snapshot(),
        small.scc().unwrap().snapshot()
    );
    assert_eq!(
        bulk.capture().unwrap().samples(),
        small.capture().unwrap().samples()
    );
}

#[test]
fn failed_reconfiguration_preserves_the_complete_valid_configuration() {
    let mut audio = AudioSystem::default();
    let before = audio.snapshot();
    assert_eq!(
        audio.configure(
            44_100,
            MixConfig {
                psg_gain: 4097,
                ..unity_mix()
            }
        ),
        Err(AudioError::Gain)
    );
    assert_eq!(audio.snapshot(), before);
    audio.advance_to(1);
    assert_eq!(
        audio.configure(44_100, unity_mix()),
        Err(AudioError::ConfigurationAfterStart)
    );
}

#[test]
fn resetting_chips_at_a_sample_boundary_recreates_their_fresh_state() {
    let mut audio = recorded_audio(48_000);
    program_timeline(&mut audio);
    let boundary = (u64::from(MASTER_CLOCK_HZ) * 20).div_ceil(48_000);
    audio.advance_to(boundary);
    let frames = audio.snapshot().frames;
    let captured = audio.capture().unwrap().samples().len();
    audio.reset(boundary);
    assert_eq!(audio.psg().snapshot(), Psg::default().snapshot());
    assert_eq!(audio.ym2413().snapshot(), Ym2413::default().snapshot());
    assert_eq!(audio.scc().unwrap().snapshot(), Scc::default().snapshot());
    assert_eq!(audio.snapshot().cycle, boundary);
    assert_eq!(audio.snapshot().frames, frames);
    assert_eq!(audio.capture().unwrap().samples().len(), captured);
    audio.advance_to(boundary + 1000);
    assert!(
        audio.capture().unwrap().samples()[captured..]
            .iter()
            .all(|&value| value == 0)
    );
}

#[test]
fn capture_uses_a_half_open_cycle_window_and_counts_only_eligible_overflow() {
    let mut audio = AudioSystem::new(48_000, unity_mix()).unwrap();
    audio
        .configure_capture(Some(CaptureConfig {
            start_cycle: 75,
            end_cycle: Some(224),
            max_samples: 1,
        }))
        .unwrap();
    timeline_psg(&mut audio, 7, 0x3f, 0);
    timeline_psg(&mut audio, 8, 15, 0);
    audio.advance_to(300); // Deadlines 75, 150, 224, 299; only 75 and 150 are eligible.
    let capture = audio.capture().unwrap();
    assert_eq!(audio.snapshot().frames, 4);
    assert_eq!(capture.samples().len(), 1);
    assert_eq!(capture.samples()[0], audio.psg().sample() as i16);
    assert_eq!(capture.dropped(), 1);
    assert_eq!(capture.first_cycle(), Some(75));
    assert_eq!(capture.last_cycle(), Some(75));

    let before = capture.samples().to_vec();
    assert!(
        audio
            .configure_capture(Some(CaptureConfig {
                start_cycle: 500,
                end_cycle: Some(500),
                max_samples: 1,
            }))
            .is_err()
    );
    assert_eq!(audio.capture().unwrap().samples(), before);
}

fn synthetic_machine(program: &[u8]) -> Machine {
    let mut bios = vec![0; 32_768];
    bios[..program.len()].copy_from_slice(program);
    let images = BiosImages {
        bios,
        extension: vec![0; 16_384],
        disk: vec![0; 16_384],
        kanji_driver: vec![0; 32_768],
        music: vec![0; 16_384],
        kanji_font: vec![0; 262_144],
        firmware: vec![0; 1_048_576],
    };
    let mut machine = Machine::new(images).unwrap();
    machine.bus.audio.configure(48_000, unity_mix()).unwrap();
    machine
        .bus
        .audio
        .configure_capture(Some(CaptureConfig {
            max_samples: 2000,
            ..Default::default()
        }))
        .unwrap();
    machine
}
fn run_until_halt(machine: &mut Machine) {
    for _ in 0..10_000 {
        machine.step();
        if machine.cpu.halted {
            return;
        }
    }
    panic!("synthetic Z80 fixture did not halt");
}

#[test]
fn real_z80_output_instructions_reach_psg_and_opll_at_machine_cycle_timestamps() {
    let mut program = Vec::new();
    for (port, value) in [
        (0xa0, 7),
        (0xa1, 0x3f),
        (0xa0, 8),
        (0xa1, 15),
        (0x7c, 0x10),
        (0x7d, 0x55),
    ] {
        program.extend([0x3e, value, 0xd3, port]); // LD A,value / OUT(port),A.
        if port == 0x7c {
            program.extend([0; 4]); // Four NOPs satisfy the 12-clock address wait.
        }
    }
    program.push(0x76);
    let mut machine = synthetic_machine(&program);
    machine
        .bus
        .audio
        .set_trace(Some(AudioTraceConfig::default()))
        .unwrap();
    run_until_halt(&mut machine);
    assert_eq!(machine.bus.audio.psg().registers()[7], 0xbf);
    assert_eq!(machine.bus.audio.psg().registers()[8], 15);
    assert_eq!(machine.bus.audio.ym2413().registers()[0x10], 0x55);
    assert_eq!(machine.bus.audio.snapshot().cycle, machine.cycles());
    let writes: Vec<_> = machine
        .bus
        .audio
        .trace()
        .unwrap()
        .events()
        .iter()
        .filter(|event| matches!(event.event, Event::Write { .. }))
        .collect();
    assert_eq!(writes.len(), 3);
    assert!(
        writes
            .iter()
            .all(|event| event.cycle > 0 && event.cycle < machine.cycles())
    );
    assert!(writes.windows(2).all(|pair| pair[0].cycle < pair[1].cycle));
    for _ in 0..100 {
        machine.step();
    }
    assert!(
        machine
            .bus
            .audio
            .capture()
            .unwrap()
            .samples()
            .iter()
            .any(|&value| value > 0)
    );
}

#[test]
fn z80_slot_selected_cartridge_writes_make_scc_pcm_and_disabling_the_window_keeps_playing() {
    let mut program = vec![0x3e, 0xd0, 0xd3, 0xa8]; // page2=slot1, page3=RAM.
    let mut store = |address: u16, value: u8| {
        let [low, high] = address.to_le_bytes();
        program.extend([0x3e, value, 0x32, low, high]);
    };
    store(0x9000, 0x3f);
    for offset in 0..32 {
        store(0x9800 + offset, 64);
    }
    for (address, value) in [(0x9880, 31), (0x9881, 0), (0x988a, 15), (0x988f, 1)] {
        store(address, value);
    }
    program.push(0x76);
    let mut machine = synthetic_machine(&program);
    let mut rom = vec![0; 32_768];
    for (bank, bytes) in rom.chunks_mut(8192).enumerate() {
        bytes.fill(bank as u8);
    }
    machine.bus.load_scc_cartridge(rom).unwrap();
    run_until_halt(&mut machine);
    assert!(machine.bus.scc_cartridge().unwrap().scc_enabled());
    assert_eq!(machine.bus.audio.scc().unwrap().sample(), 60);
    assert_eq!(machine.bus.read_memory(0x9800), 64);
    assert_eq!(machine.bus.read_memory(0x8000), 3); // The enable write also selects bank 63.
    machine.bus.write_memory(0x9000, 0);
    assert!(!machine.bus.scc_cartridge().unwrap().scc_enabled());
    machine.bus.write_memory(0x988a, 0); // The disabled register window ignores chip writes.
    assert_eq!(machine.bus.audio.scc().unwrap().sample(), 60);
    for _ in 0..1000 {
        machine.step();
    }
    assert_eq!(
        machine.bus.audio.capture().unwrap().samples().last(),
        Some(&60)
    );
}

#[test]
fn wav_payload_exactly_preserves_bounded_capture_in_mono_signed_pcm() {
    let mut audio = recorded_audio(44_100);
    program_timeline(&mut audio);
    audio.advance_to(10_000);
    let samples = audio.capture().unwrap().samples();
    assert!(samples.iter().any(|&value| value != 0));
    let mut wav = Vec::new();
    sony_msx::diagnostics::audio::write_wav(&mut wav, audio.sample_rate(), samples).unwrap();
    assert_eq!(&wav[..4], b"RIFF");
    assert_eq!(&wav[8..16], b"WAVEfmt ");
    assert_eq!(&wav[20..24], &[1, 0, 1, 0]); // PCM, one channel.
    assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 44_100);
    assert_eq!(
        u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize,
        samples.len() * 2
    );
    let decoded: Vec<_> = wav[44..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|bytes| i16::from_le_bytes(*bytes))
        .collect();
    assert_eq!(decoded, samples);
    assert_eq!(wav.len(), 44 + samples.len() * 2);
}
