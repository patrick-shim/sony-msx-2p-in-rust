//! Read the installer-owned workspace locator. Fail closed if it points to lost data.
use super::{StartupContext, absolute, check_root};
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};
const WORKSPACE_LOCATOR: &str = "workspace-location.txt";
const WORKSPACE_LOCATOR_HEADER: &str = "MSX-STUDIO-WORKSPACE/1";
const MAX_WORKSPACE_LOCATOR_BYTES: u64 = 16 * 1024;

fn no_reparse_ancestors(path: &Path) -> io::Result<()> {
    for ancestor in path.ancestors() {
        let metadata = fs::symlink_metadata(ancestor)?;
        #[cfg(windows)]
        let reparse = {
            use std::os::windows::fs::MetadataExt;
            metadata.file_attributes() & 0x400 != 0
        };
        #[cfg(not(windows))]
        let reparse = metadata.file_type().is_symlink();
        if reparse {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Saved workspace paths must not contain junctions or symbolic links",
            ));
        }
    }
    Ok(())
}

pub(super) fn remembered_workspace(
    exe_dir: &Path,
    context: &StartupContext,
    installation: Option<&Path>,
) -> io::Result<Option<PathBuf>> {
    let locator = exe_dir.join(WORKSPACE_LOCATOR);
    let metadata = match fs::symlink_metadata(&locator) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let read = || -> io::Result<PathBuf> {
        no_reparse_ancestors(&locator)?;
        if !metadata.is_file() || metadata.len() > MAX_WORKSPACE_LOCATOR_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "The workspace locator is not a bounded regular file",
            ));
        }
        let mut bytes = Vec::new();
        fs::File::open(&locator)?
            .take(MAX_WORKSPACE_LOCATOR_BYTES + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_WORKSPACE_LOCATOR_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "The workspace locator exceeds 16 KiB",
            ));
        }
        let text = std::str::from_utf8(&bytes)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let mut lines = text.trim_start_matches('\u{feff}').lines();
        if lines.next() != Some(WORKSPACE_LOCATOR_HEADER) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "The workspace locator has an unsupported format",
            ));
        }
        let value = lines
            .next()
            .filter(|value| !value.is_empty() && !value.chars().any(char::is_control));
        let value = value.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "The saved data-folder path is empty or invalid",
            )
        })?;
        if lines.next().is_some() || !Path::new(value).is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "The saved data-folder path must be one absolute path",
            ));
        }
        let path = absolute(Path::new(value), &context.current_directory)?;
        if path.parent().is_none() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "The saved data folder cannot be a filesystem root",
            ));
        }
        no_reparse_ancestors(&path)?;
        let path = path.canonicalize()?;
        check_root(&path, context, installation)?;
        Ok(path)
    };
    read().map(Some).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!(
                "Cannot use the data folder recorded in {}: {error}. Reconnect or restore that folder, rerun setup to select it, or start with --workspace <folder>. No alternate data folder was selected.",
                locator.display()
            ),
        )
    })
}
