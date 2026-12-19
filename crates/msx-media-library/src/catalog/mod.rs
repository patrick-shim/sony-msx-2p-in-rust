//! Listing metadata is a browsing aid, not a verified game/hardware database.
mod metadata;
mod parser;

use std::collections::BTreeMap;
use std::fmt;

use crate::{CatalogSource, MachineGeneration, MediaKind, Result};

pub use parser::parse_listing;

/// Only explicit language tags are classified; absence is not Japanese.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Language {
    English,
    Japanese,
    Unknown,
    Other,
}

impl fmt::Display for Language {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::English => "English",
            Self::Japanese => "Japanese",
            Self::Unknown => "Unknown language",
            Self::Other => "Other language",
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DiskNumber {
    pub number: u8,
    pub total: u8,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CatalogEntry {
    pub source: CatalogSource,
    pub filename: String,
    pub title: String,
    pub language: Language,
    pub disk: Option<DiskNumber>,
    /// Complete release identity with disk number/role removed, other tags retained.
    pub variant: String,
    /// Rounded listing size, used only for display. Download limits use real bytes.
    pub estimated_bytes: Option<u64>,
}

impl CatalogEntry {
    pub fn from_filename(source: CatalogSource, filename: &str) -> Result<Self> {
        source.download_url(filename)?;
        let info = metadata::inspect(filename);
        Ok(Self {
            source,
            filename: filename.into(),
            title: info.title,
            language: info.language,
            disk: info.disk,
            variant: info.variant,
            estimated_bytes: None,
        })
    }

    pub fn download_url(&self) -> Result<String> {
        self.source.download_url(&self.filename)
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Catalog {
    pub entries: Vec<CatalogEntry>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CatalogRelease {
    pub label: String,
    pub language: Language,
    /// In disk-number order; all members have the same generation/language/variant.
    pub entries: Vec<CatalogEntry>,
    pub expected_disks: Option<u8>,
    /// True when every explicitly numbered member is present exactly once.
    /// An unnumbered archive is one selectable archive, not proof of its contents.
    pub complete: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GameGroup {
    pub title: String,
    pub machine: MachineGeneration,
    pub kind: MediaKind,
    pub releases: Vec<CatalogRelease>,
}

impl GameGroup {
    /// First complete release in the displayed language preference order.
    pub fn preferred_release(&self) -> Option<&CatalogRelease> {
        self.releases.iter().find(|release| release.complete)
    }
}

impl Catalog {
    /// Search is case-insensitive AND matching across whitespace-separated terms.
    /// Full filenames are searched, including alternate names and version tags.
    pub fn groups(
        &self,
        query: &str,
        machine: Option<MachineGeneration>,
        kind: Option<MediaKind>,
    ) -> Vec<GameGroup> {
        let terms: Vec<_> = query.split_whitespace().map(str::to_lowercase).collect();
        let mut groups: BTreeMap<(String, MachineGeneration, MediaKind), Vec<&CatalogEntry>> =
            BTreeMap::new();
        // Match after grouping so matching "Disk 1" never drops its other disks.
        for entry in &self.entries {
            if machine.is_some_and(|m| m != entry.source.machine)
                || kind.is_some_and(|k| k != entry.source.kind)
            {
                continue;
            }
            groups
                .entry((
                    entry.title.to_lowercase(),
                    entry.source.machine,
                    entry.source.kind,
                ))
                .or_default()
                .push(entry);
        }
        groups
            .into_iter()
            .filter_map(|((_, machine, kind), entries)| {
                let matches = entries.iter().any(|entry| {
                    let haystack = entry.filename.to_lowercase();
                    terms.iter().all(|term| haystack.contains(term))
                });
                if !matches {
                    return None;
                }
                let title = entries[0].title.clone();
                let mut variants: BTreeMap<(Language, String), Vec<CatalogEntry>> = BTreeMap::new();
                for entry in entries {
                    // Unnumbered files remain separate choices, even when tags match.
                    let key = if entry.disk.is_some() {
                        entry.variant.to_lowercase()
                    } else {
                        entry.filename.to_lowercase()
                    };
                    variants
                        .entry((entry.language, key))
                        .or_default()
                        .push(entry.clone());
                }
                let mut releases: Vec<_> = variants
                    .into_iter()
                    .map(|((language, _), mut members)| {
                        members.sort_by(|a, b| {
                            a.disk
                                .map(|d| d.number)
                                .cmp(&b.disk.map(|d| d.number))
                                .then_with(|| a.filename.cmp(&b.filename))
                        });
                        let expected_disks = members[0].disk.map(|d| d.total);
                        let complete = match expected_disks {
                            None => members.len() == 1,
                            Some(total) => {
                                members.len() == usize::from(total)
                                    && members.iter().enumerate().all(|(i, e)| {
                                        e.disk.is_some_and(|d| {
                                            d.total == total && usize::from(d.number) == i + 1
                                        })
                                    })
                            }
                        };
                        let label = members[0].variant.clone();
                        CatalogRelease {
                            label,
                            language,
                            entries: members,
                            expected_disks,
                            complete,
                        }
                    })
                    .collect();
                releases.sort_by(|a, b| {
                    a.language
                        .cmp(&b.language)
                        .then_with(|| b.complete.cmp(&a.complete))
                        .then_with(|| {
                            metadata::alternative_rank(&a.label)
                                .cmp(&metadata::alternative_rank(&b.label))
                        })
                        .then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase()))
                });
                Some(GameGroup {
                    title,
                    machine,
                    kind,
                    releases,
                })
            })
            .collect()
    }

    pub fn search(&self, query: &str) -> Vec<&CatalogEntry> {
        let terms: Vec<_> = query.split_whitespace().map(str::to_lowercase).collect();
        self.entries
            .iter()
            .filter(|entry| {
                let name = entry.filename.to_lowercase();
                terms.iter().all(|term| name.contains(term))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn disk(name: &str) -> CatalogEntry {
        CatalogEntry::from_filename(CatalogSource::ALL[3], name).unwrap()
    }
    #[test]
    fn disk_sets_are_complete_ordered_and_do_not_mix_alternates_or_languages() {
        let mut catalog = Catalog::default();
        for name in [
            "Game (1988)(Studio)(ja)(Disk 2 of 2)(Game Disk A).zip",
            "Game (1988)(Studio)(en)(Disk 1 of 2)(Opening Disk).zip",
            "Game (1988)(Studio)(ja)(Disk 1 of 2)(Opening Disk).zip",
            "Game (1988)(Studio)(en)(Disk 2 of 2)(Game Disk A).zip",
            "Game (1988)(Studio)(en)(Disk 1 of 2)[a].zip",
        ] {
            catalog.entries.push(disk(name));
        }
        let groups = catalog.groups("game", None, None);
        assert_eq!(groups.len(), 1);
        let releases = &groups[0].releases;
        assert_eq!(releases.len(), 3);
        assert_eq!(
            (releases[0].language, releases[0].complete),
            (Language::English, true)
        );
        assert_eq!(
            (releases[1].language, releases[1].complete),
            (Language::English, false)
        );
        assert_eq!(
            (releases[2].language, releases[2].complete),
            (Language::Japanese, true)
        );
        assert_eq!(releases[0].entries[0].disk.unwrap().number, 1);
        assert_eq!(
            catalog.groups("disk 1", None, None)[0].releases[0]
                .entries
                .len(),
            2
        );
    }
    #[test]
    fn unknown_language_is_honest_and_explicit_language_order_is_stable() {
        let catalog = Catalog {
            entries: [
                "Game (ja).zip",
                "Game (fr).zip",
                "Game.zip",
                "Game (en).zip",
            ]
            .iter()
            .map(|n| disk(n))
            .collect(),
        };
        let group = catalog.groups("", None, None).remove(0);
        assert_eq!(
            group
                .releases
                .iter()
                .map(|r| r.language)
                .collect::<Vec<_>>(),
            [
                Language::English,
                Language::Japanese,
                Language::Unknown,
                Language::Other
            ]
        );
    }
    #[test]
    fn duplicate_or_conflicting_disk_numbers_never_claim_complete() {
        let catalog = Catalog {
            entries: vec![
                disk("Game (Disk 1 of 2).zip"),
                disk("Game (Disk 1 of 2).zip"),
            ],
        };
        assert!(!catalog.groups("", None, None)[0].releases[0].complete);
    }
    #[test]
    fn generation_media_and_versions_never_merge() {
        let mut entries = vec![
            disk("Game v1 (Disk 1 of 2).zip"),
            disk("Game v2 (Disk 2 of 2).zip"),
        ];
        entries.push(
            CatalogEntry::from_filename(CatalogSource::ALL[1], "Game v1 (Disk 2 of 2).zip")
                .unwrap(),
        );
        entries.push(CatalogEntry::from_filename(CatalogSource::ALL[2], "Game v1.zip").unwrap());
        let catalog = Catalog { entries };
        assert_eq!(catalog.groups("", None, None).len(), 4);
        assert_eq!(
            catalog
                .groups("", Some(MachineGeneration::Msx2), Some(MediaKind::Disk))
                .len(),
            2
        );
    }
    #[test]
    fn translation_versions_remain_separate_complete_sets() {
        let catalog = Catalog {
            entries: [
                "Game [English translation v1](Disk 1 of 2).zip",
                "Game [English translation v2](Disk 2 of 2).zip",
                "Game (ja)(Disk 1 of 1).zip",
            ]
            .iter()
            .map(|n| disk(n))
            .collect(),
        };
        let group = catalog.groups("", None, None).remove(0);
        assert_eq!(group.releases.len(), 3);
        assert_eq!(
            group.preferred_release().unwrap().language,
            Language::Japanese
        );
        assert!(group.releases[..2].iter().all(|release| !release.complete));
    }

    #[test]
    fn other_language_bucket_does_not_merge_different_languages() {
        let catalog = Catalog {
            entries: vec![
                disk("Game (fr)(Disk 1 of 2).zip"),
                disk("Game (de)(Disk 2 of 2).zip"),
            ],
        };
        let group = catalog.groups("", None, None).remove(0);
        assert_eq!(group.releases.len(), 2);
        assert!(group.releases.iter().all(|release| !release.complete));
    }
}
