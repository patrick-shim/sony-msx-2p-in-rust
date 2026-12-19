//! Configuration and checked diagnostic delivery for expansion peripherals.
use super::options::ExpansionOptions;
use crate::host::output;
use sony_msx::{machine::Machine, peripherals::PeripheralTraceConfig};
use std::{
    fs::File,
    io::{self, BufWriter, Read, Write},
    path::Path,
};
const CAPTURE_CAPACITY: usize = 65_536;
fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

pub fn configure(machine: &mut Machine, options: &ExpansionOptions) -> io::Result<()> {
    options.validate()?;
    let cassette_image = if let Some(path) = &options.cassette_image {
        use msx_cassette_image::{Baud, MAX_INPUT_BYTES, TapeImage};
        let mut bytes = Vec::new();
        File::open(path)?
            .take(MAX_INPUT_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > MAX_INPUT_BYTES {
            return Err(invalid("cassette image exceeds 64 MiB"));
        }
        Some(
            if path
                .extension()
                .is_some_and(|value| value.eq_ignore_ascii_case("wav"))
            {
                TapeImage::from_wav(&bytes)
            } else {
                TapeImage::from_cas(
                    &bytes,
                    if options.cassette_baud == 2400 {
                        Baud::B2400
                    } else {
                        Baud::B1200
                    },
                )
            }
            .map_err(|error| invalid(error.to_string()))?,
        )
    } else {
        None
    };
    let now = machine.cycles();
    let hub = &mut machine.bus.peripherals;
    hub.set_trace(
        options
            .peripheral_trace
            .as_ref()
            .map(|_| PeripheralTraceConfig {
                capacity: options.peripheral_trace_capacity,
                io: true,
            }),
    )
    .map_err(invalid)?;
    hub.cassette_mut()
        .set_capture(
            (options.cassette_out.is_some() || options.cassette_wav.is_some()).then_some(1_048_576),
        )
        .map_err(invalid)?;
    if options.printer_out.is_some() {
        hub.printer_mut()
            .set_capacity(CAPTURE_CAPACITY)
            .map_err(invalid)?;
    }
    for (index, state) in options.joysticks.into_iter().enumerate() {
        hub.set_joystick(index, state, now);
    }
    hub.set_rensha_speed(options.rensha_speed, now);
    hub.set_speed_level(options.speed_level);
    if let Some(image) = cassette_image {
        hub.cassette_mut().load_image(image, now);
    }
    if let Some(pattern) = &options.cassette_pattern {
        hub.cassette_mut()
            .load(
                pattern.bytes().map(|byte| byte == b'1').collect(),
                options.cassette_period,
                now,
            )
            .map_err(invalid)?;
    }
    if options.pause_until_cycle.is_some_and(|until| until > now) && !hub.pause().button_engaged() {
        hub.press_pause_button(now);
    }
    if options.cartridge_trace.is_some() {
        for slot in 1..=2 {
            if let Some(cartridge) = machine.bus.cartridge_mut(slot) {
                cartridge
                    .set_trace(Some(options.cartridge_trace_config))
                    .map_err(|error| invalid(error.to_string()))?;
            }
        }
    }
    Ok(())
}

type OutputWriter = fn(&Machine, &Path) -> io::Result<()>;
/// Every requested destination is attempted, even after an earlier failure.
/// Each create_new call preserves the host's artifact-only/no-overwrite policy.
pub fn write_outputs(machine: &Machine, options: &ExpansionOptions) -> io::Result<()> {
    let outputs: [(&str, Option<&Path>, OutputWriter); 5] = [
        (
            "cartridge trace",
            options.cartridge_trace.as_deref(),
            write_cartridge_trace,
        ),
        (
            "peripheral trace",
            options.peripheral_trace.as_deref(),
            write_peripheral_trace,
        ),
        (
            "printer bytes",
            options.printer_out.as_deref(),
            write_printer,
        ),
        (
            "cassette edges",
            options.cassette_out.as_deref(),
            write_cassette,
        ),
        (
            "cassette WAV",
            options.cassette_wav.as_deref(),
            write_cassette_wav,
        ),
    ];
    let mut failures = Vec::new();
    for (label, path, write) in outputs {
        if let Some(path) = path
            && let Err(error) = write(machine, path)
        {
            failures.push(format!("{label} ({}): {error}", path.display()));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(io::Error::other(failures.join("; ")))
    }
}
fn write_cassette_wav(machine: &Machine, path: &Path) -> io::Result<()> {
    let image = machine
        .bus
        .peripherals
        .cassette()
        .recorded_image(machine.cycles())
        .map_err(|error| invalid(error.to_string()))?;
    let bytes = image
        .to_wav(48000)
        .map_err(|error| invalid(error.to_string()))?;
    output::create_new(path)?.write_all(&bytes)
}

fn write_cartridge_trace(machine: &Machine, path: &Path) -> io::Result<()> {
    let mut writer = BufWriter::new(output::create_new(path)?);
    writeln!(
        writer,
        "# sony-msx-cartridge-trace-v1; cycle=emulated CPU T-states; accesses=instruction boundaries; connector=physical1or2; ties=connector then local event order"
    )?;
    for slot in 1..=2 {
        if let Some(cartridge) = machine.bus.cartridge(slot) {
            let state = cartridge.snapshot();
            writeln!(
                writer,
                "# connector={slot} mapper={} rom_bytes={} sram_bytes={} sram_dirty={} trace={}",
                state.kind,
                state.rom_bytes,
                state.sram.map_or(0, |sram| sram.len),
                state.sram.is_some_and(|sram| sram.dirty),
                cartridge.trace().is_some()
            )?;
        }
    }
    writeln!(writer, "cycle\tconnector\tmapper\tevent")?;
    let events = std::array::from_fn::<_, 2, _>(|index| {
        machine
            .bus
            .cartridge(index as u8 + 1)
            .and_then(|cartridge| cartridge.trace())
            .map_or(&[][..], |trace| trace.events())
    });
    let mut positions = [0usize; 2];
    while positions[0] < events[0].len() || positions[1] < events[1].len() {
        let index = match (events[0].get(positions[0]), events[1].get(positions[1])) {
            (Some(a), Some(b)) => usize::from(a.cycle > b.cycle),
            (Some(_), None) => 0,
            (None, Some(_)) => 1,
            (None, None) => break,
        };
        let entry = &events[index][positions[index]];
        let slot = index as u8 + 1;
        let cartridge = machine
            .bus
            .cartridge(slot)
            .expect("event belongs to mounted connector");
        writeln!(
            writer,
            "{}\t{slot}\t{}\t{:?}",
            entry.cycle,
            cartridge.kind(),
            entry.event
        )?;
        positions[index] += 1;
    }
    for slot in 1..=2 {
        if let Some(trace) = machine
            .bus
            .cartridge(slot)
            .and_then(|cartridge| cartridge.trace())
        {
            writeln!(
                writer,
                "# connector={slot} recorded={} dropped={} start={} end={:?}",
                trace.events().len(),
                trace.dropped(),
                trace.config().start_cycle,
                trace.config().end_cycle
            )?;
        }
    }
    writer.flush()
}
fn write_peripheral_trace(machine: &Machine, path: &Path) -> io::Result<()> {
    let trace = machine
        .bus
        .peripherals
        .trace()
        .ok_or_else(|| invalid("peripheral trace was not configured"))?;
    let mut writer = BufWriter::new(output::create_new(path)?);
    writeln!(
        writer,
        "# sony-msx-peripheral-trace-v1; cycle=emulated CPU T-states; accesses=instruction boundaries; reads=already completed bus values\ncycle\tevent"
    )?;
    for entry in trace.events() {
        writeln!(writer, "{}\t{:?}", entry.cycle, entry.event)?;
    }
    writeln!(
        writer,
        "# recorded={} dropped={}",
        trace.events().len(),
        trace.dropped()
    )?;
    writer.flush()
}
fn write_printer(machine: &Machine, path: &Path) -> io::Result<()> {
    let printer = machine.bus.peripherals.printer();
    let mut writer = BufWriter::new(output::create_new(path)?);
    writer.write_all(printer.captured_bytes())?;
    writer.flush()?;
    if printer.dropped() != 0 {
        writeln!(
            io::stderr().lock(),
            "printer: captured={} bytes; dropped={}; output={}",
            printer.captured_bytes().len(),
            printer.dropped(),
            path.display()
        )?;
    }
    Ok(())
}
fn write_cassette(machine: &Machine, path: &Path) -> io::Result<()> {
    let tape = machine.bus.peripherals.cassette();
    let mut writer = BufWriter::new(output::create_new(path)?);
    writeln!(
        writer,
        "# sony-msx-cassette-edges-v1; cycle=emulated CPU T-states; digital output transitions only; no CAS/WAV encoding\ncycle\tmotor_on\toutput_high"
    )?;
    for edge in tape.samples() {
        writeln!(
            writer,
            "{}\t{}\t{}",
            edge.cycle,
            u8::from(edge.motor_on),
            u8::from(edge.output_high)
        )?;
    }
    writeln!(
        writer,
        "# recorded={} dropped={}",
        tape.samples().len(),
        tape.dropped()
    )?;
    writer.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sony_msx::{devices::cartridge::MapperKind, machine::BiosImages};
    use std::{fs, path::PathBuf};
    mod scratch {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/support/temp_workspace.rs"
        ));
    }
    use scratch::TempWorkspace;

    fn machine() -> Machine {
        Machine::new(BiosImages {
            bios: vec![255; 32768],
            extension: vec![255; 16384],
            disk: vec![255; 16384],
            kanji_driver: vec![255; 32768],
            music: vec![255; 16384],
            kanji_font: vec![255; 262144],
            firmware: vec![255; 1048576],
        })
        .unwrap()
    }
    fn folder() -> TempWorkspace {
        TempWorkspace::in_artifacts(Path::new(env!("CARGO_MANIFEST_DIR")), "expansion-host")
    }
    fn absolute(path: &Path) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join(path)
    }

    #[test]
    fn configuration_preflight_prevents_partial_peripheral_mutation() {
        let mut machine = machine();
        let original = machine.bus.peripherals.clone();
        let mut options = ExpansionOptions {
            cassette_pattern: Some("101x".into()),
            ..Default::default()
        };
        assert!(configure(&mut machine, &options).is_err());
        assert_eq!(machine.bus.peripherals, original);
        options.cassette_pattern = Some("01".into());
        options.joysticks[1].trigger_b = true;
        options.rensha_speed = 100;
        options.pause_until_cycle = Some(25);
        configure(&mut machine, &options).unwrap();
        assert!(machine.bus.peripherals.pause().button_engaged());
        assert!(
            machine
                .bus
                .peripherals
                .joystick()
                .port(1)
                .unwrap()
                .trigger_b
        );
        assert_eq!(machine.bus.peripherals.rensha().speed(), 100);
        assert!(machine.bus.peripherals.cassette().loaded());
    }

    #[test]
    fn all_diagnostic_outputs_are_attempted_after_a_protected_destination_fails() {
        let mut machine = machine();
        let folder = folder();
        let options = ExpansionOptions {
            cartridge_trace: Some(
                "D:/Desktop/sony-msx-hbf1xv-codex/NEVER-WRITE-expansion.tsv".into(),
            ),
            peripheral_trace: Some(folder.join("peripheral.tsv")),
            printer_out: Some(folder.join("printer.bin")),
            cassette_out: Some(folder.join("cassette.tsv")),
            ..Default::default()
        };
        configure(&mut machine, &options).unwrap();
        machine.bus.peripherals.printer_write(0x91, 0x80, 0);
        machine.bus.peripherals.printer_write(0x90, 0, 0);
        machine.bus.peripherals.ppi_c_write(0x20, 11);
        let error = write_outputs(&machine, &options).unwrap_err();
        assert!(error.to_string().contains("cartridge trace"));
        assert!(
            fs::read_to_string(absolute(options.peripheral_trace.as_ref().unwrap()))
                .unwrap()
                .contains("sony-msx-peripheral-trace-v1")
        );
        assert_eq!(
            fs::read(absolute(options.printer_out.as_ref().unwrap())).unwrap(),
            [0x80]
        );
        assert!(
            fs::read_to_string(absolute(options.cassette_out.as_ref().unwrap()))
                .unwrap()
                .contains("11\t1\t1")
        );
        let original = fs::read(absolute(options.printer_out.as_ref().unwrap())).unwrap();
        assert!(write_outputs(&machine, &options).is_err());
        assert_eq!(
            fs::read(absolute(options.printer_out.as_ref().unwrap())).unwrap(),
            original
        );
    }

    #[test]
    fn connector_traces_are_merged_by_cycle_with_explicit_slot_metadata() {
        let mut machine = machine();
        for slot in 1..=2 {
            machine
                .bus
                .load_cartridge(slot, MapperKind::Generic8k, vec![0; 65536])
                .unwrap();
        }
        let folder = folder();
        let options = ExpansionOptions {
            cartridge_trace: Some(folder.join("cartridge.tsv")),
            ..Default::default()
        };
        configure(&mut machine, &options).unwrap();
        machine.bus.cartridge_mut(1).unwrap().write(0x6000, 3, 20);
        machine.bus.cartridge_mut(2).unwrap().write(0x6000, 4, 10);
        write_outputs(&machine, &options).unwrap();
        let text = fs::read_to_string(absolute(options.cartridge_trace.as_ref().unwrap())).unwrap();
        assert!(text.contains("connector=1 mapper=8kB"));
        assert!(text.contains("connector=2 mapper=8kB"));
        let entries = text
            .lines()
            .filter(|line| line.starts_with(|character: char| character.is_ascii_digit()))
            .collect::<Vec<_>>();
        assert!(entries.len() >= 2);
        assert!(entries[0].starts_with("10\t2\t8kB\t"));
        assert!(entries.last().unwrap().starts_with("20\t1\t8kB\t"));
    }
}
