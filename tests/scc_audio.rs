use sony_msx::devices::scc::Scc;
use sony_msx::{
    audio::{AudioSystem, capture::CaptureConfig, mixer::MixConfig},
    machine::{BiosImages, Machine},
};

fn period(scc: &mut Scc, channel: u8, value: u16) {
    scc.write(0x80 + channel * 2, value as u8);
    scc.write(0x81 + channel * 2, (value >> 8) as u8);
}

fn channel_a(value: i8, divisor: u16) -> Scc {
    let mut scc = Scc::default();
    for offset in 0..32 {
        scc.write(offset, value as u8);
    }
    period(&mut scc, 0, divisor);
    scc.write(0x8f, 1);
    scc
}

#[test]
fn amplitude_is_signed_and_truncated_per_channel_before_summing() {
    let mut scc = Scc::default();
    scc.write(0x8f, 1);
    for volume in 0..16 {
        scc.write(0x8a, volume);
        for value in -128i16..=127 {
            scc.write(0, value as u8);
            period(&mut scc, 0, 0);
            let expected = (i32::from(value) * i32::from(volume)).div_euclid(16);
            assert_eq!(scc.sample(), expected, "value {value}, volume {volume}");
        }
    }
    for value in [1i8, -1, -128, 127] {
        for channel in 0..5 {
            scc.write(0x8a + channel, 15);
            scc.write(channel.min(3) * 32, value as u8);
            period(&mut scc, channel, 0);
        }
        scc.write(0x8f, 0xff);
        assert_eq!(scc.sample(), 5 * (i32::from(value) * 15).div_euclid(16));
        scc.write(0x8f, 1);
    }
}

#[test]
fn exact_period_plus_one_clock_and_low_period_stop() {
    for divisor in [9u16, 10, 255, 256, 4095] {
        let mut scc = channel_a(32, divisor);
        scc.write(1, 64);
        let duration = u32::from(divisor) + 1;
        assert_eq!(scc.sample(), 30);
        assert_eq!(scc.advance(duration - 1), 30 * i64::from(duration - 1));
        assert_eq!(scc.snapshot().position[0], 0);
        assert_eq!(scc.advance(1), 30);
        assert_eq!(scc.snapshot().position[0], 1);
        assert_eq!(scc.sample(), 60);
        scc.advance(31 * duration);
        assert_eq!(scc.snapshot().position[0], 0);
        assert_eq!(scc.snapshot().counter[0], 0);
    }
    for divisor in 0..=8 {
        let mut scc = channel_a(127, divisor);
        assert_eq!(scc.advance(u32::MAX), 119 * i64::from(u32::MAX));
        assert_eq!(scc.snapshot().position[0], 0);
        assert_eq!(scc.snapshot().counter[0], 0);
        assert_eq!(scc.sample(), 119);
    }
}

#[test]
fn volume_and_wave_writes_wait_for_the_next_output_latch() {
    let mut scc = channel_a(32, 9);
    scc.write(1, 64);
    assert_eq!(scc.sample(), 30);
    scc.write(0, 127);
    scc.write(0x8a, 8);
    assert_eq!(scc.sample(), 30);
    assert_eq!(scc.advance(10), 300);
    assert_eq!(scc.sample(), 32); // next position, new volume.
    scc.write(1, 96);
    scc.write(0x8a, 0);
    assert_eq!(scc.sample(), 32);
    scc.write(0x80, 9); // same frequency write refreshes the held current byte.
    assert_eq!(scc.sample(), 0);
    assert_eq!(scc.snapshot().position[0], 1);
    scc.write(0x8a, 15);
    scc.write(0x80, 0); // stopped output still refreshes on frequency write.
    assert_eq!(scc.sample(), 90);
    assert_eq!(scc.advance(1000), 90_000);
}

#[test]
fn either_frequency_half_restarts_only_the_current_byte_unless_bit_five_is_set() {
    let mut scc = channel_a(32, 9);
    scc.advance(17);
    assert_eq!(scc.snapshot().position[0], 1);
    assert_eq!(scc.snapshot().counter[0], 7);
    scc.write(0x81, 0);
    assert_eq!(scc.snapshot().position[0], 1);
    assert_eq!(scc.snapshot().counter[0], 0);
    scc.advance(9);
    scc.write(0x80, 9);
    scc.advance(9);
    assert_eq!(scc.snapshot().position[0], 1);
    scc.advance(1);
    assert_eq!(scc.snapshot().position[0], 2);
    scc.write(0xe0, 0x20);
    scc.advance(7);
    scc.write(0x81, 0);
    assert_eq!(scc.snapshot().position[0], 0);
    assert_eq!(scc.snapshot().counter[0], 0);
    assert_eq!(scc.snapshot().rotation_cycles, 0);
}

