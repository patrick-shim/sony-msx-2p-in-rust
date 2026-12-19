//! Host disk-image and battery-save persistence. Hardware has no filesystem I/O.
//! Disk writes use artifacts/ or local/disks/; battery saves use artifacts/ or
//! local/saves/. Writes use new sibling
//! staging files, and replace directory entries rather than writing through a
//! possible hard link. Existing data is compared before replacement.
#![forbid(unsafe_code)]

mod persistent;
pub use persistent::{PersistentFile, PersistentFormat};

use msx_disk_image::DiskImage;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

#[derive(Debug)]
struct OperationError {
    operation: &'static str,
    path: PathBuf,
    source: io::Error,
}
impl std::fmt::Display for OperationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} {}: {}",
            self.operation,
            self.path.display(),
            self.source
        )
    }
}
impl std::error::Error for OperationError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}
fn operation_error(operation: &'static str, path: &Path, source: io::Error) -> io::Error {
    io::Error::new(
        source.kind(),
        OperationError {
            operation,
            path: path.to_owned(),
            source,
        },
    )
}

fn comparable(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => match prefix.kind() {
                std::path::Prefix::Disk(drive) | std::path::Prefix::VerbatimDisk(drive) => {
                    result.push(format!("{}:", char::from(drive).to_ascii_uppercase()))
                }
                std::path::Prefix::VerbatimUNC(server, share) => {
                    result.push("\\\\");
                    result.push(server);
                    result.push(share);
                }
                _ => result.push(component.as_os_str()),
            },
            other => result.push(other.as_os_str()),
        }
    }
    result
}
fn normalize(path: &Path) -> io::Result<PathBuf> {
    let mut result = PathBuf::new();
    for component in comparable(path).components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !result.pop() {
                    return Err(io::Error::other("disk path escapes its root"));
                }
            }
            Component::Normal(name) => {
                if name.to_string_lossy().contains(':') {
                    return Err(io::Error::other(
                        "alternate data streams are not disk-image paths",
                    ));
                }
                result.push(name);
            }
            other => result.push(other.as_os_str()),
        }
    }
    Ok(result)
}

