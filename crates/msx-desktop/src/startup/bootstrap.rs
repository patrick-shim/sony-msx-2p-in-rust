//! Allowlisted installation assets. Atomic creation never replaces existing user data.
use super::StartupWorkspace;
use msx_disk_storage::{PersistentFormat, WritePolicy};
use sony_msx::{diagnostics::digest::sha256_hex, machine::BiosImages};
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

const FM_PAC: &str = "roms/fmpac/fmpac.rom";

fn read_asset(path: &Path, maximum: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(maximum as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > maximum {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "bundled asset exceeds its expected size",
        ));
    }
    Ok(bytes)
}
pub(super) fn bootstrap(source: &Path, result: &mut StartupWorkspace) -> io::Result<()> {
    let policy = WritePolicy::bootstrap(&result.path)?;
    let mut assets: Vec<_> = BiosImages::FILES
        .iter()
        .map(|(name, size)| (PathBuf::from("local/bios").join(name), Some(*size), true))
        .collect();
    assets.push((PathBuf::from(FM_PAC), Some(65536), true));
    assets.push((PathBuf::from("local/catalogs/softwaredb.xml"), None, false));
    for (relative, expected, required) in assets {
        let target = policy.validate(&relative)?;
        match fs::symlink_metadata(&target) {
            Ok(metadata) => {
                if !metadata.is_file() || expected.is_some_and(|size| metadata.len() != size as u64)
                {
                    result.warnings.push(format!("Existing asset {} was preserved; its size/type is invalid. Select a valid BIOS or repair that file explicitly.",target.display()));
                }
                continue;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let from = source.join(&relative);
        let bytes = match read_asset(&from, expected.unwrap_or(16 * 1024 * 1024)) {
            Ok(bytes) => bytes,
            Err(error) if !required && error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => {
                result.warnings.push(format!(
                    "Bundled asset {} could not be imported: {error}",
                    from.display()
                ));
                continue;
            }
        };
        if expected.is_some_and(|size| bytes.len() != size)
            || relative == Path::new(FM_PAC)
                && (bytes.get(..2) != Some(b"AB") || bytes.get(0x18..0x20) != Some(b"PAC2OPLL"))
        {
            result.warnings.push(format!(
                "Bundled asset {} has an invalid size/header; no file was created",
                from.display()
            ));
            continue;
        }
        match policy.create_atomic_bytes(&target, &bytes) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => result.warnings.push(format!(
                "Could not import missing asset {}: {error}",
                target.display()
            )),
        }
    }
    if source.join("local/saves").is_dir()
        && let Err(error) = seed_battery(source, &result.path)
    {
        result
            .warnings
            .push(format!("Could not import the initial FM-PAC save: {error}"));
    }
    Ok(())
}

// Match the session's slot-2 identity against the *installed* FM-PAC. A user
// may have retained a different ROM. Never import the battery under another ID.
fn seed_battery(source: &Path, workspace: &Path) -> io::Result<()> {
    let rom = read_asset(&workspace.join(FM_PAC), 65536)?;
    let identity = sha256_hex(&rom);
    let relative = PathBuf::from(format!("local/saves/cart2-FMPAC-{identity}.sram"));
    let policy = WritePolicy::battery(workspace)?;
    let target = policy.validate(&relative)?;
    if target.try_exists()? {
        return Ok(());
    }
    let path = source.join(relative);
    if !path.try_exists()? {
        return Ok(());
    }
    let format = PersistentFormat::FmPac;
    let length = format.decoded_length() + b"PAC2 BACKUP DATA".len();
    let data = read_asset(&path, length)?;
    if data.len() != length || !data.starts_with(b"PAC2 BACKUP DATA") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid PAC2 backup",
        ));
    }
    match policy.create_atomic_bytes(&target, &data) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        result => result,
    }
}
