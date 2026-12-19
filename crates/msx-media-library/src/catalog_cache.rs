//! Persistent saved listing metadata. Media and installed manifests are
//! separate. A fresh cache requires no network request; Refresh is explicit.
use crate::{
    CancellationToken, Catalog, CatalogEntry, CatalogSource, ErrorKind, LibraryError, Result,
};
use serde::{Deserialize, Serialize, de};
use std::{
    collections::BTreeSet,
    fmt,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub const CATALOG_CACHE_TTL: Duration = Duration::from_secs(7 * 24 * 60 * 60);
pub const CATALOG_CACHE_RELATIVE_PATH: &str = "local/catalogs/file-hunter-catalog.json";
const MAX_CACHE_BYTES: usize = 32 * 1024 * 1024;
const MAX_ENTRIES: usize = 6 * 25_000;
const SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CatalogLoadMode {
    UseCache,
    Refresh,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CatalogOrigin {
    Cache,
    Network,
    StaleCache,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CatalogSnapshot {
    pub catalog: Catalog,
    pub fetched_at_unix_secs: u64,
    pub origin: CatalogOrigin,
    pub warning: Option<String>,
}

/// Read a reusable listing, fetching only when missing, invalid, expired or
/// explicitly refreshed. Future-dated caches expire too, so clock corrections
/// cannot make a cache permanent. Times before the Unix epoch use zero.
///
/// Failed refreshes retain a valid old listing; cancellation always propagates.
/// A successful fetch remains usable if caching fails, with a warning. Atomic
/// publication is the commit point: cancellation is checked immediately before
/// it, never reported as an uncommitted cancellation afterward.
/// `fetch` is responsible for completing all six sources before returning;
/// individual sources may legitimately contain no entries.
pub fn load_catalog(
    workspace: &Path,
    mode: CatalogLoadMode,
    now: SystemTime,
    cancel: &CancellationToken,
    fetch: impl FnOnce() -> Result<Catalog>,
) -> Result<CatalogSnapshot> {
    cancel.check()?;
    let location = CacheLocation::new(workspace)?;
    let baseline = location.read(cancel);
    let cached = baseline
        .as_ref()
        .ok()
        .and_then(|bytes| bytes.as_deref())
        .map(|bytes| decode(bytes, cancel))
        .transpose();
    cancel.check()?;
    let now = now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    if mode == CatalogLoadMode::UseCache
        && let Ok(Some(snapshot)) = &cached
        && now
            .checked_sub(snapshot.fetched_at_unix_secs)
            .is_some_and(|age| age < CATALOG_CACHE_TTL.as_secs())
    {
        return Ok(snapshot.clone());
    }

    let fetched = fetch().and_then(|catalog| {
        cancel.check()?;
        let record = CacheRecord::from_catalog(&catalog, now, cancel)?;
        let catalog = record.catalog(cancel)?;
        Ok((record, catalog))
    });
    cancel.check()?;
    let (record, catalog) = match fetched {
        Ok(value) => value,
        Err(error) if error.is_cancelled() => return Err(error),
        Err(error) => {
            if let Ok(Some(mut snapshot)) = cached {
                snapshot.origin = CatalogOrigin::StaleCache;
                snapshot.warning = Some(format!(
                    "Could not refresh the catalog; using the saved listing: {error}"
                ));
                return Ok(snapshot);
            }
            return Err(error);
        }
    };
    let saved = match baseline {
        Ok(baseline) => encode(&record)
            .and_then(|bytes| location.save(&bytes, baseline.as_deref(), cancel, |_| Ok(()))),
        Err(error) => Err(error),
    };
    if let Err(error) = &saved
        && error.is_cancelled()
    {
        return Err(error.clone());
    }
    Ok(CatalogSnapshot {
        catalog,
        fetched_at_unix_secs: now,
        origin: CatalogOrigin::Network,
        warning: saved.err().map(|error| {
            format!("The catalog was loaded, but could not be cached for the next launch: {error}")
        }),
    })
}

// Stable identifiers are independent of enum discriminants and display labels.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
enum SourceId {
    #[serde(rename = "msx-rom")]
    MsxRom,
    #[serde(rename = "msx-disk")]
    MsxDisk,
    #[serde(rename = "msx2-rom")]
    Msx2Rom,
    #[serde(rename = "msx2-disk")]
    Msx2Disk,
    #[serde(rename = "msx2plus-rom")]
    Msx2PlusRom,
    #[serde(rename = "msx2plus-disk")]
    Msx2PlusDisk,
}
const SOURCES: [SourceId; 6] = [
    SourceId::MsxRom,
    SourceId::MsxDisk,
    SourceId::Msx2Rom,
    SourceId::Msx2Disk,
    SourceId::Msx2PlusRom,
    SourceId::Msx2PlusDisk,
];
impl SourceId {
    fn source(self) -> CatalogSource {
        use crate::{MachineGeneration as M, MediaKind as K};
        match self {
            Self::MsxRom => CatalogSource::new(M::Msx, K::Rom),
            Self::MsxDisk => CatalogSource::new(M::Msx, K::Disk),
            Self::Msx2Rom => CatalogSource::new(M::Msx2, K::Rom),
            Self::Msx2Disk => CatalogSource::new(M::Msx2, K::Disk),
            Self::Msx2PlusRom => CatalogSource::new(M::Msx2Plus, K::Rom),
            Self::Msx2PlusDisk => CatalogSource::new(M::Msx2Plus, K::Disk),
        }
    }
    fn from_source(source: CatalogSource) -> Result<Self> {
        SOURCES
            .into_iter()
            .find(|id| id.source() == source)
            .ok_or_else(|| invalid("Unknown catalog source"))
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CacheRecord {
    schema_version: u32,
    fetched_at_unix_secs: u64,
    sources: [SourceId; 6],
    #[serde(deserialize_with = "bounded_entries")]
    entries: Vec<CachedEntry>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CachedEntry {
    source: SourceId,
    filename: String,
    estimated_bytes: Option<u64>,
}
fn bounded_entries<'de, D: de::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Vec<CachedEntry>, D::Error> {
    struct Entries;
    impl<'de> de::Visitor<'de> for Entries {
        type Value = Vec<CachedEntry>;
        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a bounded catalog entry array")
        }
        fn visit_seq<A: de::SeqAccess<'de>>(
            self,
            mut sequence: A,
        ) -> std::result::Result<Self::Value, A::Error> {
            let mut entries = Vec::new();
            while let Some(entry) = sequence.next_element()? {
                if entries.len() == MAX_ENTRIES {
                    return Err(de::Error::custom("catalog entry count exceeds its limit"));
                }
                entries.push(entry);
            }
            Ok(entries)
        }
    }
    deserializer.deserialize_seq(Entries)
}
impl CacheRecord {
    fn from_catalog(catalog: &Catalog, timestamp: u64, cancel: &CancellationToken) -> Result<Self> {
        if catalog.entries.is_empty() || catalog.entries.len() > MAX_ENTRIES {
            return Err(invalid(
                "Catalog must contain between 1 and 150,000 entries",
            ));
        }
        let mut filename_bytes = 0usize;
        let mut entries = Vec::with_capacity(catalog.entries.len());
        for entry in &catalog.entries {
            cancel.check()?;
            crate::source::validate_filename(&entry.filename)?;
            filename_bytes += entry.filename.len();
            if filename_bytes > MAX_CACHE_BYTES {
                return Err(invalid("Catalog filenames exceed the cache size limit"));
            }
            entries.push(CachedEntry {
                source: SourceId::from_source(entry.source)?,
                filename: entry.filename.clone(),
                estimated_bytes: entry.estimated_bytes,
            });
        }
        Ok(Self {
            schema_version: SCHEMA_VERSION,
            fetched_at_unix_secs: timestamp,
            sources: SOURCES,
            entries,
        })
    }
    fn catalog(&self, cancel: &CancellationToken) -> Result<Catalog> {
        if self.schema_version != SCHEMA_VERSION
            || self.sources != SOURCES
            || self.entries.is_empty()
            || self.entries.len() > MAX_ENTRIES
        {
            return Err(invalid("Unsupported, incomplete or empty catalog cache"));
        }
        let mut seen = BTreeSet::new();
        let mut catalog = Catalog::default();
        for entry in &self.entries {
            cancel.check()?;
            if !seen.insert((entry.source, entry.filename.as_str())) {
                return Err(invalid("Duplicate catalog entry"));
            }
            let mut reconstructed =
                CatalogEntry::from_filename(entry.source.source(), &entry.filename)?;
            reconstructed.estimated_bytes = entry.estimated_bytes;
            catalog.entries.push(reconstructed);
        }
        Ok(catalog)
    }
}
fn decode(bytes: &[u8], cancel: &CancellationToken) -> Result<CatalogSnapshot> {
    if bytes.len() > MAX_CACHE_BYTES {
        return Err(invalid("Catalog cache exceeds 32 MiB"));
    }
    let record: CacheRecord = serde_json::from_slice(bytes)
        .map_err(|error| invalid(format!("Invalid catalog cache: {error}")))?;
    Ok(CatalogSnapshot {
        catalog: record.catalog(cancel)?,
        fetched_at_unix_secs: record.fetched_at_unix_secs,
        origin: CatalogOrigin::Cache,
        warning: None,
    })
}
fn encode(record: &CacheRecord) -> Result<Vec<u8>> {
    struct Bounded(Vec<u8>);
    impl Write for Bounded {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if bytes.len() > MAX_CACHE_BYTES - self.0.len() {
                return Err(std::io::Error::other("Catalog cache exceeds 32 MiB"));
            }
            self.0.extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut bytes = Bounded(Vec::new());
    serde_json::to_writer(&mut bytes, record)
        .map_err(|error| invalid(format!("Encode catalog cache: {error}")))?;
    Ok(bytes.0)
}
fn invalid(message: impl Into<String>) -> LibraryError {
    LibraryError::new(ErrorKind::InvalidSource, message)
}
fn io(context: &str, error: std::io::Error) -> LibraryError {
    LibraryError::io(context, error)
}
fn path_error(message: &str) -> LibraryError {
    LibraryError::new(ErrorKind::Io, message)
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

fn check_chain(path: &Path) -> Result<()> {
    if path.components().any(|component| matches!(component, Component::Normal(name) if name.to_string_lossy().eq_ignore_ascii_case("sony-msx-hbf1xv-codex"))) {
        return Err(path_error("The C++ reference is read only; catalog caching is forbidden there"));
    }
    for ancestor in path.ancestors() {
        match fs::symlink_metadata(ancestor) {
            Ok(metadata) if is_link(&metadata) => {
                return Err(path_error(
                    "Catalog cache paths must not contain symbolic links or junctions",
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(io("Inspect catalog cache path", error)),
        }
    }
    Ok(())
}

struct CacheLocation {
    root: PathBuf,
    parent: PathBuf,
    target: PathBuf,
}
impl CacheLocation {
    fn new(workspace: &Path) -> Result<Self> {
        let absolute = if workspace.is_absolute() {
            workspace.to_owned()
        } else {
            std::env::current_dir()
                .map_err(|error| io("Resolve workspace", error))?
                .join(workspace)
        };
        check_chain(&absolute)?;
        let root = absolute
            .canonicalize()
            .map_err(|error| io("Resolve catalog workspace", error))?;
        check_chain(&root)?;
        if !root.is_dir() {
            return Err(path_error("Catalog workspace is not a directory"));
        }
        let target = root.join(CATALOG_CACHE_RELATIVE_PATH);
        Ok(Self {
            parent: root.join("local/catalogs"),
            root,
            target,
        })
    }
    fn directories(&self, create: bool) -> Result<bool> {
        check_chain(&self.target)?;
        if self
            .root
            .canonicalize()
            .map_err(|error| io("Recheck catalog workspace", error))?
            != self.root
        {
            return Err(path_error("Catalog workspace changed identity"));
        }
        let mut parent = self.root.clone();
        for component in ["local", "catalogs"] {
            let path = parent.join(component);
            match fs::symlink_metadata(&path) {
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound && !create => {
                    return Ok(false);
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    check_chain(&path)?;
                    match fs::create_dir(&path) {
                        Ok(()) => {}
                        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                        Err(error) => return Err(io("Create catalog cache directory", error)),
                    }
                }
                Err(error) => return Err(io("Inspect catalog cache directory", error)),
            }
            check_chain(&path)?;
            let metadata = fs::symlink_metadata(&path)
                .map_err(|error| io("Recheck catalog cache directory", error))?;
            let canonical = path
                .canonicalize()
                .map_err(|error| io("Resolve catalog cache directory", error))?;
            let name_matches = canonical.file_name().is_some_and(|name| {
                #[cfg(windows)]
                {
                    name.to_str()
                        .is_some_and(|name| name.eq_ignore_ascii_case(component))
                }
                #[cfg(not(windows))]
                {
                    name == component
                }
            });
            if !metadata.is_dir() || canonical.parent() != Some(parent.as_path()) || !name_matches {
                return Err(path_error("Catalog cache directory changed identity"));
            }
            parent = canonical;
        }
        Ok(true)
    }
    fn read(&self, cancel: &CancellationToken) -> Result<Option<Vec<u8>>> {
        cancel.check()?;
        if !self.directories(false)? {
            return Ok(None);
        }
        let metadata = match fs::symlink_metadata(&self.target) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(io("Inspect catalog cache", error)),
        };
        if !metadata.is_file() || is_link(&metadata) || metadata.len() > MAX_CACHE_BYTES as u64 {
            return Err(path_error(
                "Catalog cache is linked, not a regular file, or exceeds 32 MiB",
            ));
        }
        let bytes = read_file(&self.target, MAX_CACHE_BYTES, cancel)?;
        self.directories(false)?;
        Ok(Some(bytes))
    }
    fn save(
        &self,
        bytes: &[u8],
        baseline: Option<&[u8]>,
        cancel: &CancellationToken,
        mut checkpoint: impl FnMut(SavePhase) -> Result<()>,
    ) -> Result<()> {
        cancel.check()?;
        self.directories(true)?;
        if self.read(cancel)?.as_deref() != baseline {
            return Err(path_error(
                "Catalog cache changed during refresh; replacement refused",
            ));
        }
        let mut stage = Stage::new(self, bytes)?;
        for chunk in bytes.chunks(32768) {
            cancel.check()?;
            stage
                .file
                .as_mut()
                .unwrap()
                .write_all(chunk)
                .map_err(|error| io("Write catalog cache stage", error))?;
        }
        checkpoint(SavePhase::Written)?;
        stage
            .file
            .as_mut()
            .unwrap()
            .sync_all()
            .map_err(|error| io("Synchronize catalog cache stage", error))?;
        drop(stage.file.take());
        checkpoint(SavePhase::Synchronized)?;
        cancel.check()?;
        if self.read(cancel)?.as_deref() != baseline {
            return Err(path_error(
                "Catalog cache changed before publication; replacement refused",
            ));
        }
        stage.verify(cancel)?;
        cancel.check()?;
        match baseline {
            None => fs::hard_link(&stage.path, &self.target)
                .map_err(|error| io("Publish new catalog cache", error))?,
            Some(_) => fs::rename(&stage.path, &self.target)
                .map_err(|error| io("Replace catalog cache", error))?,
        }
        Ok(())
    }
}
#[derive(Clone, Copy)]
enum SavePhase {
    Written,
    Synchronized,
}
fn read_file(path: &Path, maximum: usize, cancel: &CancellationToken) -> Result<Vec<u8>> {
    let mut file = File::open(path)
        .map_err(|error| io("Open catalog cache file", error))?
        .take(maximum as u64 + 1);
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 32768];
    loop {
        cancel.check()?;
        let count = file
            .read(&mut buffer)
            .map_err(|error| io("Read catalog cache file", error))?;
        if count == 0 {
            break;
        }
        bytes.extend_from_slice(&buffer[..count]);
        if bytes.len() > maximum {
            return Err(path_error("Catalog cache file exceeds its byte limit"));
        }
    }
    Ok(bytes)
}
struct Stage<'a> {
    location: &'a CacheLocation,
    path: PathBuf,
    expected: &'a [u8],
    file: Option<File>,
}
impl<'a> Stage<'a> {
    fn new(location: &'a CacheLocation, expected: &'a [u8]) -> Result<Self> {
        static NEXT_STAGE: AtomicU64 = AtomicU64::new(0);
        for _ in 0..32 {
            let path = location.parent.join(format!(
                ".file-hunter-cache-{}-{}.tmp",
                std::process::id(),
                NEXT_STAGE.fetch_add(1, Ordering::Relaxed)
            ));
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => {
                    return Ok(Self {
                        location,
                        path,
                        expected,
                        file: Some(file),
                    });
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(io("Create catalog cache stage", error)),
            }
        }
        Err(path_error(
            "Could not allocate a private catalog cache stage",
        ))
    }
    fn verify(&self, cancel: &CancellationToken) -> Result<()> {
        self.location.directories(false)?;
        check_chain(&self.path)?;
        let metadata = fs::symlink_metadata(&self.path)
            .map_err(|error| io("Recheck catalog cache stage", error))?;
        if !metadata.is_file()
            || metadata.len() != self.expected.len() as u64
            || read_file(&self.path, self.expected.len(), cancel)? != self.expected
        {
            return Err(path_error("Catalog cache stage changed before publication"));
        }
        Ok(())
    }
}
impl Drop for Stage<'_> {
    fn drop(&mut self) {
        drop(self.file.take());
        if self.location.directories(false).ok() != Some(true) {
            return;
        }
        let Ok(metadata) = fs::symlink_metadata(&self.path) else {
            return;
        };
        if !metadata.is_file() || is_link(&metadata) || metadata.len() > self.expected.len() as u64
        {
            return;
        }
        if read_file(&self.path, self.expected.len(), &CancellationToken::new())
            .is_ok_and(|actual| self.expected.starts_with(&actual))
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests;