#[derive(Debug, Clone)]
pub struct WritePolicy {
    workspace: PathBuf,
    family: WriteFamily,
    #[cfg(test)]
    creation_failure: Option<CreationFailure>,
}
#[cfg(test)]
#[derive(Debug, Clone, Copy)]
enum CreationFailure {
    Write,
    Sync,
}
#[derive(Debug, Clone, Copy)]
enum WriteFamily {
    Disk,
    Battery,
    Settings,
    Bootstrap,
    States,
}
impl WritePolicy {
    pub fn new(workspace: &Path) -> io::Result<Self> {
        Ok(Self {
            workspace: comparable(&workspace.canonicalize()?),
            family: WriteFamily::Disk,
            #[cfg(test)]
            creation_failure: None,
        })
    }
    /// Separate battery-save confinement; this does not expand disk policy.
    pub fn battery(workspace: &Path) -> io::Result<Self> {
        Ok(Self {
            workspace: comparable(&workspace.canonicalize()?),
            family: WriteFamily::Battery,
            #[cfg(test)]
            creation_failure: None,
        })
    }
    /// Desktop settings have their own roots; disk and battery policies retain
    /// their original confinement and do not gain settings-directory access.
    pub fn settings(workspace: &Path) -> io::Result<Self> {
        Ok(Self {
            workspace: comparable(&workspace.canonicalize()?),
            family: WriteFamily::Settings,
            #[cfg(test)]
            creation_failure: None,
        })
    }
    /// Versioned whole-machine snapshots have their own output roots. This
    /// never grants writes to ROMs, ordinary battery bindings, or source disks.
    pub fn states(workspace: &Path) -> io::Result<Self> {
        Ok(Self {
            workspace: comparable(&workspace.canonicalize()?),
            family: WriteFamily::States,
            #[cfg(test)]
            creation_failure: None,
        })
    }
    /// First-run immutable assets have a separate scope. This grants neither
    /// disk-image, settings, nor battery-save writes. Callers still select an
    /// explicit asset allowlist and use atomic create-no-replace publication.
    pub fn bootstrap(workspace: &Path) -> io::Result<Self> {
        Ok(Self {
            workspace: comparable(&workspace.canonicalize()?),
            family: WriteFamily::Bootstrap,
            #[cfg(test)]
            creation_failure: None,
        })
    }
    fn bootstrap_roots(&self) -> [PathBuf; 3] {
        ["local/bios", "roms/fmpac", "local/catalogs"].map(|path| self.workspace.join(path))
    }
    fn allowed(&self, path: &Path) -> bool {
        if matches!(self.family, WriteFamily::Bootstrap) {
            return self
                .bootstrap_roots()
                .iter()
                .any(|root| path.starts_with(root) && path != root);
        }
        [
            self.workspace.join("artifacts"),
            self.workspace.join(match self.family {
                WriteFamily::Disk => "local/disks",
                WriteFamily::Battery => "local/saves",
                WriteFamily::Settings => "local/settings",
                WriteFamily::States => "local/states",
                WriteFamily::Bootstrap => unreachable!(),
            }),
        ]
        .iter()
        .any(|root| path.starts_with(root) && path != *root)
    }
    /// Pure preflight. No directories or files are created by validation.
    pub fn validate(&self, requested: &Path) -> io::Result<PathBuf> {
        let path = normalize(&if requested.is_absolute() {
            requested.to_owned()
        } else {
            self.workspace.join(requested)
        })?;
        if !self.allowed(&path) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                match self.family {
                    WriteFamily::Battery => {
                        "battery writes must stay under workspace artifacts/ or local/saves/"
                    }
                    WriteFamily::Disk => {
                        "disk writes must stay under workspace artifacts/ or local/disks/"
                    }
                    WriteFamily::Settings => {
                        "settings writes must stay under workspace artifacts/ or local/settings/"
                    }
                    WriteFamily::States => {
                        "state writes must stay under workspace artifacts/ or local/states/"
                    }
                    WriteFamily::Bootstrap => {
                        "bootstrap writes must stay under local/bios/, roms/fmpac/ or local/catalogs/"
                    }
                },
            ));
        }
        if fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "refusing a linked disk-image destination",
            ));
        }
        let mut ancestor = path
            .parent()
            .ok_or_else(|| io::Error::other("disk has no parent directory"))?;
        while !ancestor.exists() {
            ancestor = ancestor
                .parent()
                .ok_or_else(|| io::Error::other("disk has no existing ancestor"))?;
        }
        let canonical = comparable(&ancestor.canonicalize()?);
        let permitted_asset_ancestor = matches!(self.family, WriteFamily::Bootstrap)
            && self
                .bootstrap_roots()
                .iter()
                .any(|root| root.starts_with(&canonical));
        if !canonical.starts_with(&self.workspace)
            || (ancestor != self.workspace
                && !self.allowed(&canonical.join(".policy-probe"))
                && !permitted_asset_ancestor)
        {
            // A not-yet-created local/disks/ may have workspace/local as its
            // existing ancestor. It is safe when it resolves exactly in place.
            if canonical != ancestor || !canonical.starts_with(&self.workspace) {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "disk output parent resolves outside the permitted workspace",
                ));
            }
        }
        Ok(path)
    }
    /// Publish a complete synchronized disk without overwriting an existing
    /// entry. Requires same-directory hard-link support, as battery/settings
    /// creation does; unsupported filesystems leave no destination file.
    pub fn create_image(&self, path: &Path, image: &DiskImage) -> io::Result<()> {
        self.create_bytes(path, image.bytes())
    }
    /// New outputs share the same complete-file publication guarantee as
    /// disks, batteries and preferences. No caller exposes a partial target.
    pub fn create_bytes(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.create_atomic_bytes(path, bytes)
    }
    /// Publish a fully synchronized new file without overwriting a concurrent
    /// creator. A same-directory hard link installs the staged inode atomically;
    /// unsupported filesystems report an error before creating the destination.
    pub fn create_atomic_bytes(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.create_staged_file(path, |file| {
            #[cfg(test)]
            if matches!(self.creation_failure, Some(CreationFailure::Write)) {
                file.write_all(&bytes[..bytes.len().min(1234)])?;
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "injected partial write failure",
                ));
            }
            file.write_all(bytes)?;
            #[cfg(test)]
            if matches!(self.creation_failure, Some(CreationFailure::Sync)) {
                return Err(io::Error::other("injected synchronization failure"));
            }
            file.sync_all()
        })
    }
    /// Prepare a private sibling before publication. Keeping preparation behind
    /// this boundary also permits deterministic write/sync error tests without
    /// changing global I/O behavior or touching the final destination.
    fn create_staged_file(
        &self,
        path: &Path,
        prepare: impl FnOnce(&mut File) -> io::Result<()>,
    ) -> io::Result<()> {
        let path = self
            .validate(path)
            .map_err(|error| operation_error("validate new output", path, error))?;
        let parent = path
            .parent()
            .ok_or_else(|| io::Error::other("save has no parent"))?;
        fs::create_dir_all(parent)
            .map_err(|error| operation_error("create new output directory", parent, error))?;
        self.validate(&path)
            .map_err(|error| operation_error("revalidate new output", &path, error))?;
        let (temporary, mut file) = staging_file(parent)
            .map_err(|error| operation_error("create new staging file in", parent, error))?;
        let result = (|| {
            prepare(&mut file).map_err(|error| {
                operation_error("write/synchronize new staging file", &temporary, error)
            })?;
            drop(file);
            self.validate(&path)
                .map_err(|error| operation_error("revalidate new output", &path, error))?;
            fs::hard_link(&temporary, &path)
                .map_err(|error| operation_error("publish new output", &path, error))
        })();
        // Both successful publication and failure leave no staging entry.
        let _ = fs::remove_file(&temporary);
        result
    }
    /// Optimistic conflict detection and atomic directory-entry replacement.
    /// An error preserves the original target and leaves caller state dirty.
    pub fn replace_if_unchanged(
        &self,
        path: &Path,
        expected: &[u8],
        bytes: &[u8],
    ) -> io::Result<()> {
        let path = self
            .validate(path)
            .map_err(|error| operation_error("validate replacement target", path, error))?;
        if read_bounded(&path, expected.len().saturating_add(1))
            .map_err(|error| operation_error("read target before replacement", &path, error))?
            != expected
        {
            return Err(io::Error::other(
                "disk image changed outside this session; write-back refused",
            ));
        }
        let parent = path
            .parent()
            .ok_or_else(|| io::Error::other("disk has no parent"))?;
        let (temporary, mut file) = staging_file(parent).map_err(|error| {
            operation_error("create replacement staging file in", parent, error)
        })?;
        let result = (|| {
            file.write_all(bytes).map_err(|error| {
                operation_error("write replacement staging file", &temporary, error)
            })?;
            file.sync_all().map_err(|error| {
                operation_error("synchronize replacement staging file", &temporary, error)
            })?;
            drop(file);
            self.validate(&path)
                .map_err(|error| operation_error("revalidate replacement target", &path, error))?;
            if read_bounded(&path, expected.len().saturating_add(1)).map_err(|error| {
                operation_error("reread target before publication", &path, error)
            })? != expected
            {
                return Err(io::Error::other(
                    "disk image changed during write-back; replacement refused",
                ));
            }
            fs::rename(&temporary, &path)
                .map_err(|error| operation_error("atomically replace target", &path, error))
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }
}
fn read_bounded(path: &Path, maximum: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(maximum as u64)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn staging_file(parent: &Path) -> io::Result<(PathBuf, File)> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    for _ in 0..32 {
        let path = parent.join(format!(
            ".msx-disk-{}-{}.tmp",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "cannot allocate a new disk staging file",
    ))
}

/// Bind an opened or not-yet-created store to its resolved pathname, rather
/// than its inode (which ordinary atomic replacement intentionally changes).
struct PathBinding {
    target: PathBuf,
}
impl PathBinding {
    fn new(path: &Path) -> io::Result<Self> {
        Ok(Self {
            target: Self::resolve(path)?,
        })
    }
    fn resolve(path: &Path) -> io::Result<PathBuf> {
        let mut ancestor = path;
        let mut missing = Vec::new();
        loop {
            match ancestor.canonicalize() {
                Ok(canonical) => {
                    let mut target = comparable(&canonical);
                    for name in missing.into_iter().rev() {
                        target.push(name);
                    }
                    return Ok(target);
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    let name = ancestor
                        .file_name()
                        .ok_or_else(|| io::Error::other("media path has no existing ancestor"))?;
                    missing.push(name);
                    ancestor = ancestor
                        .parent()
                        .ok_or_else(|| io::Error::other("media path has no parent"))?;
                }
                Err(error) => return Err(error),
            }
        }
    }
    fn target(&self) -> &Path {
        &self.target
    }
    fn verify(&self, requested: &Path) -> io::Result<&Path> {
        if Self::resolve(requested)? != self.target {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "media path now resolves to a different target; save refused",
            ));
        }
        Ok(&self.target)
    }
}

