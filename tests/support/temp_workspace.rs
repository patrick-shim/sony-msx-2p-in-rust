// Shared by integration/unit tests via a local module or include!. Production
// storage policies remain unchanged: tests supply an isolated temporary root.
use std::{
    fs, io,
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

static NEXT_TEMP_WORKSPACE: AtomicU64 = AtomicU64::new(0);
const OWNER_MARKER: &str = ".msx-test-owner";

#[derive(Debug)]
pub struct TempWorkspace {
    root: PathBuf,
    parent: PathBuf,
    owner: Vec<u8>,
    remove_empty_parent: bool,
}

#[allow(dead_code)]
impl TempWorkspace {
    pub fn new(prefix: &str) -> Self {
        Self::try_new(prefix).expect("create isolated OS-temp MSX test workspace")
    }
    pub fn try_new(prefix: &str) -> io::Result<Self> {
        Self::in_parent(prefix, std::env::temp_dir().canonicalize()?, false)
    }
    /// Real-binary tests retain the production workspace-only write boundary.
    /// Their unique child is removed, then artifacts/ only if it is empty.
    pub fn in_artifacts(workspace: &Path, prefix: &str) -> Self {
        let workspace = workspace.canonicalize().expect("canonical test project");
        let parent = workspace.join("artifacts");
        match fs::create_dir(&parent) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => panic!("create test artifacts parent: {error}"),
        }
        let parent = parent.canonicalize().expect("canonical artifacts parent");
        assert_eq!(
            parent.parent(),
            Some(workspace.as_path()),
            "artifacts must not resolve outside the project"
        );
        Self::in_parent(prefix, parent, true).expect("create guarded real-CLI scratch")
    }
    fn in_parent(prefix: &str, parent: PathBuf, remove_empty_parent: bool) -> io::Result<Self> {
        if prefix.is_empty()
            || prefix.len() > 64
            || !prefix
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "temporary workspace prefix must contain1..64ASCII letters/digits/dashes/underscores",
            ));
        }
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        for _ in 0..32 {
            let sequence = NEXT_TEMP_WORKSPACE.fetch_add(1, Ordering::Relaxed);
            let name = format!(
                "sony-msx-{prefix}-{}-{stamp}-{sequence}",
                std::process::id()
            );
            let root = parent.join(&name);
            match fs::create_dir(&root) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) if remove_empty_parent && error.kind() == io::ErrorKind::NotFound => {
                    // Another guard may have removed the empty artifacts parent
                    // between canonicalization and this create-new operation.
                    match fs::create_dir(&parent) {
                        Ok(()) => {}
                        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                        Err(error) => return Err(error),
                    }
                    if parent.canonicalize()? != parent {
                        return Err(io::Error::other("test artifacts parent changed identity"));
                    }
                    continue;
                }
                Err(error) => return Err(error),
            }
            let marker = root.join(OWNER_MARKER);
            let result = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&marker)
                .and_then(|mut file| file.write_all(name.as_bytes()));
            if let Err(error) = result {
                let _ = fs::remove_file(&marker);
                let _ = fs::remove_dir(&root);
                return Err(error);
            }
            return Ok(Self {
                root: root.canonicalize()?,
                parent,
                owner: name.into_bytes(),
                remove_empty_parent,
            });
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "cannot allocate unique temporary workspace",
        ))
    }
    pub fn path(&self) -> &Path {
        &self.root
    }
    pub fn join(&self, path: impl AsRef<Path>) -> PathBuf {
        self.root.join(path)
    }
    fn still_owned(&self) -> bool {
        if self.root.parent() != Some(self.parent.as_path()) {
            return false;
        }
        let Ok(metadata) = fs::symlink_metadata(&self.root) else {
            return false;
        };
        if !metadata.is_dir() || is_reparse(&metadata) {
            return false;
        }
        if self.root.canonicalize().ok().as_ref() != Some(&self.root) {
            return false;
        }
        let marker = self.root.join(OWNER_MARKER);
        let Ok(metadata) = fs::symlink_metadata(&marker) else {
            return false;
        };
        metadata.is_file()
            && !is_reparse(&metadata)
            && metadata.len() == self.owner.len() as u64
            && fs::read(marker).is_ok_and(|bytes| bytes == self.owner)
    }
}

#[cfg(windows)]
fn is_reparse(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes() & 0x400 != 0
}
#[cfg(not(windows))]
fn is_reparse(metadata: &fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        // Every recursive deletion is constrained to the exact canonical
        // create-new root plus its ownership token, never a caller's path.
        if !self.root.exists() {
            return;
        }
        if !self.still_owned() {
            eprintln!(
                "skipped test cleanup: ownership changed at {}",
                self.root.display()
            );
            return;
        }
        if let Err(error) = fs::remove_dir_all(&self.root) {
            eprintln!(
                "temporary test cleanup failed at {}: {error}",
                self.root.display()
            );
        } else if self.remove_empty_parent {
            // Never recurse into this shared directory. Parallel tests and real
            // user outputs make remove_dir fail harmlessly with NotEmpty.
            let _ = fs::remove_dir(&self.parent);
        }
    }
}

impl AsRef<Path> for TempWorkspace {
    fn as_ref(&self) -> &Path {
        self.path()
    }
}

/// Windows PowerShell's Junction cmdlet mis-encodes verbatim target paths.
/// Filesystem and cleanup guards keep their canonical spelling; only this
/// legacy-shell fixture argument uses ordinary absolute spelling.
#[allow(dead_code)]
pub fn shell_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        let mut result = PathBuf::new();
        for component in path.components() {
            match component {
                Component::Prefix(prefix) => match prefix.kind() {
                    Prefix::VerbatimDisk(drive) => result.push(format!("{}:", char::from(drive))),
                    Prefix::VerbatimUNC(server, share) => {
                        result.push("\\\\");
                        result.push(server);
                        result.push(share);
                    }
                    _ => result.push(component.as_os_str()),
                },
                _ => result.push(component.as_os_str()),
            }
        }
        result
    }
    #[cfg(not(windows))]
    path.to_path_buf()
}
impl std::ops::Deref for TempWorkspace {
    type Target = Path;
    fn deref(&self) -> &Self::Target {
        self.path()
    }
}