#[test]
fn disabled_channels_continue_advancing_and_enable_is_an_immediate_gate() {
    let mut scc = channel_a(32, 9);
    scc.write(1, 64);
    scc.write(0x8f, 0);
    assert_eq!(scc.advance(10), 0);
    assert_eq!(scc.sample(), 0);
    assert_eq!(scc.snapshot().position[0], 1);
    assert_eq!(scc.snapshot().output[0], 60);
    scc.write(0x8f, 1);
    assert_eq!(scc.sample(), 60);
}

#[test]
fn channel_five_shares_channel_four_ram_but_has_an_independent_clock() {
    let mut scc = Scc::default();
    for offset in 0..32 {
        scc.write(0x60 + offset, offset * 4);
    }
    period(&mut scc, 3, 9);
    period(&mut scc, 4, 19);
    scc.write(0x8f, 0x18);
    assert_eq!(scc.advance(10), 0);
    assert_eq!(scc.snapshot().position[3..], [1, 0]);
    assert_eq!(scc.sample(), 3);
    assert_eq!(scc.advance(10), 30);
    assert_eq!(scc.snapshot().position[3..], [2, 1]);
    assert_eq!(scc.sample(), 7 + 3);
    scc.write(0x63, 0xa5);
    assert_eq!(scc.snapshot().wave[3][3], 0xa5u8 as i8);
    assert_eq!(scc.snapshot().wave[4][3], 0xa5u8 as i8);
    assert_eq!(scc.peek(0xa3), 0xff); // no separate plain SCC channel-five window.
}

#[test]
fn register_mirrors_masks_and_ignored_holes_are_exact() {
    let mut scc = Scc::default();
    for channel in 0..5 {
        scc.write(0x90 + 2 * channel, 0x34);
        scc.write(0x91 + 2 * channel, 0xfa);
        scc.write(0x9a + channel, 0xf3);
        assert_eq!(scc.snapshot().periods[usize::from(channel)], 0xa34);
        assert_eq!(scc.snapshot().volumes[usize::from(channel)], 3);
    }
    let mut effective_only = scc.clone();
    effective_only.write(0x9f, 0x05);
    scc.write(0x9f, 0xa5);
    assert_eq!(scc.snapshot().enabled, 0x05);
    // Only bits0..4 select voices. Unused upper bits cannot change phase,
    // held output, or integrated audio, through either control-register mirror.
    // https://www.msx.org/wiki/ROM_mappers#Konami_.28with_SCC.29
    for cycles in [1, 19, 4096] {
        assert_eq!(scc.advance(cycles), effective_only.advance(cycles));
        assert_eq!(scc.snapshot(), effective_only.snapshot());
    }
    for offset in 0x80..=0xdf {
        assert_eq!(scc.read(offset), 0xff);
    }
    let before = scc.snapshot();
    for offset in 0xa0..=0xdf {
        scc.write(offset, offset);
    }
    assert_eq!(scc.snapshot(), before);
}

#[test]
fn deformation_read_has_side_effects_but_peek_is_pure() {
    let mut scc = Scc::default();
    let before = scc.snapshot();
    for offset in 0..=255 {
        scc.peek(offset);
    }
    assert_eq!(scc.snapshot(), before);
    assert_eq!(scc.read(0xdf), 0xff);
    assert_eq!(scc.snapshot(), before);
    assert_eq!(scc.read(0xe0), 0xff);
    assert_eq!(scc.snapshot().deformation, 0xff);
    scc.write(0, 123);
    assert_eq!(scc.snapshot().wave[0][0], -1); // all RAM read-only after read.
    scc.write(0xff, 0);
    scc.write(0, 123);
    assert_eq!(scc.peek(0), 123);
}

#[test]
fn four_deformation_rotation_modes_have_correct_ram_protection() {
    for mode in [0, 0x40, 0x80, 0xc0] {
        let mut scc = Scc::default();
        for channel in 0..4 {
            for offset in 0..32 {
                scc.write(channel * 32 + offset, offset);
            }
            period(&mut scc, channel, 9);
        }
        period(&mut scc, 4, 9);
        scc.write(0xe0, mode);
        scc.advance(20);
        for channel in 0..4 {
            let rotated =
                mode == 0x40 || mode == 0x80 && channel >= 3 || mode == 0xc0 && channel < 3;
            let read_only = mode & 0x40 != 0 || mode & 0x80 != 0 && channel >= 3;
            assert_eq!(scc.peek(channel * 32), if rotated { 2 } else { 0 });
            scc.write(channel * 32, 99);
            assert_eq!(
                scc.snapshot().wave[usize::from(channel)][0],
                if read_only { 0 } else { 99 }
            );
        }
    }
}

