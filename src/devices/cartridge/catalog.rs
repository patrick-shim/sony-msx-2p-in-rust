//! Offline, exact-content mapper metadata derived from MAME's CC0 hash lists.
//!
//! The importer and source hashes are documented in `data/README.md`. No XML,
//! network, filesystem access or allocation is needed to consult this table.
use super::{MapperKind, sha1::sha1};

const RECORD_BYTES: usize = 36;
const RECORDS: &[u8] = include_bytes!("data/mame-msx.bin");
const STRINGS: &[u8] = include_bytes!("data/mame-msx.strings");

const fn sha1_literal(text: &[u8; 40]) -> [u8; 20] {
    const fn digit(byte: u8) -> u8 {
        match byte {
            b'0'..=b'9' => byte - b'0',
            b'a'..=b'f' => byte - b'a' + 10,
            _ => panic!("invalid SHA-1 literal"),
        }
    }
    let mut digest = [0; 20];
    let mut index = 0;
    while index < digest.len() {
        digest[index] = digit(text[index * 2]) * 16 + digit(text[index * 2 + 1]);
        index += 1;
    }
    digest
}

// Pinned CC0 chip/board facts distinguish these variants from similarly named
// SRAM types in older databases. The generated table retains its reviewed
// historical metadata; these exact identities now resolve to implemented
// physical profiles, never to an incompatible generic SRAM board.
const PHYSICAL_PROFILES: [([u8; 20], u32, MapperKind); 5] = [
    (
        sha1_literal(b"18be429f8b5c7bc4775c99292110aa09341cd644"),
        262144,
        MapperKind::KoeiSram8,
    ),
    (
        sha1_literal(b"3194153a9c93aa24b37804a764f112bdef091bf8"),
        262144,
        MapperKind::KoeiSram8,
    ),
    (
        sha1_literal(b"34635bf3518c7b33164f3d96da769c7a01102d28"),
        524288,
        MapperKind::WizardrySram8,
    ),
    (
        sha1_literal(b"414fd2a22076f45502c2329b45bda9f8730dcaae"),
        262144,
        MapperKind::KoeiSram8,
    ),
    (
        sha1_literal(b"8a4bcf0f38c9f243443a4d4865278f695bd83dc8"),
        524288,
        MapperKind::KoeiSram8,
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogMapper {
    Profile(MapperKind),
    /// Explicitly unresolved placement; absence is different from page zero.
    Plain {
        start_page: Option<u8>,
    },
    Unsupported(&'static str),
    /// Exact grounded board wiring is absent from the implementation. This
    /// must outrank an older external database's coarser mapper-family alias.
    UnsupportedHardware(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogMatch {
    pub title: &'static str,
    pub rom_bytes: u32,
    pub mapper: CatalogMapper,
}

pub const fn entry_count() -> usize {
    RECORDS.len() / RECORD_BYTES
}

fn number(record: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(
        record[offset..offset + 4]
            .try_into()
            .expect("generated catalog field"),
    )
}

fn string(offset: u32) -> &'static str {
    let tail = &STRINGS[offset as usize..];
    let length = tail
        .iter()
        .position(|&byte| byte == 0)
        .expect("generated catalog terminator");
    std::str::from_utf8(&tail[..length]).expect("generated catalog UTF-8")
}

fn lookup_identity(digest: [u8; 20], size: u32) -> Option<CatalogMatch> {
    let mut low = 0;
    let mut high = entry_count();
    while low < high {
        let middle = low + (high - low) / 2;
        let record = &RECORDS[middle * RECORD_BYTES..(middle + 1) * RECORD_BYTES];
        let ordering = record[..20]
            .cmp(&digest)
            .then_with(|| number(record, 20).cmp(&size));
        match ordering {
            std::cmp::Ordering::Less => low = middle + 1,
            std::cmp::Ordering::Greater => high = middle,
            std::cmp::Ordering::Equal => {
                let mapper = match record[32] {
                    1 => CatalogMapper::Profile(MapperKind::Normal),
                    2 => CatalogMapper::Profile(MapperKind::Page2),
                    3 => CatalogMapper::Profile(MapperKind::Mirrored),
                    4 => CatalogMapper::Profile(MapperKind::Ascii8),
                    5 => CatalogMapper::Profile(MapperKind::Ascii16),
                    6 => CatalogMapper::Profile(MapperKind::Konami),
                    7 => CatalogMapper::Profile(MapperKind::KonamiScc),
                    8 => CatalogMapper::Profile(MapperKind::FmPac),
                    9 => CatalogMapper::Profile(MapperKind::Ascii8Sram8),
                    10 => CatalogMapper::Profile(MapperKind::Ascii8Sram32),
                    11 => CatalogMapper::Profile(MapperKind::Ascii16Sram2),
                    12 => CatalogMapper::Plain {
                        start_page: (record[33] != 255).then_some(record[33]),
                    },
                    _ => {
                        let reason = string(number(record, 28));
                        match (reason, size) {
                            ("unsupported MAME cartridge board: gamemaster2", 131072) => {
                                CatalogMapper::Profile(MapperKind::GameMaster2)
                            }
                            ("unsupported MAME cartridge board: rtype", 393216) => {
                                CatalogMapper::Profile(MapperKind::RType)
                            }
                            _ => CatalogMapper::Unsupported(reason),
                        }
                    }
                };
                let mapper = if let Some((_, _, kind)) = PHYSICAL_PROFILES
                    .iter()
                    .find(|(hash, bytes, _)| *hash == digest && *bytes == size)
                {
                    CatalogMapper::Profile(*kind)
                } else {
                    mapper
                };
                return Some(CatalogMatch {
                    title: string(number(record, 24)),
                    rom_bytes: size,
                    mapper,
                });
            }
        }
    }
    None
}

/// Returns metadata only when both the SHA-1 and raw file length match.
/// A known unsupported image is a match, and must not enter mapper heuristics.
pub fn lookup_rom(bytes: &[u8]) -> Option<CatalogMatch> {
    let size = u32::try_from(bytes.len()).ok()?;
    lookup_identity(sha1(bytes), size)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn digest(text: &str) -> [u8; 20] {
        let mut bytes = [0; 20];
        for (output, hex) in bytes.iter_mut().zip(text.as_bytes().as_chunks::<2>().0) {
            *output = u8::from_str_radix(std::str::from_utf8(hex).unwrap(), 16).unwrap();
        }
        bytes
    }

    #[test]
    fn all_generated_records_are_sorted_unique_and_well_formed() {
        assert_eq!(RECORDS.len() % RECORD_BYTES, 0);
        assert!(entry_count() > 2300);
        let mut previous = None;
        for record in RECORDS.as_chunks::<RECORD_BYTES>().0 {
            let identity = (record[..20].to_vec(), number(record, 20));
            assert!(previous.as_ref().is_none_or(|key| key < &identity));
            previous = Some(identity);
            assert!(!string(number(record, 24)).is_empty());
            assert!(record[32] <= 12);
            assert_eq!(&record[34..36], &[0, 0]);
            let hash: [u8; 20] = record[..20].try_into().unwrap();
            let found = lookup_identity(hash, number(record, 20)).unwrap();
            assert_eq!(found.title, string(number(record, 24)));
            if let CatalogMapper::Profile(kind) = found.mapper {
                assert!(
                    kind.validate_size(found.rom_bytes as usize).is_ok(),
                    "{found:?}"
                );
            } else if let CatalogMapper::Unsupported(reason)
            | CatalogMapper::UnsupportedHardware(reason) = found.mapper
            {
                assert!(!reason.is_empty());
            }
        }
    }

    #[test]
    fn exact_golf_metadata_is_page_two_and_length_is_part_of_the_identity() {
        let hash = digest("f8164d3872b5d54eaeafc6de3bb98a472f0c828d");
        let golf = lookup_identity(hash, 16384).unwrap();
        assert!(golf.title.contains("Golf"));
        assert_eq!(golf.mapper, CatalogMapper::Profile(MapperKind::Page2));
        assert!(lookup_identity(hash, 8192).is_none());
        assert!(lookup_identity([0; 20], 16384).is_none());
        assert!(lookup_rom(&[0; 16384]).is_none());
    }

    #[test]
    fn exact_board_wiring_selects_implemented_profiles_without_guessing() {
        for (hash, bytes, kind) in [
            (
                "414fd2a22076f45502c2329b45bda9f8730dcaae",
                262144,
                MapperKind::KoeiSram8,
            ),
            (
                "8a4bcf0f38c9f243443a4d4865278f695bd83dc8",
                524288,
                MapperKind::KoeiSram8,
            ),
            (
                "3194153a9c93aa24b37804a764f112bdef091bf8",
                262144,
                MapperKind::KoeiSram8,
            ),
            (
                "18be429f8b5c7bc4775c99292110aa09341cd644",
                262144,
                MapperKind::KoeiSram8,
            ),
            (
                "34635bf3518c7b33164f3d96da769c7a01102d28",
                524288,
                MapperKind::WizardrySram8,
            ),
        ] {
            let found = lookup_identity(digest(hash), bytes).unwrap();
            assert_eq!(found.mapper, CatalogMapper::Profile(kind));
        }
        let koei32 =
            lookup_identity(digest("25ffc7e8ca90274566c31e10b5998cca6522673a"), 1048576).unwrap();
        assert_eq!(
            koei32.mapper,
            CatalogMapper::Profile(MapperKind::Ascii8Sram32)
        );
        assert_eq!(
            RECORDS
                .as_chunks::<RECORD_BYTES>()
                .0
                .iter()
                .filter(|row| row[32] == 9)
                .count(),
            14
        );
        assert_eq!(
            RECORDS
                .as_chunks::<RECORD_BYTES>()
                .0
                .iter()
                .filter(|row| row[32] == 10)
                .count(),
            14
        );
    }
}
