//! A complete release is staged beside its destination and published by one
//! directory rename. Existing files/nonempty directories are never replaced.
//! On platforms where rename replaces an empty directory, a concurrent empty
//! directory creator can lose that empty directory; no media is overwritten.
//! Cancellation stops before rename; after publication the commit is complete.
pub use crate::archive::{InstallContext, PreparedInstall, prepare_install};
use crate::archive::{
    MAX_EXPANDED_BYTES, MAX_MEDIA_FILES, MAX_RELEASE_DOWNLOADS, Manifest, hash_with_cancel,
    validate_media,
};
use crate::naming::validate_member;
use crate::{CancellationToken, ErrorKind, LibraryError, MachineGeneration, MediaKind, Result};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

pub const MANIFEST_FILENAME: &str = ".msx-media.json";
const OWNER_FILENAME: &str = ".msx-install-owner";
const MAX_MANIFEST_BYTES: usize = 1024 * 1024;
static NEXT_STAGE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug)]
pub struct InstalledSet {
    pub paths: Vec<PathBuf>,
    pub kind: MediaKind,
    pub generation: MachineGeneration,
    pub title: String,
    pub language: Option<String>,
    pub variant: Option<String>,
    pub source_urls: Vec<String>,
    pub directory: PathBuf,
    pub manifest: PathBuf,
    /// Exact sidecar identity retained when an installed set is selected.
    pub manifest_sha256: String,
    pub reused: bool,
}

#[derive(Clone, Debug, Default)]
pub struct InstalledScan {
    pub sets: Vec<InstalledSet>,
    pub warnings: Vec<String>,
}

fn error(message: impl Into<String>) -> LibraryError {
    LibraryError::new(ErrorKind::Io, message)
}
fn io(context: &str, source: std::io::Error) -> LibraryError {
    LibraryError::io(context, source)
}
#[cfg(windows)]
fn is_link(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes() & 0x400 != 0
}
#[cfg(not(windows))]
fn is_link(metadata: &fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}

fn checked_directory(path: &Path, expected_parent: Option<&Path>) -> Result<PathBuf> {
    let metadata = fs::symlink_metadata(path).map_err(|e| io("inspect library directory", e))?;
    if !metadata.is_dir() || is_link(&metadata) {
        return Err(error(format!(
            "Library directory must not be a link or special file: {}",
            path.display()
        )));
    }
    let canonical = path
        .canonicalize()
        .map_err(|e| io("resolve library directory", e))?;
    if expected_parent.is_some_and(|parent| canonical.parent() != Some(parent)) {
        return Err(error("Library directory resolves outside the project"));
    }
    Ok(canonical)
}

fn library_directory(root: &Path, kind: MediaKind, create: bool) -> Result<Option<PathBuf>> {
    let root = checked_directory(root, None)?;
    let path = root.join(match kind {
        MediaKind::Rom => "roms",
        MediaKind::Disk => "disks",
    });
    match fs::symlink_metadata(&path) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !create => return Ok(None),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => match fs::create_dir(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(io("create project media directory", e)),
        },
        Err(e) => return Err(io("inspect project media directory", e)),
    }
    checked_directory(&path, Some(&root)).map(Some)
}

fn read_regular(path: &Path, maximum: usize) -> Result<Vec<u8>> {
    read_regular_with_cancel(path, maximum, &CancellationToken::new())
}
fn read_regular_with_cancel(
    path: &Path,
    maximum: usize,
    cancel: &CancellationToken,
) -> Result<Vec<u8>> {
    cancel.check()?;
    let metadata = fs::symlink_metadata(path).map_err(|e| io("inspect installed media", e))?;
    if !metadata.is_file() || is_link(&metadata) || metadata.len() > maximum as u64 {
        return Err(error(format!(
            "Installed file is linked, special, or too large: {}",
            path.display()
        )));
    }
    let mut file = File::open(path)
        .map_err(|e| io("open installed media", e))?
        .take(maximum as u64 + 1);
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 32768];
    loop {
        cancel.check()?;
        let length = file
            .read(&mut chunk)
            .map_err(|e| io("read installed media", e))?;
        if length == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..length]);
    }
    if bytes.len() > maximum {
        return Err(error("Installed file grew beyond its bound"));
    }
    Ok(bytes)
}

