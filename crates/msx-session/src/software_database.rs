//! Worker-owned optional metadata. Filesystem access ends at startup; matching
//! and profile conversion are immutable, bounded operations during ROM loads.
use msx_software_db::{MapperHint, Profile, SoftwareDatabase};
use sony_msx::devices::cartridge::{
    MapperKind,
    catalog::{CatalogMapper, lookup_rom},
    detection::{
        DetectionReport, MetadataMapper, RomMetadata, detect_rom, detect_rom_with_metadata,
        rom_sha1,
    },
};
use std::{fs::File, io::Read, path::Path};

const MAX_DATABASE_BYTES: u64 = 16 * 1024 * 1024;

pub(crate) struct LocalSoftwareDatabase {
    database: Option<SoftwareDatabase>,
    source: String,
    pub warning: Option<String>,
}
impl LocalSoftwareDatabase {
    pub fn load(path: Option<&Path>) -> Self {
        let mut loaded = Self {
            database: None,
            source: String::new(),
            warning: None,
        };
        let Some(path) = path else {
            return loaded;
        };
        loaded.source = format!("Local software database {}", path.display());
        let read = (|| {
            let file = match File::open(path) {
                Ok(file) => file,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(format!("cannot open file: {error}")),
            };
            if file.metadata().map_err(|error| error.to_string())?.len() > MAX_DATABASE_BYTES {
                return Err("file exceeds the 16 MiB limit".into());
            }
            let mut bytes = Vec::new();
            file.take(MAX_DATABASE_BYTES + 1)
                .read_to_end(&mut bytes)
                .map_err(|error| format!("cannot read file: {error}"))?;
            if bytes.len() as u64 > MAX_DATABASE_BYTES {
                return Err("file exceeds the 16 MiB limit".into());
            }
            SoftwareDatabase::parse(&bytes)
                .map(Some)
                .map_err(|error| format!("invalid metadata: {error}"))
        })();
        match read {
            Ok(database) => loaded.database = database,
            Err(reason) => {
                loaded.warning = Some(format!(
                    "{} could not be loaded ({reason}); using built-in ROM detection",
                    loaded.source
                ));
            }
        }
        loaded
    }
    pub fn len(&self) -> usize {
        self.database.as_ref().map_or(0, SoftwareDatabase::len)
    }
    pub fn detect(&self, bytes: &[u8]) -> DetectionReport {
        let Some(entry) = self
            .database
            .as_ref()
            .and_then(|database| database.lookup_sha1(rom_sha1(bytes)))
        else {
            return detect_rom(bytes);
        };
        let selected = if entry
            .rom_bytes
            .is_some_and(|length| length as usize != bytes.len())
        {
            Err("database byte length disagrees with the raw ROM".to_owned())
        } else {
            profile(&entry.mapper, bytes)
        };
        let mapper = match &selected {
            Ok(kind) => MetadataMapper::Profile(*kind),
            Err(reason) => MetadataMapper::Unsupported(reason),
        };
        detect_rom_with_metadata(
            bytes,
            Some(RomMetadata {
                title: &entry.title,
                source: &self.source,
                mapper,
            }),
        )
    }
}

fn profile(hint: &MapperHint, bytes: &[u8]) -> Result<MapperKind, String> {
    let size = bytes.len();
    match hint {
        MapperHint::Mirrored { start_address } => mirrored_profile(bytes, *start_address),
        MapperHint::Profile(profile) => Ok(match profile {
            Profile::Mirrored => MapperKind::Mirrored,
            Profile::Normal => MapperKind::Normal,
            Profile::Page2 => MapperKind::Page2,
            Profile::Generic8k => MapperKind::Generic8k,
            Profile::Generic16k => MapperKind::Generic16k,
            Profile::Ascii8 => MapperKind::Ascii8,
            Profile::Ascii16 => MapperKind::Ascii16,
            Profile::Konami => MapperKind::Konami,
            Profile::KonamiScc => MapperKind::KonamiScc,
            Profile::KonamiSccExtended => MapperKind::KonamiSccExtended,
            Profile::FmPac => MapperKind::FmPac,
            Profile::Ascii8Sram2 => MapperKind::Ascii8Sram2,
            Profile::Ascii8Sram8 => MapperKind::Ascii8Sram8,
            Profile::Ascii8Sram32 => MapperKind::Ascii8Sram32,
            Profile::KoeiSram8 => MapperKind::KoeiSram8,
            Profile::WizardrySram8 => MapperKind::WizardrySram8,
            Profile::Snatcher => MapperKind::Snatcher,
            Profile::SdSnatcher => MapperKind::SdSnatcher,
            Profile::SccI128 => MapperKind::SccI128,
            Profile::GameMaster2 => MapperKind::GameMaster2,
            Profile::RType => MapperKind::RType,
            Profile::Ascii16Sram2 => MapperKind::Ascii16Sram2,
            Profile::Ascii16Sram8 => MapperKind::Ascii16Sram8,
        }),
        MapperHint::Unsupported(reason) => Err(reason.clone()),
        MapperHint::Plain {
            start_address,
            pages,
        } => {
            let expected_pages = size.div_ceil(16384);
            if pages.is_some_and(|pages| usize::from(pages) != expected_pages) {
                return Err("plain-ROM page count disagrees with the raw image".into());
            }
            let origin = if let Some(origin) = start_address {
                *origin
            } else if size == 65536 {
                0
            } else {
                unspecified_plain_origin(bytes)?
            };
            match (origin, size) {
                (0x4000, 8192 | 16384 | 32768) | (0, 49152 | 65536) => Ok(MapperKind::Normal),
                (0x8000, 8192 | 16384) => Ok(MapperKind::Page2),
                (address, _) => Err(format!(
                    "plain-ROM placement {address:04X}h with {size} bytes is not implemented"
                )),
            }
        }
    }
}