#[test]
fn all_rotate_uses_channel_five_period_for_shared_waveform_readback() {
    let mut scc = Scc::default();
    for offset in 0..32 {
        scc.write(0x60 + offset, offset);
    }
    period(&mut scc, 3, 9);
    period(&mut scc, 4, 19);
    scc.write(0xe0, 0x40);
    scc.advance(20);
    assert_eq!(scc.peek(0x60), 1);
    scc.write(0xe0, 0x40); // same-value write does not restart rotation time.
    assert_eq!(scc.peek(0x60), 1);
    scc.write(0xe0, 0x80);
    assert_eq!(scc.peek(0x60), 0);
    scc.advance(20);
    assert_eq!(scc.peek(0x60), 2);
}

#[test]
fn deformation_frequency_masks_are_latched_on_period_writes_with_bit_one_precedence() {
    let mut scc = Scc::default();
    period(&mut scc, 0, 0xabc);
    for (mode, expected) in [(1, 0xa), (2, 0xbc), (3, 0xbc), (0, 0xabc)] {
        let old_period = scc.snapshot().effective_periods[0];
        scc.write(0xe0, mode);
        assert_eq!(scc.snapshot().effective_periods[0], old_period);
        scc.write(0x80, 0xbc);
        assert_eq!(scc.snapshot().periods[0], 0xabc);
        assert_eq!(scc.snapshot().effective_periods[0], expected);
    }
}

#[test]
fn full_wave_bulk_integration_is_exact_even_with_pending_latches() {
    let mut scc = channel_a(0, 9);
    for offset in 0..32 {
        scc.write(offset, (offset as i8 - 16) as u8);
    }
    period(&mut scc, 0, 9);
    let sum: i64 = (-16i32..16)
        .map(|value| i64::from((value * 15).div_euclid(16)))
        .sum();
    assert_eq!(scc.advance(320), sum * 10);
    let mut fine = scc.clone();
    scc.write(0, 127);
    fine.write(0, 127);
    scc.write(0x8a, 8);
    fine.write(0x8a, 8);
    let bulk_integral = scc.advance(123_457);
    let fine_integral: i64 = (0..123_457).map(|_| fine.advance(1)).sum();
    assert_eq!(bulk_integral, fine_integral);
    assert_eq!(scc.snapshot(), fine.snapshot());
    let mut max = channel_a(-128, 9);
    assert_eq!(max.advance(u32::MAX), -120 * i64::from(u32::MAX));
    assert_eq!(max.snapshot().position[0], ((u32::MAX / 10) % 32) as u8);
    assert_eq!(max.snapshot().counter[0], (u32::MAX % 10) as u16);
}

#[test]
fn arbitrary_channel_phases_and_register_writes_are_chunk_invariant() {
    let mut bulk = Scc::default();
    for channel in 0..4 {
        for offset in 0..32 {
            bulk.write(
                channel * 32 + offset,
                (offset * 7).wrapping_add(channel * 23),
            );
        }
    }
    for channel in 0..5 {
        period(&mut bulk, channel, 9 + u16::from(channel) * 17);
    }
    bulk.write(0x8f, 31);
    let mut fine = bulk.clone();
    let mut state = 0x0516_4900u32;
    for index in 0..120 {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let cycles = (state >> 16) % 7001;
        assert_eq!(
            bulk.advance(cycles),
            (0..cycles).map(|_| fine.advance(1)).sum(),
            "interval {index}"
        );
        assert_eq!(bulk.snapshot(), fine.snapshot());
        let offset = (state >> 8) as u8;
        bulk.write(offset, state as u8);
        fine.write(offset, state as u8);
        assert_eq!(bulk.read(index as u8), fine.read(index as u8));
    }
    let before = bulk.snapshot();
    assert_eq!(bulk.advance(0), 0);
    assert_eq!(bulk.snapshot(), before);
}

#[test]
fn cold_and_soft_reset_are_distinct_and_snapshots_are_owned() {
    let mut scc = channel_a(32, 9);
    scc.advance(17);
    scc.write(0xe0, 0x40);
    let before = scc.snapshot();
    let mut copy = before;
    copy.wave[0][0] = 0;
    assert_ne!(copy, before);
    assert_eq!(scc.snapshot(), before);
    scc.reset_latches();
    let after = scc.snapshot();
    assert_eq!(after.deformation, 0);
    assert_eq!(after.enabled, 0);
    assert_eq!(after.wave, before.wave);
    assert_eq!(after.periods, before.periods);
    assert_eq!(after.counter, before.counter);
    assert_eq!(after.position, before.position);
    scc.reset();
    assert_eq!(scc.snapshot(), Scc::default().snapshot());
    assert_eq!(scc.sample(), 0);
}

fn timeline() -> AudioSystem {
    let mut audio = AudioSystem::new(
        48_000,
        MixConfig {
            psg_gain: 256,
            scc_gain: 256,
            ym2413_gain: 256,
            master_gain: 256,
            dc_block: false,
        },
    )
    .unwrap();
    audio
        .configure_capture(Some(CaptureConfig {
            max_samples: 20,
            ..Default::default()
        }))
        .unwrap();
    audio
}