fn manifest_kind(manifest: &Manifest) -> Result<(MediaKind, MachineGeneration)> {
    let kind = match manifest.kind.as_str() {
        "ROM" => MediaKind::Rom,
        "DSK" => MediaKind::Disk,
        _ => return Err(error("Unknown installed media kind")),
    };
    let generation = match manifest.generation.as_str() {
        "MSX" => MachineGeneration::Msx,
        "MSX2" => MachineGeneration::Msx2,
        "MSX2+" => MachineGeneration::Msx2Plus,
        _ => return Err(error("Unknown installed machine generation")),
    };
    Ok((kind, generation))
}

fn verify_set(
    directory: &Path,
    expected: Option<&[u8]>,
    cancel: &CancellationToken,
) -> Result<InstalledSet> {
    cancel.check()?;
    let parent = directory
        .parent()
        .ok_or_else(|| error("Installed release has no parent"))?;
    let directory = checked_directory(directory, Some(parent))?;
    let manifest_path = directory.join(MANIFEST_FILENAME);
    let bytes = read_regular_with_cancel(&manifest_path, MAX_MANIFEST_BYTES, cancel)?;
    if expected.is_some_and(|expected| expected != bytes) {
        return Err(error(
            "Existing release provenance differs; files were retained",
        ));
    }
    let manifest: Manifest = serde_json::from_slice(&bytes)
        .map_err(|e| error(format!("Invalid installed provenance: {e}")))?;
    let manifest_sha256 = hash_with_cancel(&bytes, cancel)?;
    if manifest.format != 1
        || manifest.media.is_empty()
        || manifest.media.len() > MAX_MEDIA_FILES
        || manifest.sources.is_empty()
        || manifest.sources.len() > MAX_RELEASE_DOWNLOADS
    {
        return Err(error("Installed provenance has invalid format or bounds"));
    }
    let (kind, generation) = manifest_kind(&manifest)?;
    let mut names = std::collections::HashSet::new();
    let mut total = 0usize;
    let mut paths = Vec::new();
    for entry in &manifest.media {
        cancel.check()?;
        validate_member(&entry.filename, false)?;
        if entry.filename.contains('/')
            || entry.archive >= manifest.sources.len()
            || !names.insert(entry.filename.to_lowercase())
            || entry.sha256.len() != 64
            || !entry.sha256.bytes().all(|c| c.is_ascii_hexdigit())
        {
            return Err(error(
                "Installed provenance contains an invalid media record",
            ));
        }
        let length = usize::try_from(entry.bytes)
            .map_err(|_| error("Installed length overflows this platform"))?;
        total = total
            .checked_add(length)
            .filter(|&n| n <= MAX_EXPANDED_BYTES)
            .ok_or_else(|| error("Installed release exceeds its memory bound"))?;
        let path = directory.join(&entry.filename);
        let data = read_regular_with_cancel(&path, length, cancel)?;
        if data.len() != length || hash_with_cancel(&data, cancel)? != entry.sha256 {
            return Err(error(format!(
                "Installed media changed: {}. No file was overwritten.",
                path.display()
            )));
        }
        validate_media(kind, &entry.filename, &data)?;
        paths.push(path);
    }
    Ok(InstalledSet {
        paths,
        kind,
        generation,
        title: manifest.title,
        language: manifest.language,
        variant: manifest.variant,
        source_urls: manifest
            .sources
            .iter()
            .map(|source| source.source_url.clone())
            .collect(),
        directory,
        manifest: manifest_path,
        manifest_sha256,
        reused: true,
    })
}

