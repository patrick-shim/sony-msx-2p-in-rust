//! CPAL0.16 output. The callback owns only the bounded PCM queue and atomics.
//! Desktop calibration is downstream of deterministic core PCM and capture:
//! fixed boost, a quadratic volume control, then a memoryless soft peak ceiling.
use cpal::{
    SampleFormat, SampleRate, Stream, StreamConfig, SupportedStreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use sony_msx::audio::live::{PcmQueue, QueueMetrics};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
};

#[derive(Debug, Clone, Copy)]
pub struct AudioMetrics {
    pub queue: QueueMetrics,
    pub callbacks: u64,
    pub output_frames: u64,
    pub nonzero_frames: u64,
    pub peak: u16,
    /// Peak of the latest callback, for the live host-output meter.
    pub current_peak: u16,
    /// Peak core PCM entering this output, before host volume/calibration.
    pub source_peak: u16,
    /// Frames above the transparent range of the host soft peak ceiling.
    pub limited_frames: u64,
    pub failed: bool,
}
struct Controls {
    volume_gain: AtomicU32,
    boost_gain: AtomicU32,
    boost_db: AtomicU32,
    muted: AtomicBool,
    paused: AtomicBool,
    failed: AtomicBool,
    callbacks: AtomicU64,
    frames: AtomicU64,
    nonzero: AtomicU64,
    peak: AtomicU32,
    current_peak: AtomicU32,
    source_peak: AtomicU32,
    limited: AtomicU64,
}
impl Default for Controls {
    fn default() -> Self {
        Self {
            volume_gain: AtomicU32::new(1f32.to_bits()),
            boost_gain: AtomicU32::new(boost_gain(AudioOutput::DEFAULT_BOOST_DB).to_bits()),
            boost_db: AtomicU32::new(AudioOutput::DEFAULT_BOOST_DB.to_bits()),
            muted: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            failed: AtomicBool::new(false),
            callbacks: AtomicU64::new(0),
            frames: AtomicU64::new(0),
            nonzero: AtomicU64::new(0),
            peak: AtomicU32::new(0),
            current_peak: AtomicU32::new(0),
            source_peak: AtomicU32::new(0),
            limited: AtomicU64::new(0),
        }
    }
}

impl Controls {
    fn set_volume(&self, volume: f32) {
        let volume = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.volume_gain
            .store((volume * volume).to_bits(), Ordering::Relaxed);
    }

    fn set_boost_db(&self, db: f32) {
        let db = if db.is_finite() {
            db.clamp(0.0, AudioOutput::MAX_BOOST_DB)
        } else {
            AudioOutput::DEFAULT_BOOST_DB
        };
        self.boost_gain
            .store(boost_gain(db).to_bits(), Ordering::Relaxed);
        self.boost_db.store(db.to_bits(), Ordering::Relaxed);
    }
}

fn boost_gain(db: f32) -> f32 {
    // UI/control-thread calculation only, never in the native callback.
    10.0_f32.powf(db / 20.0)
}

const LIMIT_START: f32 = 0.80;
const LIMIT_CEILING: f32 = 0.98;

/// Exactly linear below the knee, with a continuous first derivative there.
/// Above it the fixed rational curve approaches a safe ceiling without any
/// adaptive envelope, gain pumping, latency or state surviving pause/reset.
fn limit_peak(sample: f32) -> f32 {
    let magnitude = sample.abs();
    if magnitude <= LIMIT_START {
        sample
    } else {
        let headroom = LIMIT_CEILING - LIMIT_START;
        let excess = magnitude - LIMIT_START;
        (LIMIT_START + headroom * excess / (headroom + excess)).copysign(sample)
    }
}