fn unspecified_plain_origin(bytes: &[u8]) -> Result<u16, String> {
    if let Some(found) = lookup_rom(bytes) {
        return match found.mapper {
            CatalogMapper::Profile(MapperKind::Normal) => {
                Ok(if bytes.len() <= 32768 { 0x4000 } else { 0 })
            }
            CatalogMapper::Profile(MapperKind::Page2) => Ok(0x8000),
            CatalogMapper::Profile(MapperKind::Mirrored) => Ok(0),
            CatalogMapper::Plain {
                start_page: Some(page),
            } if page <= 3 => Ok(u16::from(page) * 0x4000),
            CatalogMapper::Plain { start_page: None } => header_origin(bytes),
            _ => {
                Err("external plain metadata conflicts with the exact catalog board/layout".into())
            }
        };
    }
    header_origin(bytes)
}

fn mirrored_at(size: usize, origin: u16) -> Result<MapperKind, String> {
    if usize::from(origin) + size > 65536 {
        return Err("mirrored image does not fit at its declared origin".into());
    }
    let kind = match origin {
        0 => MapperKind::Mirrored,
        0x4000 => MapperKind::Mirrored4000,
        0x8000 | 0xc000 => {
            let banks = size / 8192;
            if !size.is_multiple_of(8192)
                || !banks.is_power_of_two()
                || !usize::from(origin / 8192).is_multiple_of(banks)
            {
                return Err("mirrored origin needs an unimplemented address wiring".into());
            }
            MapperKind::Mirrored
        }
        _ => return Err("mirrored ROM origin is not a supported CPU page boundary".into()),
    };
    kind.validate_size(size)
        .map(|()| kind)
        .map_err(|error| error.to_string())
}

fn mirrored_profile(bytes: &[u8], explicit: Option<u16>) -> Result<MapperKind, String> {
    if let Some(origin) = explicit {
        return mirrored_at(bytes.len(), origin);
    }
    // Exact compatible plain-layout metadata is stronger than inferring a
    // physical origin from entry vectors. Page2 also preserves BASIC gating.
    if let Some(found) = lookup_rom(bytes) {
        return match found.mapper {
            CatalogMapper::Profile(MapperKind::Normal) => {
                mirrored_at(bytes.len(), if bytes.len() <= 32768 { 0x4000 } else { 0 })
            }
            CatalogMapper::Profile(MapperKind::Page2) => Ok(MapperKind::Page2),
            CatalogMapper::Profile(MapperKind::Mirrored) => mirrored_at(bytes.len(), 0),
            CatalogMapper::Plain {
                start_page: Some(2),
            } if matches!(bytes.len(), 8192 | 16384) => Ok(MapperKind::Page2),
            CatalogMapper::Plain {
                start_page: Some(1),
            } if matches!(bytes.len(), 8192 | 16384 | 32768) => mirrored_at(bytes.len(), 0x4000),
            CatalogMapper::Plain {
                start_page: Some(0),
            } if matches!(bytes.len(), 49152 | 65536) => mirrored_at(bytes.len(), 0),
            CatalogMapper::Plain { start_page: None } => header_mirrored_profile(bytes),
            _ => Err(
                "external mirrored metadata conflicts with the exact catalog board/layout".into(),
            ),
        };
    }
    header_mirrored_profile(bytes)
}