struct Stage {
    path: PathBuf,
    parent: PathBuf,
    token: Vec<u8>,
    manifest_proof: Option<Vec<u8>>,
    active: bool,
}
impl Stage {
    fn new(parent: &Path) -> Result<Self> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        for _ in 0..32 {
            let name = format!(
                ".msx-install-{}-{stamp}-{}",
                std::process::id(),
                NEXT_STAGE.fetch_add(1, Ordering::Relaxed)
            );
            let path = parent.join(&name);
            match fs::create_dir(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(io("create private media stage", e)),
            }
            let mut stage = Self {
                path,
                parent: parent.to_owned(),
                token: name.into_bytes(),
                manifest_proof: None,
                active: true,
            };
            let marker = stage.path.join(OWNER_FILENAME);
            let opened = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&marker);
            let mut file = match opened {
                Ok(file) => file,
                Err(e) => {
                    stage.active = false;
                    let _ = fs::remove_dir(&stage.path);
                    return Err(io("create media stage ownership marker", e));
                }
            };
            if let Err(e) = file.write_all(&stage.token) {
                drop(file);
                return Err(io("write media stage ownership marker", e));
            }
            return Ok(stage);
        }
        Err(error("Cannot allocate a private media stage"))
    }
    fn cleanup(&mut self) -> Result<()> {
        if !self.active {
            return Ok(());
        }
        if checked_directory(&self.parent, None)? != self.parent
            || checked_directory(&self.path, Some(&self.parent))? != self.path
        {
            return Err(error("Media stage identity changed; cleanup refused"));
        }
        let (proof_path, proof) = match &self.manifest_proof {
            Some(proof) => (self.path.join(MANIFEST_FILENAME), proof.as_slice()),
            None => (self.path.join(OWNER_FILENAME), self.token.as_slice()),
        };
        let actual = read_regular(&proof_path, proof.len())?;
        // A write failure can leave our ownership marker partially written.
        if actual != proof && !(self.manifest_proof.is_none() && proof.starts_with(&actual)) {
            return Err(error("Media stage ownership changed; cleanup refused"));
        }
        for entry in
            fs::read_dir(&self.path).map_err(|e| io("inspect private stage for cleanup", e))?
        {
            let entry = entry.map_err(|e| io("inspect private stage entry", e))?;
            let metadata = fs::symlink_metadata(entry.path())
                .map_err(|e| io("inspect private stage file", e))?;
            if !metadata.is_file() || is_link(&metadata) {
                return Err(error(
                    "Unexpected directory/link in private media stage; cleanup refused",
                ));
            }
        }
        fs::remove_dir_all(&self.path).map_err(|e| io("remove private media stage", e))?;
        self.active = false;
        Ok(())
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        if self.active
            && let Err(e) = self.cleanup()
        {
            eprintln!(
                "Private media stage retained at {}: {e}",
                self.path.display()
            );
        }
    }
}

fn write_staged(path: &Path, bytes: &[u8], cancel: &CancellationToken) -> Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| io("create staged media file", e))?;
    for chunk in bytes.chunks(32768) {
        cancel.check()?;
        file.write_all(chunk)
            .map_err(|e| io("write staged media", e))?;
    }
    file.sync_all().map_err(|e| io("sync staged media", e))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Checkpoint {
    MediaWritten,
    BeforePublish,
}

pub fn install_project(
    root: &Path,
    prepared: &PreparedInstall,
    cancel: &CancellationToken,
) -> Result<InstalledSet> {
    install_with(root, prepared, cancel, |_| Ok(()))
}

fn install_with(
    root: &Path,
    prepared: &PreparedInstall,
    cancel: &CancellationToken,
    mut checkpoint: impl FnMut(Checkpoint) -> Result<()>,
) -> Result<InstalledSet> {
    cancel.check()?;
    let parent = library_directory(root, prepared.context.kind, true)?
        .ok_or_else(|| error("Missing media output directory"))?;
    let destination = parent.join(&prepared.directory_name);
    if fs::symlink_metadata(&destination).is_ok() {
        return verify_set(&destination, Some(&prepared.manifest_bytes), cancel).map_err(|e| {
            if e.is_cancelled() {
                return e;
            }
            LibraryError::new(
                ErrorKind::AlreadyExists,
                format!("Release destination is occupied; no files changed: {e}"),
            )
        });
    }
    let mut stage = Stage::new(&parent)?;
    let result = (|| {
        for media in &prepared.media {
            write_staged(
                &stage.path.join(&media.record.filename),
                &media.bytes,
                cancel,
            )?;
            checkpoint(Checkpoint::MediaWritten)?;
        }
        write_staged(
            &stage.path.join(MANIFEST_FILENAME),
            &prepared.manifest_bytes,
            cancel,
        )?;
        // Switch cleanup proof before removing the temporary ownership marker.
        stage.manifest_proof = Some(prepared.manifest_bytes.clone());
        fs::remove_file(stage.path.join(OWNER_FILENAME))
            .map_err(|e| io("remove media stage marker", e))?;
        checkpoint(Checkpoint::BeforePublish)?;
        cancel.check()?;
        if checked_directory(&parent, None)? != parent {
            return Err(error("Media output directory changed identity"));
        }
        match fs::rename(&stage.path, &destination) {
            Ok(()) => {
                stage.active = false;
            }
            Err(e) => {
                if fs::symlink_metadata(&destination).is_ok() {
                    return verify_set(&destination, Some(&prepared.manifest_bytes), cancel).map_err(|failure| {
                        if failure.is_cancelled() { return failure }
                        LibraryError::new(ErrorKind::AlreadyExists, format!("A release destination appeared during installation; retained unchanged: {failure}"))
                    });
                }
                return Err(io("publish complete media release", e));
            }
        }
        Ok(InstalledSet {
            paths: prepared
                .media
                .iter()
                .map(|m| destination.join(&m.record.filename))
                .collect(),
            kind: prepared.context.kind,
            generation: prepared.context.generation,
            title: prepared.context.title.clone(),
            language: prepared.context.language.clone(),
            variant: prepared.context.variant.clone(),
            source_urls: prepared.source_urls.clone(),
            manifest: destination.join(MANIFEST_FILENAME),
            manifest_sha256: crate::archive::hash(&prepared.manifest_bytes),
            directory: destination,
            reused: false,
        })
    })();
    if stage.active
        && let Err(cleanup) = stage.cleanup()
    {
        return Err(error(format!(
            "{}; private stage cleanup failed at {}: {cleanup}",
            result
                .err()
                .map_or_else(|| "Existing release was verified".into(), |e| e.to_string()),
            stage.path.display()
        )));
    }
    result
}

