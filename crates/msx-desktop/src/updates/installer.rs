//! A failed, cancelled or abandoned transfer owns and removes its private directory.
use super::release::Release;
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    path::Path,
    process::Command,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};
use tempfile::TempDir;

#[derive(Default)]
pub(super) struct Transfer {
    pub received: AtomicU64,
    pub cancelled: AtomicBool,
}

pub(super) struct Installer {
    directory: TempDir,
    release: Release,
}

impl Installer {
    pub fn receive(
        parent: &Path,
        release: Release,
        source: impl Read,
        transfer: &Transfer,
    ) -> Result<Self, &'static str> {
        let parent = parent
            .canonicalize()
            .map_err(|_| "Temporary storage unavailable.")?;
        if parent
            .components()
            .any(|c| c.as_os_str().eq_ignore_ascii_case("sony-msx-hbf1xv-codex"))
        {
            return Err("Temporary directory is protected.");
        }
        let mut builder = tempfile::Builder::new();
        builder.prefix("MSX-Studio-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        let directory = builder
            .tempdir_in(parent)
            .map_err(|_| "Cannot create installer folder.")?;
        let dest = directory.path().join(&release.filename);
        let mut file = File::create_new(dest).map_err(|_| "Cannot create installer.")?;
        verify(&release, source, &mut file, transfer)?;
        file.sync_all().map_err(|_| "Cannot save installer.")?;
        Ok(Self { directory, release })
    }

    pub(super) fn recheck(&self) -> Result<File, &'static str> {
        let path = self.directory.path().join(&self.release.filename);
        let error = "The installer changed after download.";
        if !path.symlink_metadata().map_err(|_| error)?.is_file() {
            return Err(error);
        }
        let mut options = OpenOptions::new();
        options.read(true);
        // Keep write/delete sharing disabled until CreateProcess has opened the image.
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 1);
        let mut file = options.open(path).map_err(|_| error)?;
        verify(
            &self.release,
            &mut file,
            std::io::sink(),
            &Transfer::default(),
        )?;
        Ok(file)
    }

    pub fn launch(self, workspace: &Path, automatic: bool) -> Result<(), &'static str> {
        let _verified = self.recheck()?;
        let path = self.directory.path().join(&self.release.filename);
        let mut command = if cfg!(windows) {
            let mut command = Command::new(&path);
            configure_windows(&mut command, workspace, automatic)?;
            command
        } else if cfg!(target_os = "macos") {
            let mut command = Command::new("/usr/bin/open");
            command.arg(&path);
            command
        } else {
            return Err("No installer is available for this system.");
        };
        command
            .env_remove(super::endpoint::TOKEN)
            .env_remove("GH_TOKEN")
            .env_remove("GITHUB_TOKEN")
            .current_dir(self.directory.path())
            .spawn()
            .map_err(|_| "Unable to start the installer. Please retry from Tools.")?;
        // The native installer continues reading its payload after Studio exits.
        let _ = self.directory.keep();
        Ok(())
    }
}

/// Never start unattended setup from a development build or portable copy.
pub(super) fn is_installed() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    if cfg!(windows) {
        exe.ends_with("MSX Studio.exe")
            && exe.parent().is_some_and(|dir| {
                dir.join("payload-manifest.json").is_file()
                    && dir.join("workspace-location.txt").is_file()
            })
    } else {
        cfg!(target_os = "macos")
            && exe == Path::new("/Applications/MSX Studio.app/Contents/MacOS/MSX Studio")
    }
}

pub(super) fn configure_windows(
    command: &mut Command,
    workspace: &Path,
    automatic: bool,
) -> Result<(), &'static str> {
    if automatic {
        // Preserve setup's remembered workspace, even when Studio was launched
        // with a temporary --workspace override. Never close other sessions.
        command.args([
            "/SILENT",
            "/SP-",
            "/NORESTART",
            "/NORESTARTAPPLICATIONS",
            "/NOCLOSEAPPLICATIONS",
        ]);
    } else {
        command.arg(windows_data_argument(workspace)?);
    }
    command.arg(format!("/UPDATEPID={}", std::process::id()));
    Ok(())
}

/// canonicalize() produces extended Windows paths. Setup accepts ordinary
/// drive and UNC paths, and explicitly rejects device namespaces.
pub(super) fn windows_data_argument(workspace: &Path) -> Result<String, &'static str> {
    let path = workspace.to_str().ok_or("Unsupported workspace path.")?;
    if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
        return Ok(format!(r"/DATADIR=\\{unc}"));
    }
    let path = path.strip_prefix(r"\\?\").unwrap_or(path);
    Ok(format!("/DATADIR={path}"))
}

fn verify(
    release: &Release,
    mut source: impl Read,
    mut target: impl Write,
    transfer: &Transfer,
) -> Result<(), &'static str> {
    let mut hash = Sha256::new();
    let mut received = 0;
    let mut buffer = [0; 32 * 1024];
    loop {
        if transfer.cancelled.load(Ordering::Relaxed) {
            return Err("Download cancelled.");
        }
        let count = source
            .read(&mut buffer)
            .map_err(|_| "Installer transfer interrupted.")?;
        if count == 0 {
            break;
        }
        received += count as u64;
        if received > release.size {
            return Err("Installer exceeds the published size.");
        }
        hash.update(&buffer[..count]);
        target
            .write_all(&buffer[..count])
            .map_err(|_| "Cannot save installer.")?;
        transfer.received.store(received, Ordering::Relaxed);
    }
    if received != release.size || <[u8; 32]>::from(hash.finalize()) != release.sha256 {
        return Err("Installer verification failed. Download discarded.");
    }
    Ok(())
}
