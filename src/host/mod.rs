mod audio;
mod cli;
mod expansion;
mod media;
mod output;

use cli::{BootOptions, BootTarget, Command};
use msx_disk_storage::{DiskFile, WritePolicy};
use sony_msx::devices::fdc::trace::DiskTraceConfig;
use sony_msx::diagnostics::logging::{EventLog, Level};
use sony_msx::{
    diagnostics::TraceWriter,
    input,
    machine::{BiosImages, Machine},
    validation::CpmHost,
};
use std::{
    error::Error,
    fs,
    io::{self, BufWriter, Write},
    path::Path,
};

pub fn run() -> Result<(), Box<dyn Error>> {
    match cli::parse(std::env::args().skip(1))? {
        Command::Help => io::stdout().lock().write_all(cli::HELP.as_bytes())?,
        Command::Boot(options) => boot(*options)?,
        Command::CpuTest(options) => {
            let program = fs::read(&options.program)?;
            let mut host = CpmHost::load(&program)?;
            let result = host.run(options.max_instructions, &mut io::stdout().lock())?;
            eprintln!(
                "\nfinished={} instructions={} cpu_tstates={} ok_groups={} failed_groups={}",
                result.finished,
                result.instructions,
                result.cpu_tstates,
                result.ok_groups(),
                result.failed_groups()
            );
            if !result.conformance_passed(options.expected_groups) {
                return Err(io::Error::other("CPU conformance did not complete with the expected number of successful verdicts").into());
            }
        }
    }
    Ok(())
}

struct Session {
    machine: Machine,
    trace: Option<TraceWriter<BufWriter<fs::File>>>,
    trace_bus: bool,
    instructions: u64,
    steps: u64,
    pause_release_cycle: Option<u64>,
}
impl Session {
    fn step(&mut self) {
        if self
            .pause_release_cycle
            .is_some_and(|cycle| self.machine.cycles() >= cycle)
        {
            if self.machine.bus.peripherals.pause().button_engaged() {
                self.machine
                    .bus
                    .peripherals
                    .press_pause_button(self.machine.cycles());
            }
            self.pause_release_cycle = None;
        }
        if let Some(trace) = &mut self.trace {
            let before = self.machine.cpu.regs;
            trace.begin_step(self.steps, self.machine.cycles());
            let cycles = if self.trace_bus {
                self.machine.step_observed(trace)
            } else {
                self.machine.step()
            };
            if self.machine.cpu_advanced_last_step() {
                trace.cpu_step(
                    &before,
                    cycles - self.machine.cpu.m1_cycles_last_step(),
                    !self.machine.cpu.instruction_pending(),
                );
            } else {
                trace.wait_step(&before);
            }
        } else {
            self.machine.step();
        }
        self.steps += 1;
        if self.machine.cpu_advanced_last_step() && !self.machine.cpu.instruction_pending() {
            self.instructions += 1;
        }
    }
    fn run_cycles(&mut self, cycles: u64) {
        let end = self.machine.cycles() + cycles;
        while self.machine.cycles() < end {
            self.step();
        }
    }
}

fn basic_ready(screen: &str) -> bool {
    screen.contains("BASIC") && screen.lines().any(|line| line.trim() == "Ok")
}
fn dos_ready(screen: &str) -> bool {
    screen.to_ascii_uppercase().contains("MSX-DOS")
        && screen.lines().any(|line| {
            let line = line.trim();
            line == "A>" || line == "A:\\>"
        })
}
fn boot_ready(screen: &str, target: BootTarget) -> bool {
    match target {
        BootTarget::Any => basic_ready(screen) || dos_ready(screen),
        BootTarget::Basic => basic_ready(screen),
        BootTarget::Dos => dos_ready(screen),
    }
}

