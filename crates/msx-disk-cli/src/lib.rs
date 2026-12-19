//! Standalone disk utility. This crate has no dependency on the emulator.
#![forbid(unsafe_code)]

pub mod compatibility;
// Shared, independently authored std-only digest; never links the emulator.
#[path = "../../../src/diagnostics/digest.rs"]
mod digest;

use msx_disk_image::{DiskImage, MSX_720K};
use msx_disk_storage::WritePolicy;
use std::{
    ffi::OsString,
    fmt,
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

pub const HELP: &str = "msx-disk --create <file>\nmsx-disk --read <file> [--sector <decimal>] [--range <hex-start>-<hex-end>]\nmsx-disk --format <file> [--force]\nmsx-disk compat-copy --profile gradius-iii-internal-fm <source.dsk> <NEW.dsk>\n\nCreate an empty, non-bootable 720 KiB FAT12 image, inspect bytes, or format an\nexisting image. --sector and --range are mutually exclusive; range end is\nexclusive, hexadecimal offsets have no 0x prefix, and selections must fit the\nfile. --force permits formatting a non-720-KiB file up to 16 MiB. Creation\nalways refuses overwrite. Formatting replaces all existing disk contents.\n\ncompat-copy modifies guest software on a NEW copy only, after exact driver\nSHA-256 and FAT validation. Its JSON stdout records every changed file and\nsource/output identity. The Gradius profile requires Sony internal APRLOPLL MSX-MUSIC and was\ntested with 512 KiB RAM. External FM-PAC stays installed; external-only FM\nfallback is intentionally absent. Original media are never modified.\n\nRelative paths start at this workspace. Writes are confined to artifacts/ and\nlocal/disks/ inside the workspace. Reads may use any file.\nExit codes: 0 success, 1 arguments, 2 I/O, 3 size or write protection.\n";
const MAX_FORMAT_INPUT: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selection {
    All,
    Sector(u16),
    Range { start: u64, end: u64 },
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Help,
    Create(PathBuf),
    Read {
        path: PathBuf,
        selection: Selection,
    },
    Format {
        path: PathBuf,
        force: bool,
    },
    CompatibilityCopy {
        profile: String,
        source: PathBuf,
        destination: PathBuf,
    },
}

#[derive(Debug)]
pub struct CliError {
    pub code: u8,
    message: String,
}
impl CliError {
    fn usage(message: impl Into<String>) -> Self {
        Self {
            code: 1,
            message: message.into(),
        }
    }
    fn io(error: io::Error) -> Self {
        Self {
            code: if error.kind() == io::ErrorKind::PermissionDenied {
                3
            } else {
                2
            },
            message: error.to_string(),
        }
    }
    fn safety(message: impl Into<String>) -> Self {
        Self {
            code: 3,
            message: message.into(),
        }
    }
}
impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for CliError {}
pub fn output_error(error: io::Error) -> CliError {
    CliError::io(error)
}

pub fn parse(arguments: impl IntoIterator<Item = OsString>) -> Result<Command, CliError> {
    let mut arguments = arguments.into_iter().peekable();
    if arguments
        .peek()
        .is_some_and(|argument| argument == "compat-copy")
    {
        return compatibility::parse(arguments);
    }
    let mut operation = None;
    let mut path = None;
    let mut force = false;
    let mut selection = None;
    let mut positional_only = false;
    while let Some(argument) = arguments.next() {
        if !positional_only && argument == "--" {
            positional_only = true;
            continue;
        }
        let text = argument.to_str();
        match text.filter(|_| !positional_only) {
            Some("--create" | "--read" | "--format" | "--help" | "-h") => {
                if operation.is_some() {
                    return Err(CliError::usage("choose exactly one operation"));
                }
                operation = text.map(str::to_owned);
            }
            Some("--force") => {
                if force {
                    return Err(CliError::usage("--force was specified twice"));
                }
                force = true;
            }
            Some("--sector" | "--range") => {
                if selection.is_some() {
                    return Err(CliError::usage("choose one of --sector or --range once"));
                }
                let value = arguments
                    .next()
                    .ok_or_else(|| CliError::usage("selection requires a value"))?;
                let value = value
                    .to_str()
                    .ok_or_else(|| CliError::usage("selection must use ASCII digits"))?;
                selection = Some(if text == Some("--sector") {
                    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
                        return Err(CliError::usage(
                            "sector must be a decimal number from 0 to 1439",
                        ));
                    }
                    let sector = value.parse::<u16>().map_err(|_| {
                        CliError::usage("sector must be a decimal number from 0 to 1439")
                    })?;
                    if usize::from(sector) >= MSX_720K.total_sectors() {
                        return Err(CliError::usage(
                            "sector must be a decimal number from 0 to 1439",
                        ));
                    }
                    Selection::Sector(sector)
                } else {
                    let (start, end) = value
                        .split_once('-')
                        .ok_or_else(|| CliError::usage("range must be hex-start-hex-end"))?;
                    let hex = |value: &str| -> Result<u64, CliError> {
                        if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                            return Err(CliError::usage(
                                "range offsets must be hexadecimal without 0x",
                            ));
                        }
                        u64::from_str_radix(value, 16)
                            .map_err(|_| CliError::usage("range offset exceeds 64 bits"))
                    };
                    let (start, end) = (hex(start)?, hex(end)?);
                    if start >= end {
                        return Err(CliError::usage("range end must be greater than start"));
                    }
                    Selection::Range { start, end }
                });
            }
            Some(value) if value.starts_with('-') => {
                return Err(CliError::usage(format!("unknown option: {value}")));
            }
            _ => {
                if path.replace(PathBuf::from(&argument)).is_some() {
                    return Err(CliError::usage("specify one file"));
                }
            }
        }
    }
    match operation.as_deref() {
        Some("--help" | "-h") if path.is_none() && selection.is_none() && !force => {
            Ok(Command::Help)
        }
        Some("--create") if selection.is_none() && !force => {
            Ok(Command::Create(path.ok_or_else(|| {
                CliError::usage("--create requires a file")
            })?))
        }
        Some("--format") if selection.is_none() => Ok(Command::Format {
            path: path.ok_or_else(|| CliError::usage("--format requires a file"))?,
            force,
        }),
        Some("--read") if !force => Ok(Command::Read {
            path: path.ok_or_else(|| CliError::usage("--read requires a file"))?,
            selection: selection.unwrap_or(Selection::All),
        }),
        Some(_) => Err(CliError::usage(
            "options are not valid for the selected operation",
        )),
        None => Err(CliError::usage(
            "choose --create, --read, --format, or --help",
        )),
    }
}