/// Offline listing verifies manifests and exact media hashes. Unmanaged files
/// and directories are ignored; a broken managed release is reported, not
/// silently presented as a successful installation.
pub fn list_installed(root: &Path) -> Result<Vec<InstalledSet>> {
    let scan = scan_installed(root)?;
    if !scan.warnings.is_empty() {
        return Err(error(scan.warnings.join("\n")));
    }
    Ok(scan.sets)
}

/// Revalidate a cached selection on a host worker immediately before Play.
/// No writes occur. The caller must still let the session validate its own
/// reads: an external process can edit files after this function returns.
pub fn verify_installed(
    root: &Path,
    selected: &InstalledSet,
    cancel: &CancellationToken,
) -> Result<InstalledSet> {
    cancel.check()?;
    let invalid = || {
        LibraryError::new(
            ErrorKind::InvalidMedia,
            "The selected installed release changed or contains foreign paths. Refresh the local library before playing.",
        )
    };
    let parent = library_directory(root, selected.kind, false)?.ok_or_else(invalid)?;
    if selected.directory.parent() != Some(parent.as_path())
        || checked_directory(&selected.directory, Some(&parent))? != selected.directory
        || selected.manifest != selected.directory.join(MANIFEST_FILENAME)
    {
        return Err(invalid());
    }
    let mut verified = verify_set(&selected.directory, None, cancel)?;
    if verified.manifest_sha256 != selected.manifest_sha256
        || verified.kind != selected.kind
        || verified.generation != selected.generation
        || verified.title != selected.title
        || verified.language != selected.language
        || verified.variant != selected.variant
        || verified.source_urls != selected.source_urls
        || selected.paths.is_empty()
    {
        return Err(invalid());
    }
    let mut members = std::collections::HashSet::new();
    if selected
        .paths
        .iter()
        .any(|path| !verified.paths.contains(path) || !members.insert(path))
    {
        return Err(invalid());
    }
    if selected.kind == MediaKind::Disk {
        let start = verified
            .paths
            .iter()
            .position(|path| selected.paths.first() == Some(path))
            .ok_or_else(invalid)?;
        if selected.paths.len() != verified.paths.len()
            || selected.paths.iter().enumerate().any(|(index, path)| {
                *path != verified.paths[(start + index) % verified.paths.len()]
            })
        {
            return Err(invalid());
        }
    }
    verified.paths = selected.paths.clone();
    Ok(verified)
}

/// Retain verified releases when another managed directory was edited or is
/// incomplete. Warnings identify those directories without deleting anything.
pub fn scan_installed(root: &Path) -> Result<InstalledScan> {
    scan_installed_with_cancel(root, &CancellationToken::new())
}

