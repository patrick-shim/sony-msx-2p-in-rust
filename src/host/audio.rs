//! Host delivery and local assets. Synthesis/timing never accesses files.
use super::{cli::AudioOptions, output};
use sony_msx::{audio::mixer::MixConfig, machine::Machine};
use std::io::{self, BufWriter, Write};

pub fn configure(
    machine: &mut Machine,
    options: &AudioOptions,
) -> Result<(), Box<dyn std::error::Error>> {
    machine.bus.audio.configure(
        options.rate,
        MixConfig {
            dc_block: options.dc_block,
            ..Default::default()
        },
    )?;
    if options.wav.is_some() {
        machine.bus.audio.configure_capture(Some(options.capture))?;
    }
    if options.trace.is_some() {
        machine.bus.audio.set_trace(Some(options.trace_config))?;
    }
    Ok(())
}

pub fn write_outputs(machine: &Machine, options: &AudioOptions) -> io::Result<()> {
    let wav_result: io::Result<Option<()>> = options
        .wav
        .as_ref()
        .map(|path| {
            let capture = machine
                .bus
                .audio
                .capture()
                .ok_or_else(|| io::Error::other("PCM capture was not configured"))?;
            let mut writer = BufWriter::new(output::create_new(path)?);
            sony_msx::diagnostics::audio::write_wav(
                &mut writer,
                machine.bus.audio.sample_rate(),
                capture.samples(),
            )?;
            writer.flush()?;
            eprintln!(
                "audio: {} samples at {} Hz; dropped={}; clipped_frames={}; WAV={}",
                capture.samples().len(),
                machine.bus.audio.sample_rate(),
                capture.dropped(),
                machine.bus.audio.snapshot().clipped_frames,
                path.display()
            );
            Ok(())
        })
        .transpose();
    let trace_result = options.trace.as_ref().map(|path| {
        let mut writer = BufWriter::new(output::create_new(path)?);
        writeln!(writer,"# sony-msx-audio-trace-v1; cycle=emulated CPU T-states; writes=instruction boundaries; samples=rational deadlines; native chips=integer clocks; sample_rate={}",machine.bus.audio.sample_rate())?;
        writeln!(writer,"cycle\tevent")?;
        if let Some(trace) = machine.bus.audio.trace() {
            for entry in trace.events() { writeln!(writer,"{}\t{:?}",entry.cycle,entry.event)?; }
            writeln!(writer,"# recorded={} dropped={}",trace.events().len(),trace.dropped())?;
        }
        writer.flush()
    }).transpose();
    wav_result?;
    trace_result?;
    Ok(())
}