fn rooted(workspace: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_owned()
    } else {
        workspace.join(path)
    }
}

pub fn execute(
    command: Command,
    workspace: &Path,
    output: &mut impl Write,
) -> Result<(), CliError> {
    match command {
        Command::Help => output.write_all(HELP.as_bytes()).map_err(CliError::io),
        Command::CompatibilityCopy {
            profile,
            source,
            destination,
        } => compatibility::execute(&profile, &source, &destination, workspace, output),
        Command::Create(path) => {
            let policy = WritePolicy::new(workspace).map_err(CliError::io)?;
            policy
                .create_image(&path, &DiskImage::formatted_720k())
                .map_err(CliError::io)?;
            writeln!(output, "Created {} (737280 bytes)", path.display()).map_err(CliError::io)
        }
        Command::Format { path, force } => {
            let policy = WritePolicy::new(workspace).map_err(CliError::io)?;
            let absolute = policy.validate(&path).map_err(CliError::io)?;
            let mut file = File::open(&absolute).map_err(CliError::io)?;
            let metadata = file.metadata().map_err(CliError::io)?;
            if !metadata.is_file() {
                return Err(CliError::safety("format target must be a regular file"));
            }
            if metadata.len() != MSX_720K.byte_len() as u64 && !force {
                return Err(CliError::safety(
                    "format requires a 737280-byte image; --force permits resizing",
                ));
            }
            if metadata.len() > MAX_FORMAT_INPUT {
                return Err(CliError::safety("format input exceeds the 16 MiB limit"));
            }
            let mut expected = Vec::new();
            Read::by_ref(&mut file)
                .take(MAX_FORMAT_INPUT + 1)
                .read_to_end(&mut expected)
                .map_err(CliError::io)?;
            if expected.len() as u64 > MAX_FORMAT_INPUT {
                return Err(CliError::safety(
                    "format input grew beyond the 16 MiB limit",
                ));
            }
            if !force && expected.len() != MSX_720K.byte_len() {
                return Err(CliError::safety("format target size changed during read"));
            }
            drop(file);
            policy
                .replace_if_unchanged(&path, &expected, DiskImage::formatted_720k().bytes())
                .map_err(CliError::io)?;
            writeln!(output, "Formatted {} (737280 bytes)", path.display()).map_err(CliError::io)
        }
        Command::Read { path, selection } => {
            let mut file = File::open(rooted(workspace, &path)).map_err(CliError::io)?;
            let metadata = file.metadata().map_err(CliError::io)?;
            if !metadata.is_file() {
                return Err(CliError::safety("read target must be a regular file"));
            }
            let (start, end) = match selection {
                Selection::All => (0, metadata.len()),
                Selection::Sector(sector) => {
                    let start = u64::from(sector) * 512;
                    (start, start + 512)
                }
                Selection::Range { start, end } => (start, end),
            };
            if start > end || end > metadata.len() {
                return Err(CliError::safety("requested bytes extend beyond the file"));
            }
            file.seek(SeekFrom::Start(start)).map_err(CliError::io)?;
            dump(&mut file, output, start, end - start).map_err(CliError::io)
        }
    }
}