pub struct DiskFile {
    path: PathBuf,
    binding: PathBinding,
    writable: bool,
    baseline: Vec<u8>,
    policy: WritePolicy,
}
impl DiskFile {
    pub fn open(
        path: &Path,
        writable: bool,
        policy: &WritePolicy,
    ) -> io::Result<(Self, DiskImage)> {
        let path = if writable {
            policy.validate(path)?
        } else if path.is_absolute() {
            path.to_owned()
        } else {
            policy.workspace.join(path)
        };
        let binding = PathBinding::new(&path)?;
        let length = fs::metadata(binding.target())?.len();
        if length == 0 || length > 16 * 1024 * 1024 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "disk image must be a bounded raw 360/720 KiB DSK or MFM DMK image",
            ));
        }
        let bytes = read_bounded(binding.target(), 16 * 1024 * 1024 + 1)?;
        binding.verify(&path)?;
        if bytes.len() as u64 != length {
            return Err(io::Error::other("disk image size changed while opening"));
        }
        let image = if path
            .extension()
            .is_some_and(|value| value.eq_ignore_ascii_case("dmk"))
        {
            DiskImage::from_dmk(bytes.clone())
        } else {
            DiskImage::from_bytes(bytes.clone())
        }
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        Ok((
            Self {
                path,
                binding,
                writable,
                baseline: bytes,
                policy: policy.clone(),
            },
            image,
        ))
    }
    pub fn writable(&self) -> bool {
        self.writable
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn flush(&mut self, image: &mut DiskImage) -> io::Result<bool> {
        if !image.is_dirty() {
            return Ok(false);
        }
        if !self.writable {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "disk is mounted read-only",
            ));
        }
        let target = self.binding.verify(&self.path)?;
        self.policy
            .replace_if_unchanged(target, &self.baseline, image.bytes())?;
        self.baseline = image.bytes().to_vec();
        image.mark_clean();
        Ok(true)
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
    use scratch::TempWorkspace;
    fn fixture() -> (TempWorkspace, WritePolicy, PathBuf) {
        let workspace = TempWorkspace::new("storage");
        let policy = WritePolicy::new(workspace.path()).unwrap();
        (workspace, policy, PathBuf::from("artifacts/disk.dsk"))
    }
    #[test]
    fn disk_output_policy_rejects_reference_and_parent_escape_before_writes() {
        let (_scratch, policy, _) = fixture();
        for path in [
            "../disk.dsk",
            "Cargo.toml",
            "local/bios/f1xvbios.rom",
            "D:/Desktop/sony-msx-hbf1xv-codex/disks/msxdos23.dsk",
            "artifacts/../README.md",
        ] {
            assert!(policy.validate(Path::new(path)).is_err(), "{path}");
        }
        assert!(policy.validate(Path::new("local/disks/new.dsk")).is_ok());
        assert!(policy.validate(Path::new("artifacts/new.dsk")).is_ok());
    }
    #[test]
    fn failed_new_disk_write_or_sync_removes_only_staging_and_same_name_retry_succeeds() {
        let (_scratch, policy, old_path) = fixture();
        policy
            .create_image(&old_path, &DiskImage::formatted_720k())
            .unwrap();
        let (mut old_file, mut mounted) = DiskFile::open(&old_path, true, &policy).unwrap();
        mounted.write_sector(0, 0, 2, &[0x5a; 512]).unwrap();
        old_file.flush(&mut mounted).unwrap();
        let saved = mounted.bytes().to_vec();
        let image = DiskImage::formatted_720k();
        for sync_failure in [false, true] {
            let requested = old_path.with_file_name(if sync_failure {
                "sync.dsk"
            } else {
                "write.dsk"
            });
            let target = policy.validate(&requested).unwrap();
            let mut failing_policy = policy.clone();
            failing_policy.creation_failure = Some(if sync_failure {
                CreationFailure::Sync
            } else {
                CreationFailure::Write
            });
            // Exercise the public disk-creation route, not just its staging
            // helper. Bypassing atomic creation must fail this regression too.
            let failure = failing_policy.create_image(&requested, &image).unwrap_err();
            let context = failure
                .get_ref()
                .unwrap()
                .downcast_ref::<OperationError>()
                .unwrap();
            assert_eq!(context.source.kind(), failure.kind());
            assert_eq!(
                failure.kind(),
                if sync_failure {
                    io::ErrorKind::Other
                } else {
                    io::ErrorKind::WriteZero
                }
            );
            assert!(
                !target.exists(),
                "a failed stage must not reserve the destination"
            );
            assert!(!mounted.is_dirty());
            assert_eq!(mounted.bytes(), saved);
            assert_eq!(fs::read(old_file.path()).unwrap(), saved);
            assert!(
                fs::read_dir(target.parent().unwrap())
                    .unwrap()
                    .all(|entry| {
                        !entry
                            .unwrap()
                            .file_name()
                            .to_string_lossy()
                            .starts_with(".msx-disk-")
                    }),
                "failed preparation must leave no staging files"
            );

            policy.create_image(&requested, &image).unwrap();
            assert_eq!(fs::read(&target).unwrap(), image.bytes());
            assert_eq!(
                policy.create_image(&requested, &image).unwrap_err().kind(),
                io::ErrorKind::AlreadyExists
            );
            assert_eq!(fs::read(&target).unwrap(), image.bytes());
        }
    }
    #[test]
    fn a_destination_created_during_preparation_is_neither_overwritten_nor_deleted() {
        let (_scratch, policy, requested) = fixture();
        let target = policy.validate(&requested).unwrap();
        let error = policy
            .create_staged_file(&requested, |file| {
                file.write_all(b"our staged bytes")?;
                file.sync_all()?;
                OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&target)?
                    .write_all(b"another creator's bytes")
            })
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&target).unwrap(), b"another creator's bytes");
        assert_eq!(fs::read_dir(target.parent().unwrap()).unwrap().count(), 1);
    }
    #[test]
    fn create_never_overwrites_and_atomic_replace_checks_external_changes() {
        let (_scratch, policy, path) = fixture();
        policy.create_bytes(&path, b"old").unwrap();
        assert!(policy.create_bytes(&path, b"other").is_err());
        assert!(
            policy
                .replace_if_unchanged(&path, b"wrong", b"new")
                .is_err()
        );
        let absolute = policy.validate(&path).unwrap();
        assert_eq!(fs::read(&absolute).unwrap(), b"old");
        policy.replace_if_unchanged(&path, b"old", b"new").unwrap();
        assert_eq!(fs::read(&absolute).unwrap(), b"new");
    }
    #[test]
    fn atomic_replacement_does_not_modify_an_existing_hard_link_target() {
        let (_scratch, policy, path) = fixture();
        policy.create_bytes(&path, b"source").unwrap();
        let original = policy.validate(&path).unwrap();
        let alias = original.with_file_name("alias.dsk");
        fs::hard_link(&original, &alias).unwrap();
        policy
            .replace_if_unchanged(&alias, b"source", b"changed")
            .unwrap();
        assert_eq!(fs::read(original).unwrap(), b"source");
        assert_eq!(fs::read(alias).unwrap(), b"changed");
    }
    #[test]
    fn flush_acknowledges_dirty_state_only_after_the_complete_image_is_saved() {
        let (_scratch, policy, path) = fixture();
        policy
            .create_image(&path, &DiskImage::formatted_720k())
            .unwrap();
        let (mut file, mut image) = DiskFile::open(&path, true, &policy).unwrap();
        assert!(!image.is_dirty());
        assert!(!file.flush(&mut image).unwrap());
        image.write_sector(0, 0, 2, &[0x5a; 512]).unwrap();
        assert!(image.is_dirty());
        assert!(file.flush(&mut image).unwrap());
        assert!(!image.is_dirty());
        let (_, reopened) = DiskFile::open(&path, false, &policy).unwrap();
        assert_eq!(reopened.read_sector(0, 0, 2).unwrap(), &[0x5a; 512]);
    }
    #[test]
    fn save_conflicts_and_read_only_mounts_leave_memory_dirty_and_files_untouched() {
        let (_scratch, policy, path) = fixture();
        policy
            .create_image(&path, &DiskImage::formatted_720k())
            .unwrap();
        let (mut file, mut image) = DiskFile::open(&path, true, &policy).unwrap();
        let original = image.bytes().to_vec();
        image.write_sector(0, 0, 2, &[1; 512]).unwrap();
        let mut external = original.clone();
        external[1024] = 0x7e;
        policy
            .replace_if_unchanged(&path, &original, &external)
            .unwrap();
        assert!(file.flush(&mut image).is_err());
        assert!(image.is_dirty());
        assert_eq!(fs::read(policy.validate(&path).unwrap()).unwrap(), external);
        let (mut read_only, mut image) = DiskFile::open(&path, false, &policy).unwrap();
        image.write_sector(0, 0, 2, &[2; 512]).unwrap();
        assert!(read_only.flush(&mut image).is_err());
        assert!(image.is_dirty());
    }
}
