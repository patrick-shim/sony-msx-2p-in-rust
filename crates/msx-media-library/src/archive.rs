//! Bounded in-memory extraction. ZIP paths are never filesystem destinations.
use crate::naming::{media_filename, natural_cmp, slug, validate_member};
use crate::{
    CancellationToken, DownloadedArchive, ErrorKind, LibraryError, MachineGeneration, MediaKind,
    Result,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    io::{Cursor, Read},
};

pub const MAX_ARCHIVE_ENTRIES: usize = 256;
pub const MAX_MEDIA_FILES: usize = 64;
pub const MAX_RELEASE_DOWNLOADS: usize = 64;
pub const MAX_EXPANDED_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_DOWNLOAD_BYTES: usize = 32 * 1024 * 1024;
const MAX_MEMBER_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct InstallContext {
    pub generation: MachineGeneration,
    pub kind: MediaKind,
    pub title: String,
    pub language: Option<String>,
    pub variant: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct SourceRecord {
    pub filename: String,
    pub source_url: String,
    pub sha256: String,
    pub bytes: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct MediaRecord {
    pub archive: usize,
    pub original_member: String,
    pub filename: String,
    pub sha256: String,
    pub bytes: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Manifest {
    pub format: u32,
    pub title: String,
    pub generation: String,
    pub kind: String,
    pub language: Option<String>,
    pub variant: Option<String>,
    pub sources: Vec<SourceRecord>,
    pub media: Vec<MediaRecord>,
}
pub(crate) struct PreparedMedia {
    pub record: MediaRecord,
    pub bytes: Vec<u8>,
}
pub struct PreparedInstall {
    pub(crate) context: InstallContext,
    pub(crate) manifest_bytes: Vec<u8>,
    pub(crate) directory_name: String,
    pub(crate) source_urls: Vec<String>,
    pub(crate) media: Vec<PreparedMedia>,
}
impl PreparedInstall {
    pub fn media_count(&self) -> usize {
        self.media.len()
    }
    pub fn total_bytes(&self) -> usize {
        self.media.iter().map(|m| m.bytes.len()).sum()
    }
    pub fn title(&self) -> &str {
        &self.context.title
    }
    pub fn filenames(&self) -> impl Iterator<Item = &str> {
        self.media.iter().map(|m| m.record.filename.as_str())
    }
}
impl std::fmt::Debug for PreparedInstall {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedInstall")
            .field("context", &self.context)
            .field("media_count", &self.media_count())
            .field("total_bytes", &self.total_bytes())
            .finish()
    }
}

pub(crate) fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub(crate) fn hash_with_cancel(bytes: &[u8], cancel: &CancellationToken) -> Result<String> {
    let mut hash = Sha256::new();
    for chunk in bytes.chunks(32768) {
        cancel.check()?;
        hash.update(chunk);
    }
    Ok(format!("{:x}", hash.finalize()))
}
fn failure(kind: ErrorKind, message: impl Into<String>) -> LibraryError {
    LibraryError::new(kind, message)
}

fn kind_of(name: &str) -> Option<MediaKind> {
    match name.rsplit('.').next()?.to_ascii_lowercase().as_str() {
        "dsk" => Some(MediaKind::Disk),
        "rom" | "mx1" | "mx2" | "bin" => Some(MediaKind::Rom),
        _ => None,
    }
}
pub(crate) fn validate_media(kind: MediaKind, name: &str, bytes: &[u8]) -> Result<()> {
    if kind_of(name) != Some(kind) {
        return Err(failure(
            ErrorKind::InvalidMedia,
            format!("Media kind does not match {name}"),
        ));
    }
    match kind {
        MediaKind::Disk => {
            msx_disk_image::DiskImage::from_bytes(bytes.to_vec()).map_err(|e| {
                failure(ErrorKind::InvalidMedia, format!("Invalid disk {name}: {e}"))
            })?;
        }
        MediaKind::Rom => {
            if !(8192..=4 * 1024 * 1024).contains(&bytes.len()) || !bytes.len().is_multiple_of(8192)
            {
                return Err(failure(
                    ErrorKind::InvalidMedia,
                    format!("ROM {name} must contain 8 KiB banks, from 8 KiB to 4 MiB"),
                ));
            }
            let prefix = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]);
            let prefix = prefix
                .trim_start_matches(|c: char| c == '\u{feff}' || c.is_whitespace())
                .to_ascii_lowercase();
            if prefix.starts_with("<!doctype html") || prefix.starts_with("<html") {
                return Err(failure(
                    ErrorKind::InvalidMedia,
                    format!("ROM {name} contains an HTML response"),
                ));
            }
        }
    }
    Ok(())
}

