//! Rollback for a single state-restore preparation. Only exclusively created
//! files/directories are owned. Changed paths are retained and reported.
use msx_disk_storage::WritePolicy;
use sony_msx::diagnostics::digest::sha256;
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};
struct CreatedFile {
    path: PathBuf,
    canonical: PathBuf,
    policy: WritePolicy,
    len: usize,
    hash: [u8; 32],
}
struct CreatedDirectory {
    path: PathBuf,
    canonical: PathBuf,
}
#[derive(Default)]
pub(crate) struct StatePreparation {
    files: Vec<CreatedFile>,
    directories: Vec<CreatedDirectory>,
    finished: bool,
}
fn linked(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}
impl StatePreparation {
    fn ensure_directory(
        &mut self,
        policy: &WritePolicy,
        path: &Path,
        requested: &Path,
    ) -> io::Result<()> {
        if let Ok(metadata) = fs::symlink_metadata(path) {
            if linked(&metadata) || !metadata.is_dir() {
                return Err(io::Error::other(
                    "state preparation parent is not an ordinary directory",
                ));
            }
            return Ok(());
        }
        let parent = path
            .parent()
            .ok_or_else(|| io::Error::other("state directory has no parent"))?;
        self.ensure_directory(policy, parent, requested)?;
        policy.validate(requested)?;
        let canonical = parent.canonicalize()?.join(
            path.file_name()
                .ok_or_else(|| io::Error::other("state directory has no name"))?,
        );
        match fs::create_dir(path) {
            Ok(()) => {
                self.directories.push(CreatedDirectory {
                    path: path.to_owned(),
                    canonical,
                });
                Ok(())
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                let metadata = fs::symlink_metadata(path)?;
                if linked(&metadata) || !metadata.is_dir() {
                    Err(io::Error::other("state preparation parent changed"))
                } else {
                    Ok(())
                }
            }
            Err(error) => Err(error),
        }
    }
    pub fn reserve_directory(&mut self, policy: &WritePolicy, path: &Path) -> Result<(), String> {
        let prepare = || -> io::Result<()> {
            policy.validate(&path.join(".state-probe"))?;
            Ok(())
        };
        prepare().map_err(|e| e.to_string())?;
        self.ensure_directory(
            policy,
            path.parent().ok_or("State directory has no parent")?,
            &path.join(".state-probe"),
        )
        .map_err(|e| e.to_string())?;
        let canonical = path
            .parent()
            .ok_or("State directory has no parent")?
            .canonicalize()
            .map_err(|e| e.to_string())?
            .join(path.file_name().ok_or("State directory has no name")?);
        fs::create_dir(path)
            .map_err(|e| format!("Reserve state branch {}: {e}", path.display()))?;
        self.directories.push(CreatedDirectory {
            path: path.to_owned(),
            canonical,
        });
        Ok(())
    }
    pub fn create(
        &mut self,
        policy: &WritePolicy,
        path: &Path,
        bytes: &[u8],
    ) -> Result<(), String> {
        let path = policy.validate(path).map_err(|e| e.to_string())?;
        self.ensure_directory(
            policy,
            path.parent().ok_or("State file has no parent")?,
            &path,
        )
        .map_err(|e| e.to_string())?;
        // Bind ownership before publication. A later directory junction must
        // not make equal bytes in an ordinary save look like our staged file.
        let canonical = path
            .parent()
            .ok_or("State file has no parent")?
            .canonicalize()
            .map_err(|e| e.to_string())?
            .join(path.file_name().ok_or("State file has no name")?);
        policy
            .create_atomic_bytes(&path, bytes)
            .map_err(|e| e.to_string())?;
        self.files.push(CreatedFile {
            path,
            canonical,
            policy: policy.clone(),
            len: bytes.len(),
            hash: sha256(bytes),
        });
        Ok(())
    }
    pub fn commit(mut self) {
        self.finished = true;
    }
    pub fn abort(mut self, error: String) -> String {
        let retained = self.cleanup();
        self.finished = true;
        if retained.is_empty() {
            error
        } else {
            format!(
                "{error}; changed preparation paths retained: {}",
                retained.join(", ")
            )
        }
    }
    fn cleanup(&mut self) -> Vec<String> {
        let mut retained = Vec::new();
        for file in self.files.iter().rev() {
            let unchanged = || -> io::Result<bool> {
                let metadata = fs::symlink_metadata(&file.path)?;
                if !metadata.is_file() || linked(&metadata) || metadata.len() != file.len as u64 {
                    return Ok(false);
                }
                if file.path.canonicalize()? != file.canonical {
                    return Ok(false);
                }
                file.policy.validate(&file.path)?;
                let mut bytes = Vec::new();
                fs::File::open(&file.path)?
                    .take(file.len as u64 + 1)
                    .read_to_end(&mut bytes)?;
                Ok(bytes.len() == file.len && sha256(&bytes) == file.hash)
            };
            match unchanged() {
                Ok(true) => {
                    if let Err(error) = fs::remove_file(&file.path)
                        && error.kind() != io::ErrorKind::NotFound
                    {
                        retained.push(file.path.display().to_string());
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                _ => retained.push(file.path.display().to_string()),
            }
        }
        for directory in self.directories.iter().rev() {
            let ordinary = fs::symlink_metadata(&directory.path)
                .is_ok_and(|metadata| metadata.is_dir() && !linked(&metadata))
                && directory
                    .path
                    .canonicalize()
                    .is_ok_and(|path| path == directory.canonical);
            if !ordinary {
                if directory.path.exists() {
                    retained.push(directory.path.display().to_string());
                }
                continue;
            }
            if let Err(error) = fs::remove_dir(&directory.path)
                && error.kind() != io::ErrorKind::NotFound
            {
                retained.push(directory.path.display().to_string());
            }
        }
        retained
    }
}
impl Drop for StatePreparation {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.cleanup();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    mod scratch {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/support/temp_workspace.rs"
        ));
    }
    #[test]
    fn failed_preparation_removes_only_new_files_and_empty_directories() {
        let guard = scratch::TempWorkspace::new("state-preparation");
        let policy = WritePolicy::battery(guard.path()).unwrap();
        let existing = guard.join("local/saves/keep.sram");
        policy
            .create_bytes(&existing, b"existing user bytes")
            .unwrap();
        let branch = guard.join("local/saves/state-owned");
        let mut transaction = StatePreparation::default();
        transaction.reserve_directory(&policy, &branch).unwrap();
        transaction
            .create(&policy, &branch.join("new.sram"), b"complete new bytes")
            .unwrap();
        let error = transaction
            .create(&policy, &existing, b"must not replace")
            .unwrap_err();
        let error = transaction.abort(error);
        assert!(!branch.exists());
        assert_eq!(fs::read(&existing).unwrap(), b"existing user bytes");
        assert!(!error.contains("retained"));
    }
    #[test]
    fn externally_changed_preparation_file_is_retained_and_reported() {
        let guard = scratch::TempWorkspace::new("state-preparation-changed");
        let policy = WritePolicy::battery(guard.path()).unwrap();
        let branch = guard.join("local/saves/state-owned");
        let path = branch.join("new.sram");
        let mut transaction = StatePreparation::default();
        transaction.reserve_directory(&policy, &branch).unwrap();
        transaction
            .create(&policy, &path, b"original staged bytes")
            .unwrap();
        fs::write(&path, b"external replacement").unwrap();
        let error = transaction.abort("injected later failure".into());
        assert!(error.contains("retained"));
        assert_eq!(fs::read(path).unwrap(), b"external replacement");
    }
    #[cfg(windows)]
    fn directory_link(link: &Path, target: &Path) {
        let output = std::process::Command::new("powershell.exe")
            .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command",
                "$ErrorActionPreference='Stop'; New-Item -ItemType Junction -Path $env:MSX_STATE_LINK -Target $env:MSX_STATE_TARGET | Out-Null"])
            .env("MSX_STATE_LINK", scratch::shell_path(link))
            .env("MSX_STATE_TARGET", scratch::shell_path(target))
            .output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    #[cfg(unix)]
    fn directory_link(link: &Path, target: &Path) {
        std::os::unix::fs::symlink(target, link).unwrap();
    }
    #[test]
    fn retargeted_branch_cannot_delete_identical_ordinary_save_bytes_during_rollback() {
        let guard = scratch::TempWorkspace::new("state-preparation-retarget");
        let policy = WritePolicy::battery(guard.path()).unwrap();
        let ordinary = guard.join("local/saves/current");
        let user_save = ordinary.join("cart.sram");
        policy.create_bytes(&user_save, b"same saved game").unwrap();
        let branch = guard.join("local/saves/state-owned");
        let parked = guard.join("local/saves/state-parked");
        let mut transaction = StatePreparation::default();
        transaction.reserve_directory(&policy, &branch).unwrap();
        transaction
            .create(&policy, &branch.join("cart.sram"), b"same saved game")
            .unwrap();
        assert!(branch.starts_with(guard.path()) && parked.starts_with(guard.path()));
        fs::rename(&branch, &parked).unwrap();
        directory_link(&branch, &ordinary);
        assert_eq!(
            branch.canonicalize().unwrap(),
            ordinary.canonicalize().unwrap()
        );
        assert_eq!(
            fs::read(branch.join("cart.sram")).unwrap(),
            b"same saved game"
        );
        let error = transaction.abort("injected later failure".into());
        let preserved = fs::read(&user_save);
        #[cfg(windows)]
        fs::remove_dir(&branch).unwrap();
        #[cfg(unix)]
        fs::remove_file(&branch).unwrap();
        assert_eq!(preserved.unwrap(), b"same saved game");
        assert!(error.contains("retained"));
        assert_eq!(
            fs::read(parked.join("cart.sram")).unwrap(),
            b"same saved game"
        );
    }
}
