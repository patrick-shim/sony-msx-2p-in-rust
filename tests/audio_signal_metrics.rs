//! Independent signal-domain checks of published digital clock/level laws.
//! These measure synthesized PCM, not register mirrors or a reference emulator.
//! Analog Sony calibration and hardware-recording equivalence are not claimed.
use sony_msx::audio::{AudioSystem, capture::CaptureConfig, mixer::MixConfig};
const CLOCK: f64 = 3_579_545.0;
fn output(rate: u32, source: u8) -> AudioSystem {
    let mut audio = AudioSystem::new(
        rate,
        MixConfig {
            psg_gain: if source == 0 { 256 } else { 0 },
            scc_gain: if source == 1 { 256 } else { 0 },
            ym2413_gain: if source == 2 { 256 } else { 0 },
            master_gain: 256,
            dc_block: false,
        },
    )
    .unwrap();
    audio
        .configure_capture(Some(CaptureConfig {
            max_samples: rate as usize + 1,
            ..Default::default()
        }))
        .unwrap();
    audio
}
fn amplitude(samples: &[i16], rate: u32, frequency: f64) -> f64 {
    let mean = samples.iter().map(|s| f64::from(*s)).sum::<f64>() / samples.len() as f64;
    let (mut re, mut im) = (0.0, 0.0);
    for (i, sample) in samples.iter().enumerate() {
        let phase = std::f64::consts::TAU * frequency * (i as f64 + 0.5) / f64::from(rate);
        let value = f64::from(*sample) - mean;
        re += value * phase.cos();
        im += value * phase.sin();
    }
    2.0 * re.hypot(im) / samples.len() as f64
}
fn sinc(value: f64) -> f64 {
    value.sin() / value
}
fn finish(audio: &mut AudioSystem) -> &[i16] {
    let start = audio.snapshot().cycle;
    audio
        .configure_capture(Some(CaptureConfig {
            start_cycle: start,
            max_samples: audio.sample_rate() as usize + 1,
            ..Default::default()
        }))
        .unwrap();
    audio.advance_to(start + 3_579_545);
    audio.capture().unwrap().samples()
}

#[test]
fn psg_pcm_pitch_and_fundamental_follow_the_hardware_divider_and_box_aperture() {
    // Yamaha YM2149 manual tone f=master/(16P); the MSX master is CPU/2.
    // A 0..A square has fundamental2A/pi. Integration over the PCM aperture
    // contributes sinc(pi*f/fs), independently of the selected output rate.
    // https://www.vgmpf.com/Wiki/images/1/1f/YM2149_-_Manual.pdf
    for rate in [8000, 44100, 48000, 96000] {
        for period in [37u16, 254] {
            let mut audio = output(rate, 0);
            for (register, value) in [
                (0, period as u8),
                (1, (period >> 8) as u8),
                (7, 0x3e),
                (8, 15),
            ] {
                audio.psg_select(register, 0);
                audio.psg_write(value, 0);
            }
            let samples = finish(&mut audio);
            assert_eq!(samples.len(), rate as usize);
            let frequency = CLOCK / (32.0 * f64::from(period));
            let measured = amplitude(samples, rate, frequency);
            let expected = 8190.0 / std::f64::consts::PI
                * sinc(std::f64::consts::PI * frequency / f64::from(rate));
            assert!(
                (measured / expected - 1.0).abs() < 0.012,
                "rate={rate} P={period} frequency={frequency} amplitude={measured} expected={expected}"
            );
            assert!(amplitude(samples, rate, frequency + 5.0) < measured * 0.04);
        }
    }
}

#[test]
fn scc_pcm_preserves_signed_product_levels_and_period_plus_one_at_every_output_rate() {
    // De Schrijder/Pazos measurements: each signed wave*volume product loses
    // four low bits BEFORE channel summation; each wave byte lasts(P+1)clocks.
    // https://www.msx.org/forum/development/msx-development/playing-samples-msx?page=1
    for rate in [8000, 44100, 48000, 96000] {
        let mut audio = output(rate, 1);
        audio.attach_scc_in_slot(1, 0);
        for i in 0..32 {
            audio.scc_write_in_slot(1, i, if i < 16 { 127 } else { 128 }, 0);
        }
        for (r, v) in [(0x80, 63), (0x81, 0), (0x8a, 15), (0x8f, 1)] {
            audio.scc_write_in_slot(1, r, v, 0);
        }
        let samples = finish(&mut audio);
        assert_eq!(samples.iter().copied().max(), Some(119));
        assert_eq!(samples.iter().copied().min(), Some(-120));
        let frequency = CLOCK / (32.0 * 64.0);
        let measured = amplitude(samples, rate, frequency);
        let expected =
            478.0 / std::f64::consts::PI * sinc(std::f64::consts::PI * frequency / f64::from(rate));
        assert!(
            (measured / expected - 1.0).abs() < 0.018,
            "rate={rate} measured={measured} expected={expected}"
        );
    }
}

#[test]
fn opll_pcm_fundamental_accounts_for_native_hold_and_output_integration() {
    // Yamaha f=clock/72*FNUM*2^BLOCK/2^19, unity multiplier. A pure carrier
    // makes the native72-clock hold and host sample aperture measurable.
    // https://map.grauw.nl/resources/sound/yamaha_ym2413.pdf
    for rate in [8000, 44100, 48000, 96000] {
        let mut audio = output(rate, 2);
        let mut now = 0;
        // Respect Yamaha's12/84-clock recovery intervals even though the
        // behavioral API also permits immediate debug/setup writes.
        for (r, v) in [0, 0x21, 0x3f, 0, 0, 0xf0, 0, 0x0f]
            .into_iter()
            .enumerate()
            .map(|(r, v)| (r as u8, v))
            .chain([(0x10, 34), (0x20, 0x19), (0x30, 0)])
        {
            audio.ym2413_select(r, now);
            now += 12;
            audio.ym2413_write(v, now);
            now += 84;
        }
        audio.advance_to(now + 72 * 32);
        let samples = finish(&mut audio);
        let frequency = CLOCK / 72.0 * (290.0 * 16.0) / 524288.0;
        let measured = amplitude(samples, rate, frequency);
        let expected = 2048.0
            * sinc(std::f64::consts::PI * frequency / (CLOCK / 72.0))
            * sinc(std::f64::consts::PI * frequency / f64::from(rate));
        assert!(
            (measured / expected - 1.0).abs() < 0.012,
            "rate={rate} measured={measured} expected={expected}"
        );
        assert!(amplitude(samples, rate, frequency + 5.0) < measured * 0.04);
    }
}