pub struct AudioOutput {
    _stream: Stream,
    queue: PcmQueue,
    controls: Arc<Controls>,
    sample_rate: u32,
    channels: u16,
    device_name: String,
}
impl AudioOutput {
    /// Desktop playback calibration; core PCM and WAV captures stay unchanged.
    pub const DEFAULT_BOOST_DB: f32 = 18.0;
    pub const MAX_BOOST_DB: f32 = 30.0;
    /// Preferred48kHz is chosen only from advertised supported configurations;
    /// otherwise the device default is used. No fabricated silent stream exists.
    pub fn open(capacity: usize) -> Result<Self, String> {
        Self::open_requested(capacity, None)
    }
    /// Reopen without changing an active machine's deterministic sample clock.
    pub fn open_at_rate(capacity: usize, sample_rate: u32) -> Result<Self, String> {
        if !(8000..=192000).contains(&sample_rate) {
            return Err("Emulated audio rate must be 8000..192000 Hz".into());
        }
        Self::open_requested(capacity, Some(sample_rate))
    }
    fn open_requested(capacity: usize, requested: Option<u32>) -> Result<Self, String> {
        let target_rate = requested.unwrap_or(48_000);
        let queue = PcmQueue::new(capacity).map_err(|error| error.to_string())?;
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or("No default audio output device is available")?;
        let name = device
            .name()
            .unwrap_or_else(|_| "Default audio output".into());
        let default = device
            .default_output_config()
            .map_err(|error| format!("Audio default configuration: {error}"))?;
        let supported = device
            .supported_output_configs()
            .ok()
            .map(|ranges| ranges.collect::<Vec<_>>())
            .unwrap_or_default();
        let mut preferred = supported
            .into_iter()
            .filter(|range| {
                range.min_sample_rate().0 <= target_rate
                    && range.max_sample_rate().0 >= target_rate
                    && range.channels() > 0
                    && supported_format(range.sample_format())
            })
            .collect::<Vec<_>>();
        preferred.sort_by_key(|range| {
            (
                match range.channels() {
                    2 => 0,
                    1 => 1,
                    _ => 2,
                },
                format_rank(range.sample_format()),
            )
        });
        let config = preferred
            .into_iter()
            .next()
            .map(|range| range.with_sample_rate(SampleRate(target_rate)))
            .or_else(||if requested.is_none()||default.sample_rate().0==target_rate{Some(default)}else{None})
            .ok_or_else(||format!("Default output does not support the active {target_rate} Hz rate; retry another device or restart the session to negotiate a new rate"))?;
        if !supported_format(config.sample_format())
            || config.channels() == 0
            || !(8000..=192000).contains(&config.sample_rate().0)
        {
            return Err(format!(
                "Unsupported host output configuration: {} Hz, {} channels, {}",
                config.sample_rate().0,
                config.channels(),
                config.sample_format()
            ));
        }
        let controls = Arc::new(Controls::default());
        let stream = match config.sample_format() {
            SampleFormat::F32 => build::<f32>(&device, &config, &queue, &controls),
            SampleFormat::I16 => build::<i16>(&device, &config, &queue, &controls),
            SampleFormat::U16 => build::<u16>(&device, &config, &queue, &controls),
            _ => unreachable!("validated sample format"),
        }?;
        stream
            .play()
            .map_err(|error| format!("Starting audio output: {error}"))?;
        Ok(Self {
            _stream: stream,
            queue,
            controls,
            sample_rate: config.sample_rate().0,
            channels: config.channels(),
            device_name: name,
        })
    }
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
    pub fn channels(&self) -> u16 {
        self.channels
    }
    pub fn queue(&self) -> PcmQueue {
        self.queue.clone()
    }
    /// Perceptual host slider: 0..1 maps to amplitude 0..1 quadratically.
    /// The fixed playback calibration is applied separately after this curve.
    pub fn set_volume(&self, volume: f32) {
        self.controls.set_volume(volume);
    }
    /// Fixed calibration boost, bounded to 0..30 dB. This never alters system
    /// master volume or the emulated mixer. Nonfinite values restore defaults.
    pub fn set_boost_db(&self, db: f32) {
        self.controls.set_boost_db(db);
    }
    pub fn boost_db(&self) -> f32 {
        f32::from_bits(self.controls.boost_db.load(Ordering::Relaxed))
    }
    pub fn set_muted(&self, muted: bool) {
        self.controls.muted.store(muted, Ordering::Relaxed);
        if muted {
            self.controls.current_peak.store(0, Ordering::Relaxed);
        }
    }
    pub fn set_paused(&self, paused: bool) {
        if paused {
            self.controls.current_peak.store(0, Ordering::Relaxed);
        }
        if self.controls.paused.swap(paused, Ordering::AcqRel) != paused {
            self.queue.clear();
        }
    }
    pub fn clear(&self) {
        self.queue.clear();
        self.controls.current_peak.store(0, Ordering::Relaxed);
    }
    pub fn metrics(&self) -> AudioMetrics {
        AudioMetrics {
            queue: self.queue.metrics(),
            callbacks: self.controls.callbacks.load(Ordering::Relaxed),
            output_frames: self.controls.frames.load(Ordering::Relaxed),
            nonzero_frames: self.controls.nonzero.load(Ordering::Relaxed),
            peak: self.controls.peak.load(Ordering::Relaxed) as u16,
            current_peak: self.controls.current_peak.load(Ordering::Relaxed) as u16,
            source_peak: self.controls.source_peak.load(Ordering::Relaxed) as u16,
            limited_frames: self.controls.limited.load(Ordering::Relaxed),
            failed: self.controls.failed.load(Ordering::Relaxed),
        }
    }
    pub fn status(&self) -> String {
        if self.controls.failed.load(Ordering::Relaxed) {
            "Audio output reported an error. Retry the output device.".into()
        } else {
            format!(
                "{} · {} Hz · {} channels",
                self.device_name, self.sample_rate, self.channels
            )
        }
    }
}
fn supported_format(format: SampleFormat) -> bool {
    matches!(
        format,
        SampleFormat::F32 | SampleFormat::I16 | SampleFormat::U16
    )
}
fn format_rank(format: SampleFormat) -> u8 {
    match format {
        SampleFormat::F32 => 0,
        SampleFormat::I16 => 1,
        SampleFormat::U16 => 2,
        _ => 3,
    }
}
trait OutputSample: cpal::SizedSample {
    fn convert(sample: f32) -> Self;
}
impl OutputSample for f32 {
    fn convert(sample: f32) -> Self {
        sample.clamp(-1.0, 1.0)
    }
}
impl OutputSample for i16 {
    fn convert(sample: f32) -> Self {
        (sample * 32768.0).round().clamp(-32768.0, 32767.0) as i16
    }
}
impl OutputSample for u16 {
    fn convert(sample: f32) -> Self {
        let signed = (sample * 32768.0).round().clamp(-32768.0, 32767.0) as i32;
        (signed + 32768) as u16
    }
}