fn header_mirrored_profile(bytes: &[u8]) -> Result<MapperKind, String> {
    mirrored_at(bytes.len(), header_origin(bytes)?)
}

fn header_origin(bytes: &[u8]) -> Result<u16, String> {
    let mut votes = [0u8; 4];
    for offset in [0, 0x4000] {
        let Some(header) = bytes
            .get(offset..offset + 16)
            .filter(|header| &header[..2] == b"AB")
        else {
            continue;
        };
        let physical_page = offset / 0x4000;
        for field in [2, 4, 6, 8] {
            let pointer = usize::from(u16::from_le_bytes([header[field], header[field + 1]]));
            if pointer == 0 {
                continue;
            }
            let Some(origin_page) = (pointer / 0x4000).checked_sub(physical_page) else {
                continue;
            };
            if origin_page < votes.len() && origin_page * 0x4000 + bytes.len() <= 65536 {
                votes[origin_page] += 1;
            }
        }
    }
    let maximum = *votes.iter().max().unwrap();
    if maximum == 0 {
        return Err("ROM has no bounded AB-header placement evidence".into());
    }
    let page = if votes[1] == maximum {
        // The conventional 4000h origin wins equal header-vector votes.
        1
    } else {
        let mut strongest = votes
            .iter()
            .enumerate()
            .filter(|(_, count)| **count == maximum);
        let page = strongest.next().unwrap().0;
        if strongest.next().is_some() {
            return Err("AB headers give conflicting placement evidence".into());
        }
        page
    };
    Ok((page * 0x4000) as u16)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn image(size: usize, offset: usize, init: u16) -> Vec<u8> {
        let mut bytes = vec![0x5a; size];
        bytes[offset..offset + 16].fill(0);
        bytes[offset..offset + 2].copy_from_slice(b"AB");
        bytes[offset + 2..offset + 4].copy_from_slice(&init.to_le_bytes());
        bytes
    }
    #[test]
    fn external_mirror_origins_are_distinct_and_inferred_only_with_bounded_evidence() {
        let bytes = image(32768, 0, 0x4010);
        assert_eq!(
            profile(
                &MapperHint::Mirrored {
                    start_address: None
                },
                &bytes
            ),
            Ok(MapperKind::Mirrored4000)
        );
        assert_eq!(
            profile(
                &MapperHint::Mirrored {
                    start_address: Some(0)
                },
                &bytes
            ),
            Ok(MapperKind::Mirrored)
        );
        assert_eq!(
            profile(
                &MapperHint::Mirrored {
                    start_address: Some(0x4000)
                },
                &bytes
            ),
            Ok(MapperKind::Mirrored4000)
        );
        for (size, origin) in [(32768, 0x8000), (16384, 0xc000)] {
            assert_eq!(mirrored_at(size, origin), Ok(MapperKind::Mirrored));
        }
        assert!(mirrored_at(24576, 0x8000).is_err());
        assert!(mirrored_at(65536, 0x4000).is_err());
        assert!(header_origin(&vec![0; 32768]).is_err());
        let mut conflicting = image(8192, 0, 0x8010);
        conflicting[4..6].copy_from_slice(&0xc010u16.to_le_bytes());
        assert!(header_origin(&conflicting).is_err());
        let mut tied = bytes;
        tied[4..6].copy_from_slice(&0x0010u16.to_le_bytes());
        assert_eq!(header_origin(&tied), Ok(0x4000));
    }
    #[test]
    fn unspecified_normal_resolves_only_supported_fixed_layouts_and_honors_page_counts() {
        for (size, offset, init, kind) in [
            (16384, 0, 0x4010, MapperKind::Normal),
            (32768, 0, 0x4010, MapperKind::Normal),
            (49152, 0x4000, 0x4010, MapperKind::Normal),
            (16384, 0, 0x8010, MapperKind::Page2),
        ] {
            assert_eq!(
                profile(
                    &MapperHint::Plain {
                        start_address: None,
                        pages: None
                    },
                    &image(size, offset, init)
                ),
                Ok(kind)
            );
        }
        assert!(
            profile(
                &MapperHint::Plain {
                    start_address: Some(0),
                    pages: Some(1)
                },
                &image(16384, 0, 0x0010)
            )
            .is_err()
        );
        assert!(
            profile(
                &MapperHint::Plain {
                    start_address: None,
                    pages: Some(1)
                },
                &image(32768, 0, 0x4010)
            )
            .is_err()
        );
        assert!(
            profile(
                &MapperHint::Plain {
                    start_address: None,
                    pages: None
                },
                &image(16384, 0, 0xc010)
            )
            .is_err()
        );
    }
}
