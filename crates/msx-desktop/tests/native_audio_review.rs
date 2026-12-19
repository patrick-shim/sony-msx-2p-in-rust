//! Explicit real-device level measurement, separate from deterministic chip tests.
use msx_desktop::backend::AudioOutput;
use sony_msx::audio::{AudioSystem, capture::CaptureConfig, mixer::MixConfig};
use std::time::{Duration, Instant};

struct Level {
    source_peak: u16,
    output_peak: u16,
    description: String,
}
fn measure(volume: f32) -> Level {
    let output = AudioOutput::open(8192).expect("real default output device unavailable");
    output.set_volume(volume);
    output.set_boost_db(AudioOutput::DEFAULT_BOOST_DB);
    let mut audio = AudioSystem::new(output.sample_rate(), MixConfig::default()).unwrap();
    audio
        .configure_capture(Some(CaptureConfig {
            max_samples: 32_000,
            ..Default::default()
        }))
        .unwrap();
    audio.set_live_queue(Some(output.queue()));
    for (register, value) in [(0, 211), (1, 0), (7, 0x3e), (8, 12)] {
        audio.psg_select(register, 0);
        audio.psg_write(value, 0);
    }
    // A moderate single-voice PSG tone, never a full-scale output test.
    for frame in 1..=15 {
        audio.advance_to(3_579_545 * frame / 50);
        std::thread::sleep(Duration::from_millis(20));
    }
    let drain = Instant::now() + Duration::from_millis(250);
    while output.metrics().queue.queued != 0 && Instant::now() < drain {
        std::thread::sleep(Duration::from_millis(5));
    }
    let metrics = output.metrics();
    let samples = audio.capture().unwrap().samples();
    let peak = samples
        .iter()
        .map(|sample| sample.unsigned_abs())
        .max()
        .unwrap();
    let rms = (samples
        .iter()
        .map(|sample| f64::from(*sample).powi(2))
        .sum::<f64>()
        / samples.len() as f64)
        .sqrt();
    assert!(metrics.callbacks > 0 && metrics.nonzero_frames > 0 && !metrics.failed);
    assert_eq!(metrics.queue.queued, 0);
    assert!(metrics.source_peak > 0 && metrics.source_peak <= peak);
    assert_eq!(
        metrics.limited_frames, 0,
        "moderate probe should stay below the ceiling"
    );
    let expected = f64::from(metrics.source_peak)
        * 10_f64.powf(f64::from(AudioOutput::DEFAULT_BOOST_DB) / 20.0)
        * f64::from(volume).powi(2);
    assert!(
        (f64::from(metrics.peak) - expected).abs() <= 2.0,
        "actual peak {} expected {expected}; {metrics:?}",
        metrics.peak
    );
    let description = format!(
        "{}\nvolume={volume:.2},boost_db={:.1},source_peak={peak},source_rms={rms:.3},output_peak={},output_dbfs={:.3}\n{metrics:?}\n",
        output.status(),
        AudioOutput::DEFAULT_BOOST_DB,
        metrics.peak,
        20.0 * (f64::from(metrics.peak) / 32768.0).log10()
    );
    output.set_paused(true);
    assert_eq!(output.metrics().queue.queued, 0);
    Level {
        source_peak: metrics.source_peak,
        output_peak: metrics.peak,
        description,
    }
}

#[test]
#[ignore = "opens the real output device twice and plays brief moderate PSG level probes"]
fn native_psg_levels_match_explicit_boost_and_quadratic_volume_without_limiting() {
    let seventy = measure(0.7);
    let full = measure(1.0);
    let ratio = (f64::from(seventy.output_peak) / f64::from(seventy.source_peak))
        / (f64::from(full.output_peak) / f64::from(full.source_peak));
    assert!(
        (ratio - 0.49).abs() < 0.003,
        "70% / 100% output peak ratio={ratio}"
    );
    let report = format!(
        "NATIVE AUDIO LEVEL REVIEW\n{}\n{}\npeak_ratio70_to100={ratio:.6}\nCallback levels are measured; speaker audibility and system mixer gain are not inferred.\n",
        seventy.description, full.description
    );
    eprintln!("{report}");
}