fn boot(options: BootOptions) -> Result<(), Box<dyn Error>> {
    // Validate all requested outputs before executing ROM code.
    if let Some(path) = &options.dump_dir {
        output::artifact_path(&path.join("state.txt"))?;
    }
    for path in [
        &options.trace,
        &options.log,
        &options.vdp_trace,
        &options.fdc_trace,
        &options.audio.wav,
        &options.audio.trace,
        &options.expansion.cartridge_trace,
        &options.expansion.peripheral_trace,
        &options.expansion.printer_out,
        &options.expansion.cassette_out,
        &options.expansion.cassette_wav,
    ]
    .into_iter()
    .flatten()
    {
        output::artifact_path(path)?;
    }
    let images = BiosImages::load(&options.bios_dir)?;
    let policy = WritePolicy::new(Path::new(env!("CARGO_MANIFEST_DIR")))?;
    let mounted = options
        .disk
        .as_ref()
        .map(|path| DiskFile::open(path, options.disk_writable, &policy))
        .transpose()?;
    let keys = options.command.as_deref().map(input::encode).transpose()?;
    let trace = options
        .trace
        .as_ref()
        .map(|path| {
            TraceWriter::new(
                BufWriter::new(output::create_new(path)?),
                options.trace_config,
            )
        })
        .transpose()?;
    let mut log = options
        .log
        .as_ref()
        .map(|path| {
            output::create_new(path)
                .map(|file| EventLog::new(BufWriter::new(file), options.log_level))
        })
        .transpose()?;
    if let Some(log) = &mut log {
        log.event(
            Level::Info,
            0,
            "power_on",
            &format!("Sony HB-F1XV, {}KiB RAM, 128KiB VRAM", options.ram_kib),
        )?;
        for (name, size) in BiosImages::FILES {
            log.event(
                Level::Debug,
                0,
                "rom_validated",
                &format!("{name}: {size} bytes"),
            )?;
        }
    }
    let mut session = Session {
        machine: Machine::with_ram(images, options.ram_kib * 1024)?,
        trace,
        trace_bus: options.trace_config.bus,
        instructions: 0,
        steps: 0,
        pause_release_cycle: options.expansion.pause_until_cycle,
    };
    audio::configure(&mut session.machine, &options.audio)?;
    let mut stores = expansion::configure(
        &mut session.machine,
        &options.expansion,
        options.audio.scc_rom.as_deref(),
    )?;
    if let Some(log) = &mut log {
        log.event(
            Level::Info,
            0,
            "audio_configured",
            &format!(
                "sample_rate={}; PCM={}; trace={}; SCC={}; dc_block={}",
                options.audio.rate,
                options.audio.wav.is_some(),
                options.audio.trace.is_some(),
                options.audio.scc_rom.is_some(),
                options.audio.dc_block
            ),
        )?;
    }
    if options.fdc_trace.is_some() {
        session.machine.bus.fdc.set_trace(Some(DiskTraceConfig {
            start_cycle: options.fdc_trace_start,
            end_cycle: options.fdc_trace_end,
            max_events: options.fdc_trace_limit,
            transfers: options.fdc_trace_bytes,
            ..Default::default()
        }));
    }
    let mut disk_file = if let Some((file, image)) = mounted {
        session.machine.bus.fdc.insert(image, !file.writable(), 0)?;
        if let Some(log) = &mut log {
            log.event(
                Level::Info,
                0,
                "disk_inserted",
                &format!("{}; writable={}", file.path().display(), file.writable()),
            )?;
        }
        Some(file)
    } else {
        None
    };
    if options.vdp_trace.is_some() {
        session
            .machine
            .bus
            .vdp
            .set_graphics_trace(Some(options.vdp_trace_config));
    }
    let run_result = (|| -> Result<(), Box<dyn Error>> {
        let max_cycles = options.frames * sony_msx::devices::vdp::CYCLES_PER_FRAME;
        eprintln!(
            "boot: Sony HB-F1XV; RAM={}KiB VRAM=128KiB; ROMs={}; trace={}",
            options.ram_kib,
            options.bios_dir.display(),
            options.trace.is_some()
        );
        while session.machine.cycles() < max_cycles {
            session.run_cycles(sony_msx::devices::vdp::CYCLES_PER_FRAME);
            if boot_ready(&session.machine.bus.vdp.text_screen(), options.expect) {
                break;
            }
        }
        let reached_basic = basic_ready(&session.machine.bus.vdp.text_screen());
        let reached_target = boot_ready(&session.machine.bus.vdp.text_screen(), options.expect);
        if reached_target {
            if let Some(log) = &mut log {
                log.event(
                    Level::Info,
                    session.machine.cycles(),
                    "boot_ready",
                    if reached_basic {
                        "Sony MSX BASIC prompt observed in VRAM"
                    } else {
                        "MSX-DOS command prompt observed in VRAM"
                    },
                )?;
            }
            eprintln!(
                "{} ready: cycles={} instructions={} frames={} pc={:04x}",
                if reached_basic { "BASIC" } else { "DOS" },
                session.machine.cycles(),
                session.instructions,
                session.machine.frames(),
                session.machine.cpu.regs.pc
            );
            if let Some(text) = &options.command {
                if let Some(log) = &mut log {
                    log.event(
                        Level::Info,
                        session.machine.cycles(),
                        "keyboard_command",
                        text,
                    )?;
                }
                for key in keys.unwrap_or_default() {
                    key.set(&mut session.machine.bus.keyboard, true);
                    session.run_cycles(3 * sony_msx::devices::vdp::CYCLES_PER_FRAME);
                    key.set(&mut session.machine.bus.keyboard, false);
                    session.run_cycles(3 * sony_msx::devices::vdp::CYCLES_PER_FRAME);
                    if key.is_enter() {
                        session.run_cycles(
                            options.settle_frames * sony_msx::devices::vdp::CYCLES_PER_FRAME,
                        );
                    }
                }
            }
        }
        Ok(())
    })();
    let reached_basic = basic_ready(&session.machine.bus.vdp.text_screen());
    let reached_dos = dos_ready(&session.machine.bus.vdp.text_screen());
    let reached_target = boot_ready(&session.machine.bus.vdp.text_screen(), options.expect);
    let screen = session.machine.bus.vdp.text_screen();
    let unsupported = session.machine.bus.vdp.unsupported_command_count();
    let warning_result = if unsupported > 0 {
        let message = format!("{unsupported} invalid or unavailable VDP commands were observed");
        if let Some(log) = &mut log {
            log.event(
                Level::Warn,
                session.machine.cycles(),
                "unsupported_vdp_commands",
                &message,
            )
        } else {
            Ok(())
        }
    } else {
        Ok(())
    };
    let session_log_result = if let Some(log) = &mut log {
        log.event(
            if reached_target {
                Level::Info
            } else {
                Level::Error
            },
            session.machine.cycles(),
            "session_end",
            &format!(
                "basic_ready={reached_basic}; dos_ready={reached_dos}; instructions={}; pc={:04x}",
                session.instructions, session.machine.cpu.regs.pc
            ),
        )
    } else {
        Ok(())
    };
    // Persistence is attempted even when a later console/dump/trace operation
    // fails. Only successfully replaced images acknowledge their dirty state.
    let disk_result = if let Some(file) = &mut disk_file {
        if let Some(image) = session.machine.bus.fdc.image_mut() {
            media::flush_with_recovery(file, image, &policy, session.machine.bus.cycles)
        } else {
            Ok(false)
        }
    } else {
        Ok(false)
    };
    let battery_result = stores.flush(&mut session.machine);
    let battery_log_result = if let Some(log) = &mut log {
        match &battery_result {
            Ok(count) => log.event(
                Level::Info,
                session.machine.cycles(),
                "battery_saved",
                &format!("changed_stores={count}"),
            ),
            Err(error) => log.event(
                Level::Error,
                session.machine.cycles(),
                "battery_writeback_failed",
                &error.to_string(),
            ),
        }
    } else {
        Ok(())
    };
    let disk_log_result = if let Some(log) = &mut log {
        match &disk_result {
            Ok(true) => log.event(
                Level::Info,
                session.machine.cycles(),
                "disk_saved",
                "dirty image successfully replaced on disk",
            ),
            Err(error) => log.event(
                Level::Error,
                session.machine.cycles(),
                "disk_writeback_failed",
                &error.to_string(),
            ),
            Ok(false) => Ok(()),
        }
    } else {
        Ok(())
    };
    let stdout_result = io::stdout().lock().write_all(screen.as_bytes());
    let dump_result = options
        .dump_dir
        .as_ref()
        .map(|directory| dump(&session, directory, &screen))
        .transpose();
    // Finalize both diagnostic streams even when the console or dump failed.
    let trace_result = session.trace.take().map(TraceWriter::finish).transpose();
    let log_result = log.map(EventLog::finish).transpose();
    let vdp_trace_result = options
        .vdp_trace
        .as_ref()
        .map(|path| write_vdp_trace(&session, path))
        .transpose();
    let fdc_trace_result = options
        .fdc_trace
        .as_ref()
        .map(|path| write_fdc_trace(&session, path))
        .transpose();
    let audio_result = audio::write_outputs(&session.machine, &options.audio);
    let expansion_result = expansion::write_outputs(&session.machine, &options.expansion);
    // A write-back/recovery failure takes precedence over diagnostic failures.
    let disk_saved = disk_result.as_ref().is_ok_and(|saved| *saved);
    let persistence_errors: Vec<_> = [disk_result.err(), battery_result.err()]
        .into_iter()
        .flatten()
        .map(|error| error.to_string())
        .collect();
    if !persistence_errors.is_empty() {
        return Err(io::Error::other(persistence_errors.join("; ")).into());
    }
    run_result?;
    warning_result?;
    session_log_result?;
    disk_log_result?;
    battery_log_result?;
    dump_result?;
    trace_result?;
    log_result?;
    vdp_trace_result?;
    fdc_trace_result?;
    audio_result?;
    expansion_result?;
    if disk_saved {
        eprintln!("disk: committed completed writes to the mounted image");
    }
    stdout_result?;
    if !reached_target {
        return Err(io::Error::other(format!(
            "boot target {:?} not reached within {} frames; pc={:04x}",
            options.expect, options.frames, session.machine.cpu.regs.pc
        ))
        .into());
    }
    Ok(())
}