fn build<T: OutputSample>(
    device: &cpal::Device,
    supported: &SupportedStreamConfig,
    queue: &PcmQueue,
    controls: &Arc<Controls>,
) -> Result<Stream, String> {
    let config: StreamConfig = supported.clone().into();
    let channels = usize::from(config.channels);
    let queue = queue.clone();
    let callback_controls = Arc::clone(controls);
    let error_controls = Arc::clone(controls);
    device
        .build_output_stream(
            &config,
            move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
                render(data, channels, &queue, &callback_controls)
            },
            move |_| {
                error_controls.failed.store(true, Ordering::Relaxed);
                error_controls.current_peak.store(0, Ordering::Relaxed);
            },
            None,
        )
        .map_err(|error| format!("Building audio output: {error}"))
}
fn render<T: OutputSample>(data: &mut [T], channels: usize, queue: &PcmQueue, controls: &Controls) {
    data.fill(T::convert(0.0));
    controls.callbacks.fetch_add(1, Ordering::Relaxed);
    if channels == 0 {
        controls.current_peak.store(0, Ordering::Relaxed);
        return;
    }
    let frames = data.len() / channels;
    controls.frames.fetch_add(frames as u64, Ordering::Relaxed);
    if controls.paused.load(Ordering::Acquire) {
        controls.current_peak.store(0, Ordering::Relaxed);
        return;
    }
    let gain = if controls.muted.load(Ordering::Relaxed) {
        0.0
    } else {
        f32::from_bits(controls.volume_gain.load(Ordering::Relaxed))
            * f32::from_bits(controls.boost_gain.load(Ordering::Relaxed))
    };
    let mut nonzero = 0;
    let mut peak = 0;
    let mut source_peak = 0;
    let mut limited = 0;
    // Hold the queue's nonblocking lock only while copying PCM. Calibration,
    // conversion and channel duplication run outside it; the fixed stack
    // buffer keeps callback work allocation-free for every host block size.
    let mut pcm = [0i16; 1024];
    let mut offset = 0;
    while offset < frames {
        let count = (frames - offset).min(pcm.len());
        queue.pull(&mut pcm[..count]);
        for (index, &sample) in pcm[..count].iter().enumerate() {
            source_peak = source_peak.max(u32::from(sample.unsigned_abs()));
            let amplified = f32::from(sample) * (gain / 32768.0);
            let bounded = limit_peak(amplified);
            let converted = T::convert(bounded);
            let frame = offset + index;
            for output in &mut data[frame * channels..(frame + 1) * channels] {
                *output = converted;
            }
            if gain > 0.0 {
                nonzero += u64::from(sample != 0);
                peak = peak.max((bounded.abs() * 32768.0).round() as u32);
                limited += u64::from(amplified.abs() > LIMIT_START);
            }
        }
        offset += count;
    }
    controls.nonzero.fetch_add(nonzero, Ordering::Relaxed);
    controls.peak.fetch_max(peak, Ordering::Relaxed);
    let silenced = controls.paused.load(Ordering::Acquire)
        || controls.muted.load(Ordering::Relaxed)
        || controls.failed.load(Ordering::Relaxed);
    controls
        .current_peak
        .store(if silenced { 0 } else { peak }, Ordering::Relaxed);
    controls
        .source_peak
        .fetch_max(source_peak, Ordering::Relaxed);
    controls.limited.fetch_add(limited, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_sample_formats_preserve_silence_polarity_and_extremes() {
        assert_eq!(f32::convert(-1.0), -1.0);
        assert_eq!(i16::convert(0.5), 16384);
        assert_eq!(u16::convert(0.0), 32768);
        assert_eq!(u16::convert(-1.0), 0);
        assert_eq!(u16::convert(1.0), 65535);
        assert_eq!(u16::convert(-2.0), 0);
        assert_eq!(u16::convert(2.0), 65535);
    }
    #[test]
    fn callback_duplicates_mono_frames_without_allocation_and_mute_still_drains() {
        let queue = PcmQueue::new(8).unwrap();
        for sample in [100, -200, 300] {
            queue.push(sample);
        }
        let controls = Controls::default();
        controls.set_boost_db(0.0);
        let mut output = [-1i16; 8];
        render(&mut output, 2, &queue, &controls);
        assert_eq!(output, [100, 100, -200, -200, 300, 300, 0, 0]);
        assert_eq!(controls.nonzero.load(Ordering::Relaxed), 3);
        queue.push(500);
        controls.muted.store(true, Ordering::Relaxed);
        render(&mut output, 2, &queue, &controls);
        assert_eq!(output, [0; 8]);
        assert_eq!(queue.metrics().queued, 0);
    }

    fn one_sample(sample: i16, controls: &Controls) -> i16 {
        let queue = PcmQueue::new(1).unwrap();
        queue.push(sample);
        let mut output = [0];
        render(&mut output, 1, &queue, controls);
        output[0]
    }

    #[test]
    fn calibrated_quiet_pcm_has_known_gain_and_a_quadratic_volume_curve() {
        let controls = Controls::default();
        let full = one_sample(720, &controls);
        assert_eq!(full, 5719); // 720 * 10^(18/20), still below the limiter knee.
        controls.set_volume(0.7);
        let normal = one_sample(720, &controls);
        assert_eq!(normal, 2802);
        assert!((f32::from(normal) / f32::from(full) - 0.49).abs() < 0.0002);
        controls.set_boost_db(0.0);
        assert_eq!(one_sample(720, &controls), 353);
        assert_eq!(controls.limited.load(Ordering::Relaxed), 0);
        assert_eq!(controls.source_peak.load(Ordering::Relaxed), 720);
    }

    #[test]
    fn live_meter_tracks_lowered_volume_and_silence_without_changing_peak_history() {
        let controls = Controls::default();
        controls.set_volume(0.7);
        assert_eq!(one_sample(720, &controls), 2802);
        assert_eq!(controls.current_peak.load(Ordering::Relaxed), 2802);
        controls.set_volume(0.1);
        assert_eq!(one_sample(720, &controls), 57);
        assert_eq!(controls.current_peak.load(Ordering::Relaxed), 57);
        assert_eq!(controls.peak.load(Ordering::Relaxed), 2802);
        controls.muted.store(true, Ordering::Relaxed);
        assert_eq!(one_sample(720, &controls), 0);
        assert_eq!(controls.current_peak.load(Ordering::Relaxed), 0);
        controls.muted.store(false, Ordering::Relaxed);
        one_sample(720, &controls);
        controls.paused.store(true, Ordering::Relaxed);
        assert_eq!(one_sample(720, &controls), 0);
        assert_eq!(controls.current_peak.load(Ordering::Relaxed), 0);
        assert_eq!(controls.peak.load(Ordering::Relaxed), 2802);
    }

    #[test]
    fn callback_stack_chunks_preserve_large_blocks_and_channel_tail_silence() {
        let queue = PcmQueue::new(3072).unwrap();
        let input: Vec<_> = (0..2500).map(|index| (index % 1000 - 500) as i16).collect();
        for &sample in &input {
            queue.push(sample);
        }
        let controls = Controls::default();
        controls.set_boost_db(0.0);
        let mut output = vec![-1i16; input.len() * 2 + 1];
        render(&mut output, 2, &queue, &controls);
        for (frame, expected) in output[..input.len() * 2]
            .as_chunks::<2>()
            .0
            .iter()
            .zip(input)
        {
            assert_eq!(*frame, [expected; 2]);
        }
        assert_eq!(output.last(), Some(&0));
        assert_eq!(queue.metrics().queued, 0);
        assert_eq!(queue.metrics().underrun, 0);
    }

    #[test]
    fn invalid_user_levels_are_bounded_before_the_callback() {
        let controls = Controls::default();
        controls.set_boost_db(-10.0);
        assert_eq!(one_sample(720, &controls), 720);
        controls.set_volume(2.0);
        assert_eq!(one_sample(720, &controls), 720);
        for value in [-1.0, f32::NAN, f32::INFINITY] {
            controls.set_volume(value);
            assert_eq!(one_sample(720, &controls), 0);
        }
        controls.set_volume(1.0);
        controls.set_boost_db(f32::NAN);
        assert_eq!(one_sample(720, &controls), 5719);
        controls.set_boost_db(1000.0);
        assert_eq!(
            f32::from_bits(controls.boost_db.load(Ordering::Relaxed)),
            30.0
        );
        assert_eq!(one_sample(720, &controls), 22768);
    }

    #[test]
    fn peak_ceiling_is_linear_below_knee_monotonic_symmetric_and_bounded_for_all_pcm() {
        for sample in [-0.8, -0.5, -0.01, 0.0, 0.01, 0.5, 0.8] {
            assert_eq!(limit_peak(sample), sample);
        }
        let gain = boost_gain(AudioOutput::MAX_BOOST_DB);
        let mut previous = -1.0;
        for source in i16::MIN..=i16::MAX {
            let amplified = f32::from(source) * (gain / 32768.0);
            let bounded = limit_peak(amplified);
            assert!(bounded >= previous);
            assert!(bounded.abs() <= LIMIT_CEILING);
            assert_eq!(limit_peak(-amplified), -bounded);
            let signed = i16::convert(bounded);
            assert_eq!(u16::convert(bounded), (i32::from(signed) + 32768) as u16);
            assert!(f32::convert(bounded).abs() <= LIMIT_CEILING);
            previous = bounded;
        }
    }

    #[test]
    fn simultaneous_voice_peaks_do_not_clip_or_pump_following_quiet_notes() {
        let controls = Controls::default();
        let queue = PcmQueue::new(4).unwrap();
        // Representative sum of PSG, SCC and FM voices before host gain.
        let voices = 6143 + 5120 + 9000;
        for sample in [720, voices, -voices, 720] {
            queue.push(sample);
        }
        let mut output = [0i16; 4];
        render(&mut output, 1, &queue, &controls);
        assert_eq!(
            output[0], output[3],
            "fixed limiting must not leave a gain envelope"
        );
        assert_eq!(output[1], -output[2]);
        assert!(output[1] > 30_000 && output[1] < 32_113);
        assert_eq!(controls.limited.load(Ordering::Relaxed), 2);
        assert_eq!(controls.source_peak.load(Ordering::Relaxed), voices as u32);
        assert!(controls.peak.load(Ordering::Relaxed) < 32_113);
        assert_eq!(queue.metrics().queued, 0);
    }

    #[test]
    fn flush_and_reapplied_retry_controls_have_no_limiter_tail_or_stale_audio() {
        let first = Controls::default();
        first.set_volume(0.7);
        first.set_boost_db(24.0);
        let queue = PcmQueue::new(2).unwrap();
        queue.push(i16::MAX);
        queue.clear();
        queue.push(720);
        let mut output = [0i16];
        render(&mut output, 1, &queue, &first);
        let fresh = Controls::default();
        fresh.set_volume(0.7);
        fresh.set_boost_db(24.0);
        assert_eq!(output[0], one_sample(720, &fresh));
        first.muted.store(true, Ordering::Relaxed);
        assert_eq!(one_sample(i16::MAX, &first), 0);
        first.muted.store(false, Ordering::Relaxed);
        assert_eq!(one_sample(720, &first), output[0]);
    }
    #[test]
    fn paused_callback_never_consumes_or_emits_old_audio() {
        let queue = PcmQueue::new(2).unwrap();
        queue.push(123);
        let controls = Controls::default();
        controls.paused.store(true, Ordering::Relaxed);
        queue.clear();
        let mut output = [1u16; 4];
        render(&mut output, 2, &queue, &controls);
        assert_eq!(output, [32768; 4]);
        controls.paused.store(false, Ordering::Relaxed);
        render(&mut output, 2, &queue, &controls);
        assert_eq!(output, [32768; 4]);
    }

    #[test]
    #[ignore = "opens the real default output device and plays a quiet emulated PSG probe"]
    fn native_output_device_receives_nonzero_emulator_pcm() {
        use sony_msx::audio::{AudioSystem, mixer::MixConfig};
        let output = AudioOutput::open(8192).expect("native output unavailable");
        output.set_volume(0.05);
        let mut audio = AudioSystem::new(output.sample_rate(), MixConfig::default()).unwrap();
        audio.set_live_queue(Some(output.queue()));
        for (register, value) in [(0, 211), (1, 0), (7, 0x3e), (8, 12)] {
            audio.psg_select(register, 0);
            audio.psg_write(value, 0);
        }
        for frame in 1..=25 {
            audio.advance_to(3_579_545 * frame / 50);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let metrics = output.metrics();
        eprintln!("Native audio: {}; {metrics:?}", output.status());
        assert!(metrics.callbacks > 0);
        assert!(metrics.nonzero_frames > 0);
        assert!(!metrics.failed);
        output.set_paused(true);
        assert_eq!(output.metrics().queue.queued, 0);
    }
}
