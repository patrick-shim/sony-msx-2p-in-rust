use super::expansion::ExpansionOptions;
use sony_msx::audio::{
    capture::CaptureConfig,
    clock::{DEFAULT_SAMPLE_RATE, validate_rate},
    trace::AudioTraceConfig,
};
use sony_msx::devices::vdp::trace::GraphicsTraceConfig;
use sony_msx::diagnostics::TraceConfig;
use sony_msx::diagnostics::logging::Level;
use std::{io, path::PathBuf};

pub const HELP: &str = "Sony HB-F1XV emulator (Rust) — cartridge and peripheral milestone

sony-msx boot [--bios-dir local/bios] [--frames 1800] [--type \"PRINT 2+2\"]
              [--dump-dir artifacts/boot] [--trace artifacts/trace.tsv]
              [--trace-bus] [--trace-start-cycle N] [--trace-end-cycle N]
              [--trace-limit 100000]
              [--log artifacts/events.jsonl] [--log-level info|debug|warn|error]
              [--vdp-trace artifacts/vdp.tsv] [--vdp-trace-limit 10000]
              [--vdp-trace-start-cycle N] [--vdp-trace-end-cycle N]
              [--vdp-trace-vram] [--vdp-trace-lines]
              [--disk local/disks/image.dsk] [--disk-writable]
              [--ram 64|128|256|512] [--expect any|basic|dos]
              [--settle-frames 30] [--fdc-trace artifacts/fdc.tsv]
              [--fdc-trace-start-cycle N] [--fdc-trace-end-cycle N]
              [--fdc-trace-limit 10000] [--fdc-trace-bytes]
              [--scc-rom local/cartridges/game.rom]
              [--audio-wav artifacts/audio.wav] [--audio-rate 48000]
              [--audio-start-cycle N] [--audio-end-cycle N]
              [--audio-limit 1440000] [--audio-no-dc]
              [--audio-trace artifacts/audio.tsv] [--audio-trace-limit 10000]
              [--audio-trace-start-cycle N] [--audio-trace-end-cycle N]
              [--audio-trace-samples] [--audio-trace-reads]
              [--cart1 ROM --cart1-type Normal] [--cart2 ROM --cart2-type ASCII8]
              [--cart1-sram local/saves/game.sram] [--cart2-sram PATH]
              [--save-dir local/saves]
              [--cartridge-trace artifacts/carts.tsv] [--cartridge-trace-limit 10000]
              [--cartridge-trace-start-cycle N] [--cartridge-trace-end-cycle N]
              [--peripheral-trace artifacts/peripherals.tsv] [--peripheral-trace-limit 65536]
              [--printer-out artifacts/printer.bin] [--cassette-out artifacts/tape.tsv]
              [--cassette-pattern 0101] [--cassette-period 895]
              [--cassette-image TAPE.cas|TAPE.wav] [--cassette-baud 1200|2400]
              [--cassette-wav artifacts/recording.wav]
              [--joystick1 up,a] [--joystick2 none] [--rensha 0] [--speed-level 0]
              [--pause-until-cycle N]
sony-msx cpu-test --program local/exercisers/zexdoc.com
                  [--max-instructions 40000000000] [--expected-groups 67]

Boot executes the unmodified Sony ROMs. --expect checks the BASIC or DOS prompt;
--type enters text through the emulated keyboard after that prompt. Disk images
mount read-only by default. --disk-writable enables write-back only to workspace
artifacts/ or local/disks/. Completed changes are saved on session exit; allow
enough --settle-frames after each entered line for guest commands to finish.
Raw images: 360 or 720 KiB.
All tracing is off by default. Diagnostic outputs must be new files under this
workspace's artifacts/ directory. Bus times are instruction boundaries; FDC
events also carry their scheduled emulated-cycle deadlines.
Audio is synthesized deterministically in emulated time and may be exported as
mono 16-bit PCM WAV. Capture/trace windows are bounded; reaching a cap stops
recording, not the chips. No host audio driver is required.
Cartridge SRAM persists under workspace local/saves/ by ROM SHA-256 identity;
--save-dir also enables Halnote, S1985 and RTC battery persistence. Existing
saves must have the correct size/format. Failed writes preserve recovery bytes.
Mapper names: Normal, Mirrored, 8kB, 16kB, ASCII8, ASCII16, Konami, KonamiSCC,
FMPAC, ASCII8SRAM2/8, ASCII16SRAM2/8. ROMs are always read-only.
";

pub struct AudioOptions {
    pub wav: Option<PathBuf>,
    pub rate: u32,
    pub capture: CaptureConfig,
    pub trace: Option<PathBuf>,
    pub trace_config: AudioTraceConfig,
    pub dc_block: bool,
    pub scc_rom: Option<PathBuf>,
}
impl Default for AudioOptions {
    fn default() -> Self {
        Self {
            wav: None,
            rate: DEFAULT_SAMPLE_RATE,
            capture: CaptureConfig::default(),
            trace: None,
            trace_config: AudioTraceConfig::default(),
            dc_block: true,
            scc_rom: None,
        }
    }
}

pub struct BootOptions {
    pub bios_dir: PathBuf,
    pub frames: u64,
    pub command: Option<String>,
    pub dump_dir: Option<PathBuf>,
    pub trace: Option<PathBuf>,
    pub trace_config: TraceConfig,
    pub log: Option<PathBuf>,
    pub log_level: Level,
    pub vdp_trace: Option<PathBuf>,
    pub vdp_trace_config: GraphicsTraceConfig,
    pub disk: Option<PathBuf>,
    pub disk_writable: bool,
    pub ram_kib: usize,
    pub expect: BootTarget,
    pub settle_frames: u64,
    pub fdc_trace: Option<PathBuf>,
    pub fdc_trace_start: u64,
    pub fdc_trace_end: Option<u64>,
    pub fdc_trace_limit: usize,
    pub fdc_trace_bytes: bool,
    pub audio: AudioOptions,
    pub expansion: ExpansionOptions,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootTarget {
    Any,
    Basic,
    Dos,
}
pub struct CpuOptions {
    pub program: PathBuf,
    pub max_instructions: u64,
    pub expected_groups: usize,
}
pub enum Command {
    Help,
    Boot(Box<BootOptions>),
    CpuTest(CpuOptions),
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

pub fn parse(args: impl IntoIterator<Item = String>) -> io::Result<Command> {
    let mut args = args.into_iter();
    let Some(command) = args.next() else {
        return Ok(Command::Help);
    };
    match command.as_str() {
        "--help" | "-h" | "help" => Ok(Command::Help),
        "boot" => {
            let mut options = BootOptions {
                bios_dir: "local/bios".into(),
                frames: 1800,
                command: None,
                dump_dir: None,
                trace: None,
                trace_config: TraceConfig::default(),
                log: None,
                log_level: Level::Info,
                vdp_trace: None,
                vdp_trace_config: GraphicsTraceConfig::default(),
                disk: None,
                disk_writable: false,
                ram_kib: 64,
                expect: BootTarget::Any,
                settle_frames: 30,
                fdc_trace: None,
                fdc_trace_start: 0,
                fdc_trace_end: None,
                fdc_trace_limit: 10_000,
                fdc_trace_bytes: false,
                audio: AudioOptions::default(),
                expansion: ExpansionOptions::default(),
            };
            while let Some(flag) = args.next() {
                if flag == "--trace-bus" {
                    options.trace_config.bus = true;
                    continue;
                }
                if flag == "--vdp-trace-vram" {
                    options.vdp_trace_config.vram_writes = true;
                    continue;
                }
                if flag == "--vdp-trace-lines" {
                    options.vdp_trace_config.scanlines = true;
                    continue;
                }
                if flag == "--disk-writable" {
                    options.disk_writable = true;
                    continue;
                }
                if flag == "--fdc-trace-bytes" {
                    options.fdc_trace_bytes = true;
                    continue;
                }
                if flag == "--audio-trace-samples" {
                    options.audio.trace_config.samples = true;
                    continue;
                }
                if flag == "--audio-trace-reads" {
                    options.audio.trace_config.reads = true;
                    continue;
                }
                if flag == "--audio-no-dc" {
                    options.audio.dc_block = false;
                    continue;
                }
                let value = args
                    .next()
                    .ok_or_else(|| invalid(format!("missing value for {flag}")))?;
                match flag.as_str() {
                    "--bios-dir" => options.bios_dir = value.into(),
                    "--frames" => {
                        options.frames =
                            value.parse().map_err(|_| invalid("invalid frame budget"))?
                    }
                    "--type" => options.command = Some(value),
                    "--dump-dir" => options.dump_dir = Some(value.into()),
                    "--trace" => options.trace = Some(value.into()),
                    "--log" => options.log = Some(value.into()),
                    "--scc-rom" => options.audio.scc_rom = Some(value.into()),
                    "--audio-wav" => options.audio.wav = Some(value.into()),
                    "--audio-rate" => {
                        options.audio.rate = value
                            .parse()
                            .map_err(|_| invalid("invalid audio sample rate"))?
                    }
                    "--audio-start-cycle" => {
                        options.audio.capture.start_cycle = value
                            .parse()
                            .map_err(|_| invalid("invalid PCM start cycle"))?
                    }
                    "--audio-end-cycle" => {
                        options.audio.capture.end_cycle = Some(
                            value
                                .parse()
                                .map_err(|_| invalid("invalid PCM end cycle"))?,
                        )
                    }
                    "--audio-limit" => {
                        options.audio.capture.max_samples = value
                            .parse()
                            .map_err(|_| invalid("invalid PCM sample cap"))?
                    }
                    "--audio-trace" => options.audio.trace = Some(value.into()),
                    "--audio-trace-limit" => {
                        options.audio.trace_config.max_events = value
                            .parse()
                            .map_err(|_| invalid("invalid audio event cap"))?
                    }
                    "--audio-trace-start-cycle" => {
                        options.audio.trace_config.start_cycle = value
                            .parse()
                            .map_err(|_| invalid("invalid audio trace start"))?
                    }
                    "--audio-trace-end-cycle" => {
                        options.audio.trace_config.end_cycle = Some(
                            value
                                .parse()
                                .map_err(|_| invalid("invalid audio trace end"))?,
                        )
                    }
                    "--disk" => options.disk = Some(value.into()),
                    "--ram" => {
                        options.ram_kib = value.parse().map_err(|_| invalid("invalid RAM size"))?
                    }
                    "--expect" => {
                        options.expect = match value.as_str() {
                            "any" => BootTarget::Any,
                            "basic" => BootTarget::Basic,
                            "dos" => BootTarget::Dos,
                            _ => return Err(invalid("boot target must be any, basic or dos")),
                        }
                    }
                    "--settle-frames" => {
                        options.settle_frames = value
                            .parse()
                            .map_err(|_| invalid("invalid post-command frame budget"))?
                    }
                    "--fdc-trace" => options.fdc_trace = Some(value.into()),
                    "--fdc-trace-start-cycle" => {
                        options.fdc_trace_start = value
                            .parse()
                            .map_err(|_| invalid("invalid floppy trace start"))?
                    }
                    "--fdc-trace-end-cycle" => {
                        options.fdc_trace_end = Some(
                            value
                                .parse()
                                .map_err(|_| invalid("invalid floppy trace end"))?,
                        )
                    }
                    "--fdc-trace-limit" => {
                        options.fdc_trace_limit = value
                            .parse()
                            .map_err(|_| invalid("invalid floppy trace limit"))?
                    }
                    "--vdp-trace" => options.vdp_trace = Some(value.into()),
                    "--vdp-trace-limit" => {
                        options.vdp_trace_config.max_events = value
                            .parse()
                            .map_err(|_| invalid("invalid graphics trace limit"))?
                    }
                    "--vdp-trace-start-cycle" => {
                        options.vdp_trace_config.start_cycle = value
                            .parse()
                            .map_err(|_| invalid("invalid graphics trace start"))?
                    }
                    "--vdp-trace-end-cycle" => {
                        options.vdp_trace_config.end_cycle = Some(
                            value
                                .parse()
                                .map_err(|_| invalid("invalid graphics trace end"))?,
                        )
                    }
                    "--log-level" => {
                        options.log_level =
                            Level::parse(&value).ok_or_else(|| invalid("invalid log level"))?
                    }
                    "--trace-start-cycle" => {
                        options.trace_config.start_cycle =
                            value.parse().map_err(|_| invalid("invalid trace start"))?
                    }
                    "--trace-end-cycle" => {
                        options.trace_config.end_cycle =
                            Some(value.parse().map_err(|_| invalid("invalid trace end"))?)
                    }
                    "--trace-limit" => {
                        options.trace_config.max_records =
                            value.parse().map_err(|_| invalid("invalid trace limit"))?
                    }
                    _ => {
                        if !options.expansion.parse_value(&flag, &value)? {
                            return Err(invalid(format!("unknown boot option {flag}")));
                        }
                    }
                }
            }
            if options.frames == 0 || options.frames.checked_mul(228 * 262).is_none() {
                return Err(invalid("invalid frame budget"));
            }
            validate_rate(options.audio.rate).map_err(|error| invalid(error.to_string()))?;
            options.expansion.validate()?;
            if options.audio.scc_rom.is_some() && options.expansion.carts[0].path.is_some() {
                return Err(invalid("--scc-rom conflicts with --cart1"));
            }
            options
                .audio
                .capture
                .validate()
                .map_err(|error| invalid(error.to_string()))?;
            if options
                .audio
                .trace_config
                .end_cycle
                .is_some_and(|end| end <= options.audio.trace_config.start_cycle)
            {
                return Err(invalid("audio trace end must exceed start"));
            }
            if options.audio.trace_config.max_events > 1_000_000 {
                return Err(invalid("audio trace cap exceeds 1000000 events"));
            }
            if options.audio.trace.is_none()
                && (options.audio.trace_config.samples || options.audio.trace_config.reads)
            {
                return Err(invalid("audio trace detail flags require --audio-trace"));
            }
            if ![64, 128, 256, 512].contains(&options.ram_kib) {
                return Err(invalid("RAM size must be 64,128,256 or512 KiB"));
            }
            if options.settle_frames.checked_mul(228 * 262).is_none() {
                return Err(invalid("post-command frame budget overflows"));
            }
            if options.disk.is_none() && options.disk_writable {
                return Err(invalid("--disk-writable requires --disk"));
            }
            if options.fdc_trace_limit > 1_000_000 {
                return Err(invalid("floppy trace limit must not exceed1000000events"));
            }
            if options
                .fdc_trace_end
                .is_some_and(|end| end <= options.fdc_trace_start)
            {
                return Err(invalid("floppy trace end must exceed start"));
            }
            if options.fdc_trace.is_none() && options.fdc_trace_bytes {
                return Err(invalid("--fdc-trace-bytes requires --fdc-trace"));
            }
            if options
                .trace_config
                .end_cycle
                .is_some_and(|end| end <= options.trace_config.start_cycle)
            {
                return Err(invalid("trace end must exceed start"));
            }
            if options.trace.is_none() && options.trace_config.bus {
                return Err(invalid("--trace-bus requires --trace"));
            }
            if options
                .vdp_trace_config
                .end_cycle
                .is_some_and(|end| end <= options.vdp_trace_config.start_cycle)
            {
                return Err(invalid("graphics trace end must exceed start"));
            }
            if options.vdp_trace_config.max_events > 1_000_000 {
                return Err(invalid(
                    "graphics trace limit must not exceed 1000000 events",
                ));
            }
            if options.vdp_trace.is_none()
                && (options.vdp_trace_config.vram_writes || options.vdp_trace_config.scanlines)
            {
                return Err(invalid("graphics trace details require --vdp-trace"));
            }
            Ok(Command::Boot(Box::new(options)))
        }
        "cpu-test" => {
            let mut program = None;
            let mut max_instructions = 40_000_000_000;
            let mut expected_groups = 67;
            while let Some(flag) = args.next() {
                let value = args
                    .next()
                    .ok_or_else(|| invalid(format!("missing value for {flag}")))?;
                match flag.as_str() {
                    "--program" => program = Some(PathBuf::from(value)),
                    "--max-instructions" => {
                        max_instructions = value
                            .parse()
                            .map_err(|_| invalid("invalid instruction budget"))?
                    }
                    "--expected-groups" => {
                        expected_groups = value
                            .parse()
                            .map_err(|_| invalid("invalid verdict count"))?
                    }
                    _ => return Err(invalid(format!("unknown CPU-test option {flag}"))),
                }
            }
            if max_instructions == 0 || expected_groups == 0 {
                return Err(invalid("budgets and verdict count must be positive"));
            }
            Ok(Command::CpuTest(CpuOptions {
                program: program.ok_or_else(|| invalid("--program is required"))?,
                max_instructions,
                expected_groups,
            }))
        }
        _ => Err(invalid(format!("unknown command {command}; use --help"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|s| (*s).into()).collect()
    }
    #[test]
    fn invalid_configuration_fails_before_emulation() {
        for argv in [
            &["boot", "--frames", "0"][..],
            &["boot", "--trace-bus"],
            &["boot", "--disk-writable"],
            &["boot", "--ram", "65"],
            &["boot", "--expect", "unknown"],
            &["boot", "--fdc-trace-bytes"],
            &["boot", "--fdc-trace-limit", "1000001"],
            &[
                "boot",
                "--fdc-trace-start-cycle",
                "10",
                "--fdc-trace-end-cycle",
                "10",
            ],
            &["boot", "--settle-frames", "18446744073709551615"],
            &["cpu-test"],
            &[
                "boot",
                "--trace-start-cycle",
                "20",
                "--trace-end-cycle",
                "10",
            ],
            &["boot", "--unknown", "x"],
        ] {
            assert!(parse(args(argv)).is_err(), "{argv:?}");
        }
    }
    #[test]
    fn disk_session_options_bind_media_protection_budget_and_bounded_trace() {
        let Command::Boot(options) = parse(args(&[
            "boot",
            "--disk",
            "local/disks/test.dsk",
            "--disk-writable",
            "--ram",
            "512",
            "--expect",
            "basic",
            "--settle-frames",
            "600",
            "--fdc-trace",
            "artifacts/fdc.tsv",
            "--fdc-trace-bytes",
            "--fdc-trace-start-cycle",
            "100",
            "--fdc-trace-end-cycle",
            "200",
            "--fdc-trace-limit",
            "42",
        ]))
        .unwrap() else {
            panic!("expected boot")
        };
        assert_eq!(options.disk.unwrap(), PathBuf::from("local/disks/test.dsk"));
        assert!(options.disk_writable);
        assert_eq!(options.ram_kib, 512);
        assert_eq!(options.expect, BootTarget::Basic);
        assert_eq!(options.settle_frames, 600);
        assert!(options.fdc_trace_bytes);
        assert_eq!(
            (
                options.fdc_trace_start,
                options.fdc_trace_end,
                options.fdc_trace_limit
            ),
            (100, Some(200), 42)
        );
    }
}