fn dump(session: &Session, directory: &Path, screen: &str) -> io::Result<()> {
    let machine = &session.machine;
    let mut state = output::create_new(&directory.join("state.txt"))?;
    writeln!(
        state,
        "format=sony-msx-state-v1\ncycles={}\ninstructions={}\nframes={}\nregisters={:?}\niff1={}\niff2={}\nim={}\nhalted={}\nprimary={:02x}\nsecondary={:02x?}\nmapper={:02x?}\nvdp={:02x?}\nunsupported_vdp_commands={}",
        machine.cycles(),
        session.instructions,
        machine.frames(),
        machine.cpu.regs,
        machine.cpu.iff1,
        machine.cpu.iff2,
        machine.cpu.im,
        machine.cpu.halted,
        machine.bus.primary_select(),
        machine.bus.slots.secondary,
        machine.bus.ram.segments,
        machine.bus.vdp.registers(),
        machine.bus.vdp.unsupported_command_count()
    )?;
    let statuses: Vec<u8> = (0..10).map(|index| machine.bus.vdp.status(index)).collect();
    writeln!(
        state,
        "firmware={:?}\nhalnote_sram={:?}\nchipset_sram={:?}\nrtc={:?}\npause={:?}\njoysticks={:?}\nrensha={:?}\ncassette={:?}\nprinter_busy={}\nprinter_bytes={}\nprinter_dropped={}",
        machine.bus.firmware.snapshot(),
        machine.bus.firmware.sram().snapshot(),
        machine.bus.chipset.sram().snapshot(),
        machine.bus.rtc.snapshot(),
        machine.bus.peripherals.pause(),
        machine.bus.peripherals.joystick(),
        machine.bus.peripherals.rensha(),
        machine.bus.peripherals.cassette().snapshot(),
        machine.bus.peripherals.printer().busy(),
        machine.bus.peripherals.printer().captured_bytes().len(),
        machine.bus.peripherals.printer().dropped()
    )?;
    output::create_new(&directory.join("halnote-sram.bin"))?
        .write_all(machine.bus.firmware.sram().bytes())?;
    output::create_new(&directory.join("chipset-sram.bin"))?
        .write_all(machine.bus.chipset.sram().bytes())?;
    output::create_new(&directory.join("rtc-battery.bin"))?
        .write_all(&machine.bus.rtc.battery_bytes())?;
    for slot in 1..=2 {
        if let Some(cartridge) = machine.bus.cartridge(slot) {
            writeln!(state, "cartridge{slot}={:?}", cartridge.snapshot())?;
            if let Some(sram) = cartridge.sram() {
                output::create_new(&directory.join(format!("cart{slot}-sram.bin")))?
                    .write_all(sram.bytes())?;
            }
        }
        writeln!(
            state,
            "scc{slot}={:?}\nfmpac{slot}={:?}",
            machine
                .bus
                .audio
                .scc_in_slot(slot)
                .map(|chip| chip.snapshot()),
            machine.bus.audio.fmpac(slot).map(|chip| chip.snapshot())
        )?;
    }
    writeln!(
        state,
        "audio={:?}\npsg={:?}\nym2413={:?}\nscc={:?}",
        machine.bus.audio.snapshot(),
        machine.bus.audio.psg().snapshot(),
        machine.bus.audio.ym2413().snapshot(),
        machine.bus.audio.scc().map(|scc| scc.snapshot())
    )?;
    writeln!(
        state,
        "fdc={:?}\nfloppy_head={}\nfloppy_side={}\nfloppy_inserted={}\nfloppy_dirty={}",
        machine.bus.fdc.snapshot(),
        machine.bus.fdc.drive().head_track(),
        machine.bus.fdc.drive().side(),
        machine.bus.fdc.image().is_some(),
        machine.bus.fdc.drive().is_dirty()
    )?;
    writeln!(state, "vdp_palette={:03x?}", machine.bus.vdp.palette())?;
    writeln!(
        state,
        "vdp_status={statuses:02x?}\ncommand={:?}\ncommands_issued={}\ncommands_completed={}",
        machine.bus.vdp.command_snapshot(),
        machine.bus.vdp.commands_issued(),
        machine.bus.vdp.commands_completed()
    )?;
    writeln!(
        state,
        "cpu_tstates={}\nsteps={}\nprefix_pending={}",
        machine.cpu.t_states,
        session.steps,
        machine.cpu.instruction_pending()
    )?;
    output::create_new(&directory.join("ram.bin"))?.write_all(machine.bus.ram.bytes())?;
    output::create_new(&directory.join("vram.bin"))?.write_all(machine.bus.vdp.vram())?;
    output::create_new(&directory.join("screen.txt"))?.write_all(screen.as_bytes())?;
    let (width, height, pixels) = machine.bus.vdp.render_rgb();
    let mut frame = output::create_new(&directory.join("frame.ppm"))?;
    write!(frame, "P6\n{width} {height}\n255\n")?;
    frame.write_all(&pixels)?;
    let mut png = output::create_new(&directory.join("frame.png"))?;
    sony_msx::diagnostics::image::write_png(&mut png, width, height, &pixels)?;
    if let Some(frame) = machine.bus.vdp.completed_frame() {
        let mut png = output::create_new(&directory.join("raster.png"))?;
        sony_msx::diagnostics::image::write_png(
            &mut png,
            frame.width,
            frame.height,
            &frame.pixels,
        )?;
    }
    Ok(())
}