pub fn scan_installed_with_cancel(
    root: &Path,
    cancel: &CancellationToken,
) -> Result<InstalledScan> {
    cancel.check()?;
    let mut scan = InstalledScan::default();
    for kind in [MediaKind::Rom, MediaKind::Disk] {
        let Some(parent) = library_directory(root, kind, false)? else {
            continue;
        };
        for entry in fs::read_dir(&parent).map_err(|e| io("list installed media", e))? {
            cancel.check()?;
            let entry = entry.map_err(|e| io("read installed media entry", e))?;
            let metadata = fs::symlink_metadata(entry.path())
                .map_err(|e| io("inspect installed release", e))?;
            if !metadata.is_dir()
                || is_link(&metadata)
                || entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".msx-install-")
            {
                continue;
            }
            if !entry
                .path()
                .join(MANIFEST_FILENAME)
                .try_exists()
                .map_err(|e| io("inspect release provenance", e))?
            {
                continue;
            }
            if scan.sets.len() == 1024 {
                return Err(error("Installed release listing exceeds 1024 sets"));
            }
            match verify_set(&entry.path(), None, cancel) {
                Ok(set) if set.kind == kind => scan.sets.push(set),
                Ok(_) => scan.warnings.push(format!(
                    "{}: installed release is under the wrong media directory",
                    entry.path().display()
                )),
                Err(failure) if failure.is_cancelled() => return Err(failure),
                Err(failure) => scan
                    .warnings
                    .push(format!("{}: {failure}", entry.path().display())),
            }
        }
    }
    scan.sets.sort_by(|a, b| {
        crate::naming::natural_cmp(&a.title, &b.title).then_with(|| a.directory.cmp(&b.directory))
    });
    Ok(scan)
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
    fn prepared() -> PreparedInstall {
        prepare_install(
            InstallContext {
                title: "Stage safety".into(),
                generation: MachineGeneration::Msx2,
                kind: MediaKind::Disk,
                language: Some("English".into()),
                variant: Some("v1.2".into()),
            },
            &[crate::DownloadedArchive {
                filename: "disk1.dsk".into(),
                source_url: "https://example.invalid/disk1.dsk".into(),
                bytes: vec![0; 737280],
            }],
            &CancellationToken::new(),
        )
        .unwrap()
    }
    fn no_stage(root: &Path) {
        let directory = root.join("disks");
        assert!(!fs::read_dir(directory).unwrap().any(|e| {
            e.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".msx-install-")
        }));
    }
    #[test]
    fn a_write_failure_rolls_back_the_private_set_without_touching_existing_files() {
        let scratch = scratch::TempWorkspace::new("library-stage-failure");
        fs::create_dir(scratch.join("disks")).unwrap();
        fs::write(scratch.join("disks/user-save.dsk"), b"keep").unwrap();
        let failed = install_with(
            scratch.path(),
            &prepared(),
            &CancellationToken::new(),
            |point| {
                if point == Checkpoint::MediaWritten {
                    Err(error("injected sync failure"))
                } else {
                    Ok(())
                }
            },
        );
        assert_eq!(failed.unwrap_err().kind, ErrorKind::Io);
        assert_eq!(
            fs::read(scratch.join("disks/user-save.dsk")).unwrap(),
            b"keep"
        );
        no_stage(scratch.path());
        assert_eq!(fs::read_dir(scratch.join("disks")).unwrap().count(), 1);
    }
    #[test]
    fn cancellation_after_staging_cannot_leave_a_partial_release() {
        let scratch = scratch::TempWorkspace::new("library-stage-cancel");
        let cancel = CancellationToken::new();
        let result = install_with(scratch.path(), &prepared(), &cancel, |point| {
            if point == Checkpoint::BeforePublish {
                cancel.cancel();
            }
            Ok(())
        });
        assert!(result.unwrap_err().is_cancelled());
        no_stage(scratch.path());
        assert_eq!(fs::read_dir(scratch.join("disks")).unwrap().count(), 0);
    }
    #[test]
    fn a_competing_nonempty_destination_is_preserved_and_stage_is_removed() {
        let scratch = scratch::TempWorkspace::new("library-stage-race");
        let prepared = prepared();
        let destination = scratch.join("disks").join(&prepared.directory_name);
        let result = install_with(
            scratch.path(),
            &prepared,
            &CancellationToken::new(),
            |point| {
                if point == Checkpoint::BeforePublish {
                    fs::create_dir(&destination).unwrap();
                    fs::write(destination.join("user-save.dsk"), b"keep").unwrap();
                }
                Ok(())
            },
        );
        assert_eq!(result.unwrap_err().kind, ErrorKind::AlreadyExists);
        assert_eq!(
            fs::read(destination.join("user-save.dsk")).unwrap(),
            b"keep"
        );
        no_stage(scratch.path());
    }
}