/// Reject multi-volume/ZIP64 and oversized directories before ZipArchive can
/// allocate entry metadata. Small File-Hunter media archives need neither.
fn zip_count(bytes: &[u8]) -> Result<usize> {
    let start = bytes.len().saturating_sub(65_557);
    let end = (start..bytes.len().saturating_sub(21))
        .rev()
        .find(|&i| {
            bytes.get(i..i + 4) == Some(b"PK\x05\x06")
                && i + 22 + usize::from(u16::from_le_bytes([bytes[i + 20], bytes[i + 21]]))
                    == bytes.len()
        })
        .ok_or_else(|| {
            failure(
                ErrorKind::InvalidArchive,
                "ZIP end record is missing or truncated",
            )
        })?;
    let u16_at = |offset| u16::from_le_bytes([bytes[end + offset], bytes[end + offset + 1]]);
    let u32_at =
        |offset| u32::from_le_bytes(bytes[end + offset..end + offset + 4].try_into().unwrap());
    let count = usize::from(u16_at(10));
    if u16_at(4) != 0 || u16_at(6) != 0 || u16_at(8) != u16_at(10) || count == 65535 {
        return Err(failure(
            ErrorKind::InvalidArchive,
            "Multi-volume and ZIP64 archives are unsupported",
        ));
    }
    if count > MAX_ARCHIVE_ENTRIES {
        return Err(failure(
            ErrorKind::LimitExceeded,
            "ZIP contains too many entries",
        ));
    }
    if u64::from(u32_at(16)) + u64::from(u32_at(12)) != end as u64 {
        return Err(failure(
            ErrorKind::InvalidArchive,
            "ZIP central directory bounds are invalid",
        ));
    }
    Ok(count)
}

fn add_media(
    kind: MediaKind,
    archive: usize,
    member: &str,
    bytes: Vec<u8>,
    media: &mut Vec<PreparedMedia>,
) -> Result<()> {
    if let Some(actual) = kind_of(member) {
        if actual != kind {
            return Err(failure(
                ErrorKind::InvalidMedia,
                "Archive mixes ROM and DSK media",
            ));
        }
        validate_media(kind, member, &bytes)?;
        if media.len() == MAX_MEDIA_FILES {
            return Err(failure(
                ErrorKind::LimitExceeded,
                "Release contains too many media files",
            ));
        }
        let digest = hash(&bytes);
        media.push(PreparedMedia {
            record: MediaRecord {
                archive,
                original_member: member.into(),
                filename: String::new(),
                sha256: digest,
                bytes: bytes.len() as u64,
            },
            bytes,
        });
    }
    Ok(())
}