fn write_vdp_trace(session: &Session, path: &Path) -> io::Result<()> {
    let mut writer = BufWriter::new(output::create_new(path)?);
    writeln!(
        writer,
        "# sony-msx-vdp-trace-v1; cycles=emulated-CPU-T-states; CPU accesses=instruction-boundaries; command progress=advance-chunks; values=debug"
    )?;
    writeln!(writer, "cycle\tevent")?;
    if let Some(trace) = session.machine.bus.vdp.graphics_trace() {
        for entry in trace.events() {
            writeln!(writer, "{}\t{:?}", entry.cycle, entry.event)?;
        }
        writeln!(
            writer,
            "# recorded={} dropped={}",
            trace.events().len(),
            trace.dropped()
        )?;
    }
    writer.flush()
}
fn write_fdc_trace(session: &Session, path: &Path) -> io::Result<()> {
    let mut writer = BufWriter::new(output::create_new(path)?);
    writeln!(
        writer,
        "# sony-msx-fdc-trace-v1; cycle=emulated CPU T-states; transfers optional; values=debug\ncycle\tevent"
    )?;
    if let Some(trace) = session.machine.bus.fdc.trace() {
        for entry in trace.events() {
            writeln!(writer, "{}\t{:?}", entry.cycle, entry.event)?;
        }
        writeln!(
            writer,
            "# recorded={} dropped={}",
            trace.events().len(),
            trace.dropped()
        )?;
    }
    writer.flush()
}