/// Stream a checked byte count, reporting truncation or output failure.
pub fn dump(
    input: &mut impl Read,
    output: &mut impl Write,
    mut offset: u64,
    mut count: u64,
) -> io::Result<()> {
    use std::fmt::Write as _;
    offset
        .checked_add(count)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "hex dump offset overflow"))?;
    while count > 0 {
        let length = count.min(16) as usize;
        let mut bytes = [0u8; 16];
        input.read_exact(&mut bytes[..length])?;
        let mut row = format!("{offset:08x}: ");
        for (index, byte) in bytes.iter().enumerate() {
            if index < length {
                write!(row, "{byte:02x} ").expect("String formatting cannot fail");
            } else {
                row.push_str("   ");
            }
            if index == 7 {
                row.push(' ');
            }
        }
        row.push_str(" |");
        for &byte in &bytes[..length] {
            row.push(if (0x20..=0x7e).contains(&byte) {
                char::from(byte)
            } else {
                '.'
            });
        }
        row.push_str("|\n");
        output.write_all(row.as_bytes())?;
        offset = offset
            .checked_add(length as u64)
            .ok_or_else(|| io::Error::other("hex dump offset overflow"))?;
        count -= length as u64;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn args(value: &[&str]) -> Result<Command, CliError> {
        parse(value.iter().map(OsString::from))
    }
    #[test]
    fn parser_rejects_ambiguous_operations_and_malformed_selections() {
        for arguments in [
            vec![],
            vec!["--create", "--read", "disk"],
            vec!["--create", "disk", "--force"],
            vec!["--format", "disk", "--sector", "0"],
            vec!["--read", "disk", "--force"],
            vec!["--read", "disk", "--sector", "-1"],
            vec!["--read", "disk", "--sector", "+1"],
            vec!["--read", "disk", "--sector", "1440"],
            vec!["--read", "disk", "--sector", "1", "--range", "0-10"],
            vec!["--read", "disk", "--range", "0x0-10"],
            vec!["--read", "disk", "--range", "10-10"],
            vec!["--read", "disk", "--range", "0-10000000000000000"],
            vec!["--read", "disk", "other"],
            vec!["--help", "disk"],
        ] {
            assert_eq!(args(&arguments).unwrap_err().code, 1, "{arguments:?}");
        }
        assert_eq!(
            args(&["disk", "--read", "--range", "a-1F"]).unwrap(),
            Command::Read {
                path: "disk".into(),
                selection: Selection::Range { start: 10, end: 31 }
            }
        );
        assert_eq!(
            args(&["--read", "--", "--disk"]).unwrap(),
            Command::Read {
                path: "--disk".into(),
                selection: Selection::All
            }
        );
    }
    #[test]
    fn hex_dump_matches_golden_boot_row_and_partial_ascii_width() {
        let image = DiskImage::formatted_720k();
        let mut output = Vec::new();
        dump(&mut &image.bytes()[..16], &mut output, 0, 16).unwrap();
        assert_eq!(
            String::from_utf8(output).unwrap(),
            "00000000: eb fe 90 53 4f 4e 59 4d  53 58 20 00 02 02 01 00  |...SONYMSX .....|\n"
        );
        let mut output = Vec::new();
        dump(&mut &[0x20, 0x7e, 0x7f][..], &mut output, 0xab, 3).unwrap();
        assert_eq!(
            String::from_utf8(output).unwrap(),
            "000000ab: 20 7e 7f                                          | ~.|\n"
        );
    }
    #[test]
    fn dump_reports_short_input_and_failed_output() {
        let mut output = Vec::new();
        assert_eq!(
            dump(&mut &[0u8; 16][..], &mut output, u64::MAX, 1)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );
        assert!(output.is_empty());
        assert_eq!(
            dump(&mut &[0u8; 3][..], &mut Vec::new(), 0, 4)
                .unwrap_err()
                .kind(),
            io::ErrorKind::UnexpectedEof
        );
        struct Fail;
        impl Write for Fail {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::Error::new(io::ErrorKind::BrokenPipe, "closed"))
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        assert_eq!(
            dump(&mut &[0u8; 16][..], &mut Fail, 0, 16)
                .unwrap_err()
                .kind(),
            io::ErrorKind::BrokenPipe
        );
        assert_eq!(
            execute(Command::Help, Path::new("."), &mut Fail)
                .unwrap_err()
                .code,
            2
        );
    }
}