pub fn prepare_install(
    context: InstallContext,
    downloads: &[DownloadedArchive],
    cancel: &CancellationToken,
) -> Result<PreparedInstall> {
    cancel.check()?;
    if downloads.len() > MAX_RELEASE_DOWNLOADS {
        return Err(failure(
            ErrorKind::LimitExceeded,
            "Release exceeds 64 selected downloads",
        ));
    }
    if downloads.is_empty()
        || context.title.len() > 1024
        || slug(&context.title, 120).is_empty()
        || context.language.as_ref().is_some_and(|s| s.len() > 512)
        || context.variant.as_ref().is_some_and(|s| s.len() > 512)
    {
        return Err(failure(
            ErrorKind::InvalidMedia,
            "A named release needs 1..64 selected downloads",
        ));
    }
    let mut downloads: Vec<_> = downloads.iter().collect();
    downloads.sort_by(|a, b| {
        natural_cmp(&a.filename, &b.filename).then_with(|| a.source_url.cmp(&b.source_url))
    });
    let mut media = Vec::new();
    let mut sources = Vec::new();
    let mut expanded = 0usize;
    let mut downloaded = 0usize;
    let mut source_names = HashSet::new();
    for (archive_index, download) in downloads.into_iter().enumerate() {
        cancel.check()?;
        validate_member(&download.filename, false)?;
        if download.filename.contains('/')
            || download.source_url.is_empty()
            || download.source_url.len() > 4096
            || download.source_url.chars().any(char::is_control)
            || !source_names.insert(download.source_url.clone())
        {
            return Err(failure(
                ErrorKind::InvalidArchive,
                "Download names must be leaves and sources unique",
            ));
        }
        downloaded = downloaded
            .checked_add(download.bytes.len())
            .ok_or_else(|| failure(ErrorKind::LimitExceeded, "Download size overflow"))?;
        if download.bytes.len() > MAX_DOWNLOAD_BYTES || downloaded > MAX_EXPANDED_BYTES {
            return Err(failure(
                ErrorKind::LimitExceeded,
                "Selected downloads exceed the memory limit",
            ));
        }
        sources.push(SourceRecord {
            filename: download.filename.clone(),
            source_url: download.source_url.clone(),
            sha256: hash(&download.bytes),
            bytes: download.bytes.len() as u64,
        });
        if download.filename.to_ascii_lowercase().ends_with(".zip") {
            let count = zip_count(&download.bytes)?;
            let mut zip = zip::ZipArchive::new(Cursor::new(&download.bytes))
                .map_err(|e| failure(ErrorKind::InvalidArchive, e.to_string()))?;
            if zip.len() != count {
                return Err(failure(
                    ErrorKind::InvalidArchive,
                    "ZIP entry count is inconsistent",
                ));
            }
            let mut names: Vec<(String, bool)> = Vec::new();
            for index in 0..count {
                cancel.check()?;
                let mut entry = zip
                    .by_index(index)
                    .map_err(|e| failure(ErrorKind::InvalidArchive, e.to_string()))?;
                let name = std::str::from_utf8(entry.name_raw())
                    .map_err(|_| {
                        failure(ErrorKind::InvalidArchive, "ZIP member names must be UTF-8")
                    })?
                    .to_owned();
                validate_member(&name, entry.is_dir())?;
                let normalized = name.trim_end_matches('/').to_lowercase();
                if names.iter().any(|(other, directory)| {
                    *other == normalized
                        || (!directory && normalized.starts_with(&format!("{other}/")))
                        || (!entry.is_dir() && other.starts_with(&format!("{normalized}/")))
                }) {
                    return Err(failure(
                        ErrorKind::InvalidArchive,
                        "ZIP contains duplicate or overlapping member names",
                    ));
                }
                names.push((normalized, entry.is_dir()));
                if let Some(mode) = entry.unix_mode() {
                    let kind = mode & 0o170000;
                    if kind != 0 && kind != 0o100000 && !(kind == 0o040000 && entry.is_dir()) {
                        return Err(failure(
                            ErrorKind::InvalidArchive,
                            "ZIP links and special files are not media",
                        ));
                    }
                }
                if entry.is_dir() && entry.size() != 0 {
                    return Err(failure(
                        ErrorKind::InvalidArchive,
                        "ZIP directory contains file data",
                    ));
                }
                if entry.size() > MAX_MEMBER_BYTES as u64
                    || entry.size() > (MAX_EXPANDED_BYTES - expanded) as u64
                {
                    return Err(failure(
                        ErrorKind::LimitExceeded,
                        "ZIP expanded size exceeds the limit",
                    ));
                }
                let mut bytes = Vec::new();
                let mut chunk = [0u8; 32768];
                loop {
                    cancel.check()?;
                    let length = entry.read(&mut chunk).map_err(|e| {
                        failure(
                            ErrorKind::InvalidArchive,
                            format!("Corrupt ZIP member {name}: {e}"),
                        )
                    })?;
                    if length == 0 {
                        break;
                    }
                    if bytes.len() + length > MAX_MEMBER_BYTES
                        || expanded + length > MAX_EXPANDED_BYTES
                    {
                        return Err(failure(
                            ErrorKind::LimitExceeded,
                            "ZIP expanded data exceeds the limit",
                        ));
                    }
                    bytes.extend_from_slice(&chunk[..length]);
                    expanded += length;
                }
                if bytes.len() as u64 != entry.size() {
                    return Err(failure(
                        ErrorKind::InvalidArchive,
                        format!("ZIP member size mismatch: {name}"),
                    ));
                }
                if !entry.is_dir() {
                    add_media(context.kind, archive_index, &name, bytes, &mut media)?;
                }
            }
        } else {
            if kind_of(&download.filename) != Some(context.kind) {
                return Err(failure(
                    ErrorKind::InvalidMedia,
                    "Download is neither ZIP nor matching raw media",
                ));
            }
            expanded = expanded
                .checked_add(download.bytes.len())
                .ok_or_else(|| failure(ErrorKind::LimitExceeded, "Expanded size overflow"))?;
            if expanded > MAX_EXPANDED_BYTES {
                return Err(failure(
                    ErrorKind::LimitExceeded,
                    "Release exceeds expanded memory limit",
                ));
            }
            add_media(
                context.kind,
                archive_index,
                &download.filename,
                download.bytes.clone(),
                &mut media,
            )?;
        }
    }
    if media.is_empty() {
        return Err(failure(
            ErrorKind::InvalidMedia,
            "Selected release contains no supported media",
        ));
    }
    media.sort_by(|a, b| {
        a.record
            .archive
            .cmp(&b.record.archive)
            .then_with(|| natural_cmp(&a.record.original_member, &b.record.original_member))
    });
    let mut filenames = HashSet::new();
    for item in &mut media {
        let identity = format!(
            "{}\n{}\n{}",
            sources[item.record.archive].source_url,
            item.record.original_member,
            item.record.sha256
        );
        item.record.filename =
            media_filename(&item.record.original_member, &hash(identity.as_bytes()));
        if !filenames.insert(item.record.filename.to_lowercase()) {
            return Err(failure(
                ErrorKind::InvalidArchive,
                "Archive media resolve to duplicate names",
            ));
        }
    }
    let manifest = Manifest {
        format: 1,
        title: context.title.clone(),
        generation: context.generation.to_string(),
        kind: context.kind.to_string(),
        language: context.language.clone(),
        variant: context.variant.clone(),
        sources,
        media: media.iter().map(|m| m.record.clone()).collect(),
    };
    let manifest_bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|e| failure(ErrorKind::InvalidMedia, e.to_string()))?;
    let title = format!(
        "{} {} {} {}",
        context.title,
        context.generation,
        context.language.as_deref().unwrap_or(""),
        context.variant.as_deref().unwrap_or("")
    );
    let directory_name = format!("{}--{}", slug(&title, 120), &hash(&manifest_bytes)[..12]);
    let source_urls = manifest
        .sources
        .iter()
        .map(|source| source.source_url.clone())
        .collect();
    cancel.check()?;
    Ok(PreparedInstall {
        context,
        manifest_bytes,
        directory_name,
        source_urls,
        media,
    })
}
