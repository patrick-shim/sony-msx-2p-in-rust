//! Explicit, fingerprinted guest-software repairs on NEW disk copies.
//!
//! No VM traps, ROM patches, filesystem writes, or guessed signatures belong in
//! preparation. The source remains unchanged; publication uses WritePolicy.
use crate::{CliError, Command, digest::sha256_hex, rooted};
use msx_disk_storage::WritePolicy;
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fs::File,
    io::{Read, Write},
    path::Path,
};

mod fat12;
#[cfg(test)]
mod tests;

pub const GRADIUS_INTERNAL_FM: &str = "gradius-iii-internal-fm";
const IMAGE_BYTES: usize = 737_280;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChange {
    pub filename: String,
    pub edits: Vec<ByteChange>,
    pub before_sha256: String,
    pub after_sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ByteChange {
    pub file_offset: usize,
    pub disk_offset: usize,
    pub before: u8,
    pub after: u8,
}

#[derive(Clone, Debug)]
pub struct CompatibilityCopy {
    pub bytes: Vec<u8>,
    pub source_sha256: String,
    pub output_sha256: String,
    pub changes: Vec<FileChange>,
}

impl CompatibilityCopy {
    /// Paths are intentionally absent: identity comes from exact bytes, and
    /// every string below is fixed metadata or a hexadecimal digest.
    pub fn provenance_json(&self) -> String {
        use std::fmt::Write;
        let mut json = format!(
            "{{\"schema\":1,\"profile\":\"{GRADIUS_INTERNAL_FM}\",\"guest_modified\":true,\"source_sha256\":\"{}\",\"output_sha256\":\"{}\",\"reason\":\"Require internal APRLOPLL MSX-MUSIC (Sony HB-F1XV). Detect APRL at4018 instead of OPLL at401C; external-only FM fallback is intentionally absent. External FM-PAC remains installed. Tested with512KiB RAM.\",\"changes\":[",
            self.source_sha256, self.output_sha256,
        );
        for (index, change) in self.changes.iter().enumerate() {
            if index != 0 {
                json.push(',');
            }
            write!(
                json,
                "{{\"file\":\"{}\",\"before_sha256\":\"{}\",\"after_sha256\":\"{}\",\"edits\":[",
                change.filename, change.before_sha256, change.after_sha256
            )
            .expect("String formatting");
            for (index, edit) in change.edits.iter().enumerate() {
                if index != 0 {
                    json.push(',');
                }
                write!(
                    json,
                    "{{\"file_offset\":{},\"disk_offset\":{},\"before\":{},\"after\":{}}}",
                    edit.file_offset, edit.disk_offset, edit.before, edit.after
                )
                .expect("String formatting");
            }
            json.push_str("]}");
        }
        json.push_str("]}");
        json
    }
}

struct Fingerprint<'a> {
    name: &'static [u8; 11],
    length: usize,
    sha256: &'a str,
    address_offset: usize,
    signature_offset: usize,
}

// Factual identities of the supplied 2001 release's four music drivers.
// Select the internal APRLOPLL signature at4018, rather than the generic OPLL
// suffix at401C. Keep slot iteration/EXPTBL association unchanged. This explicit
// Sony compatibility profile does not support external-only MSX-MUSIC machines.
const DRIVERS: [Fingerprint<'static>; 4] = [
    Fingerprint {
        name: b"MAINTITLBIN",
        length: 10_816,
        sha256: "557abc1513735cae37b19075fe741a927e8558ce162fa9dbc52ecf5388308ad5",
        address_offset: 0xcd5,
        signature_offset: 0xd0d,
    },
    Fingerprint {
        name: b"TATEGAMEBIN",
        length: 31_033,
        sha256: "a09adc22289c4741fa3f3617ee59eee1e0db0dd36c67c35ec1418d2b13602d40",
        address_offset: 0x2498,
        signature_offset: 0x24d0,
    },
    Fingerprint {
        name: b"YOKOGAMEBIN",
        length: 31_198,
        sha256: "25cc3f67496d1e7f52735df3617738f74912ed8ff2075bc177f9a1614ac93d66",
        address_offset: 0x253d,
        signature_offset: 0x2575,
    },
    Fingerprint {
        name: b"ENDIGAMEBIN",
        length: 3_840,
        sha256: "a45993f1c773fadb6d294c51b326f9f027b6132f9008f6d70fb7c3193ef3334b",
        address_offset: 0x8e9,
        signature_offset: 0x921,
    },
];

fn invalid(message: impl Into<String>) -> CliError {
    CliError::safety(message)
}

/// Prepare a strictly identified compatibility COPY, without mutating input.
/// Accepts only raw 720-KiB FAT12 media containing all four exact known drivers.
pub fn prepare_copy(profile: &str, source: &[u8]) -> Result<CompatibilityCopy, CliError> {
    if profile != GRADIUS_INTERNAL_FM {
        return Err(invalid("unknown compatibility profile"));
    }
    prepare(source, &DRIVERS)
}