fn timeline_voice(audio: &mut AudioSystem, value: i8, now: u64) {
    for offset in 0..32 {
        audio.scc_write(offset, value as u8, now);
    }
    audio.scc_write(0x80, 31, now);
    audio.scc_write(0x8f, 1, now);
}

#[test]
fn timeline_syncs_before_side_effectful_reads_and_peek_cannot_change_sound() {
    let mut audio = timeline();
    audio.attach_scc(0);
    timeline_voice(&mut audio, 64, 0);
    audio.scc_write(0x8a, 0, 10); // output60 held until next step or period write.
    let before = audio.scc().unwrap().snapshot();
    assert_eq!(audio.scc_peek(0xe0), 0xff);
    assert_eq!(audio.scc().unwrap().snapshot(), before);
    assert_eq!(audio.scc_read(0xe0, 20), 0xff);
    let after = audio.scc().unwrap().snapshot();
    assert_eq!(after.cycles, 20);
    assert_eq!(after.counter[0], 20);
    assert_eq!(after.deformation, 0xff);
    audio.scc_write(0x80, 31, 25); // latch newvolume0, restartposition via FFbit5.
    assert_eq!(audio.scc().unwrap().sample(), 0);
    assert_eq!(audio.scc().unwrap().snapshot().counter[0], 0);
    audio.advance_to(75);
    assert_eq!(audio.capture().unwrap().samples(), [20]); // 60*25/75.
}

#[test]
fn timeline_detach_and_replacement_preserve_each_partial_sample_window() {
    let mut audio = timeline();
    audio.attach_scc(0);
    timeline_voice(&mut audio, 64, 0);
    audio.detach_scc(25);
    assert!(audio.scc().is_none());
    assert_eq!(audio.scc_read(0xe0, 25), 0xff);
    audio.advance_to(75);
    assert_eq!(audio.capture().unwrap().samples(), [20]);
    audio.attach_scc(100);
    timeline_voice(&mut audio, -128, 100);
    audio.advance_to(150);
    assert_eq!(audio.capture().unwrap().samples(), [20, -80]); // -120*50/75.
    audio.attach_scc(175); // physical replacement has fresh disabled sound RAM.
    assert_eq!(audio.scc().unwrap().snapshot(), Scc::default().snapshot());
    audio.advance_to(224);
    assert_eq!(audio.capture().unwrap().samples(), [20, -80, -41]); // -120*25/74.
}

#[test]
fn failed_cartridge_replacement_preserves_mapper_and_live_sound_state() {
    let images = BiosImages {
        bios: vec![0; 32_768],
        extension: vec![0; 16_384],
        disk: vec![0; 16_384],
        kanji_driver: vec![0; 32_768],
        music: vec![0; 16_384],
        kanji_font: vec![0; 262_144],
        firmware: vec![0; 1_048_576],
    };
    let mut machine = Machine::new(images).unwrap();
    machine.bus.load_scc_cartridge(vec![0x42; 131_072]).unwrap();
    machine.bus.slots.primary = 0x10; // page2externalprimaryslot1.
    machine.bus.write_memory(0x9000, 0x3f);
    for offset in 0..32 {
        machine.bus.write_memory(0x9800 + offset, 64);
    }
    machine.bus.write_memory(0x9880, 31);
    machine.bus.write_memory(0x988f, 1);
    for _ in 0..23 {
        machine.step();
    }
    let audio_before = machine.bus.audio.snapshot();
    let chip_before = machine.bus.audio.scc().unwrap().snapshot();
    let banks_before = *machine.bus.scc_cartridge().unwrap().banks();
    assert!(machine.bus.load_scc_cartridge(vec![0; 17]).is_err());
    assert_eq!(machine.bus.audio.snapshot(), audio_before);
    assert_eq!(machine.bus.audio.scc().unwrap().snapshot(), chip_before);
    assert_eq!(*machine.bus.scc_cartridge().unwrap().banks(), banks_before);
    assert_eq!(machine.bus.read_memory(0x9800), 64);
    machine.bus.load_scc_cartridge(vec![0xa5; 32_768]).unwrap();
    assert_eq!(*machine.bus.scc_cartridge().unwrap().banks(), [0, 1, 2, 3]);
    assert!(!machine.bus.scc_cartridge().unwrap().scc_enabled());
    assert_eq!(
        machine.bus.audio.scc().unwrap().snapshot(),
        Scc::default().snapshot()
    );
    assert_eq!(machine.bus.read_memory(0x9800), 0xa5);
    machine.bus.unload_scc_cartridge();
    assert_eq!(machine.bus.read_memory(0x9800), 0xff);
    assert!(machine.bus.audio.scc().is_none());
}