fn prepare(source: &[u8], fingerprints: &[Fingerprint<'_>]) -> Result<CompatibilityCopy, CliError> {
    let files = fat12::files(source)?;
    let mut changes = Vec::with_capacity(fingerprints.len());
    for fingerprint in fingerprints {
        let file = files.get(fingerprint.name).ok_or_else(|| {
            invalid(format!(
                "missing required driver {}",
                display_name(fingerprint.name)
            ))
        })?;
        if file.length != fingerprint.length {
            return Err(invalid(format!(
                "{}: unrecognized driver length",
                display_name(fingerprint.name)
            )));
        }
        let bytes = file.read(source);
        if sha256_hex(&bytes) != fingerprint.sha256 {
            return Err(invalid(format!(
                "{}: unknown or already modified driver SHA-256; no copy created",
                display_name(fingerprint.name)
            )));
        }
        let mut revised = bytes;
        let mut edits = Vec::new();
        // OPLL->APRL changes two characters; P and the final L are unchanged.
        for (file_offset, before, after) in [
            (fingerprint.address_offset, 0x1c, 0x18),
            (fingerprint.signature_offset, 0x4f, 0x41),
            (fingerprint.signature_offset + 2, 0x4c, 0x52),
        ] {
            let disk_offset = file
                .disk_offset(file_offset)
                .ok_or_else(|| invalid("repair offset exceeds driver"))?;
            if source[disk_offset] != before {
                return Err(invalid("expected original FM lookup bytes are absent"));
            }
            revised[file_offset] = after;
            edits.push(ByteChange {
                file_offset,
                disk_offset,
                before,
                after,
            });
        }
        changes.push(FileChange {
            filename: display_name(fingerprint.name),
            edits,
            before_sha256: fingerprint.sha256.to_owned(),
            after_sha256: sha256_hex(&revised),
        });
    }
    if changes
        .iter()
        .flat_map(|change| change.edits.iter().map(|edit| edit.disk_offset))
        .collect::<BTreeSet<_>>()
        .len()
        != changes.len() * 3
    {
        return Err(invalid("repair files share storage"));
    }
    let mut bytes = source.to_vec();
    for change in &changes {
        for edit in &change.edits {
            bytes[edit.disk_offset] = edit.after;
        }
    }
    Ok(CompatibilityCopy {
        source_sha256: sha256_hex(source),
        output_sha256: sha256_hex(&bytes),
        bytes,
        changes,
    })
}

fn display_name(name: &[u8; 11]) -> String {
    format!(
        "{}.{}",
        String::from_utf8_lossy(&name[..8]).trim_end(),
        String::from_utf8_lossy(&name[8..]).trim_end()
    )
}

pub(crate) fn parse(arguments: impl Iterator<Item = OsString>) -> Result<Command, CliError> {
    let args: Vec<_> = arguments.collect();
    if args.len() != 5 || args[1] != "--profile" || args[2] != GRADIUS_INTERNAL_FM {
        return Err(CliError::usage(
            "usage: msx-disk compat-copy --profile gradius-iii-internal-fm <source.dsk> <NEW.dsk>",
        ));
    }
    Ok(Command::CompatibilityCopy {
        profile: GRADIUS_INTERNAL_FM.to_owned(),
        source: args[3].clone().into(),
        destination: args[4].clone().into(),
    })
}

pub(crate) fn execute(
    profile: &str,
    source: &Path,
    destination: &Path,
    workspace: &Path,
    output: &mut impl Write,
) -> Result<(), CliError> {
    let policy = WritePolicy::new(workspace).map_err(CliError::io)?;
    let destination = policy.validate(destination).map_err(CliError::io)?;
    // Refuse existing aliases before reading source. Atomic create-new below
    // also rejects any concurrent creator; it never replaces an entry.
    match std::fs::symlink_metadata(&destination) {
        Ok(_) => {
            return Err(CliError::io(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "compatibility destination already exists",
            )));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(CliError::io(error)),
    }
    let file = File::open(rooted(workspace, source)).map_err(CliError::io)?;
    if !file.metadata().map_err(CliError::io)?.is_file() {
        return Err(invalid("compatibility source must be a regular file"));
    }
    let mut source_bytes = Vec::new();
    file.take(IMAGE_BYTES as u64 + 1)
        .read_to_end(&mut source_bytes)
        .map_err(CliError::io)?;
    let copy = prepare_copy(profile, &source_bytes)?;
    policy
        .create_bytes(&destination, &copy.bytes)
        .map_err(CliError::io)?;
    writeln!(output, "{}", copy.provenance_json()).map_err(CliError::io)
}
