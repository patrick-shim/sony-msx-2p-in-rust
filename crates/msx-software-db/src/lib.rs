//! Independent, in-memory reader for a user-supplied openMSX software database.
//!
//! This crate contains no third-party database or emulator implementation. It
//! performs no filesystem, network, DTD resolution or ROM execution. The caller
//! owns database provenance and computes the exact ROM SHA-1 before lookup.
mod xml;

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};
use xml::Event;

pub const MAX_DATABASE_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_DATABASE_ENTRIES: usize = 65_536;
const MAX_TITLE_BYTES: usize = 1024;
const MAX_TYPE_BYTES: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    Mirrored,
    Normal,
    Page2,
    Generic8k,
    Generic16k,
    Ascii8,
    Ascii16,
    Konami,
    KonamiScc,
    KonamiSccExtended,
    FmPac,
    Ascii8Sram2,
    Ascii8Sram8,
    Ascii8Sram32,
    KoeiSram8,
    WizardrySram8,
    Snatcher,
    SdSnatcher,
    SccI128,
    GameMaster2,
    RType,
    Ascii16Sram2,
    Ascii16Sram8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MapperHint {
    Profile(Profile),
    /// Raw mirrored-ROM metadata. An omitted origin delegates placement to
    /// the caller's bounded header policy; explicit zero must stay distinct.
    Mirrored {
        start_address: Option<u16>,
    },
    /// `pages` is a count of consecutive 16 KiB CPU pages, not a bit mask.
    /// Missing placement is distinct from address zero. The caller must also
    /// validate the actual ROM length against its physical implementation.
    Plain {
        start_address: Option<u16>,
        pages: Option<u8>,
    },
    Unsupported(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RomEntry {
    pub title: String,
    pub source_type: String,
    pub mapper: MapperHint,
    /// Usually absent in softwaredb.xml; absence never invents an image size.
    pub rom_bytes: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatabaseError(String);
impl fmt::Display for DatabaseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}
impl std::error::Error for DatabaseError {}
impl From<String> for DatabaseError {
    fn from(message: String) -> Self {
        Self(message)
    }
}
impl From<&str> for DatabaseError {
    fn from(message: &str) -> Self {
        Self(message.into())
    }
}

#[derive(Debug, Clone, Default)]
pub struct SoftwareDatabase {
    entries: BTreeMap<[u8; 20], RomEntry>,
}

#[derive(Default)]
struct Payload {
    hash: Option<[u8; 20]>,
    kind: Option<String>,
    start: Option<u16>,
    size: Option<u32>,
    legacy_rom: bool,
}

struct Accumulated {
    entry: RomEntry,
    titles: BTreeSet<String>,
    types: BTreeSet<String>,
    conflict: bool,
}

fn hash(text: &str) -> Result<[u8; 20], DatabaseError> {
    let text = text.trim();
    if text.len() != 40 || !text.is_ascii() {
        return Err("ROM SHA-1 must have exactly 40 hexadecimal characters".into());
    }
    let mut digest = [0; 20];
    for (byte, hex) in digest.iter_mut().zip(text.as_bytes().as_chunks::<2>().0) {
        *byte = u8::from_str_radix(
            std::str::from_utf8(hex).map_err(|_| "invalid ROM SHA-1")?,
            16,
        )
        .map_err(|_| "ROM SHA-1 contains a non-hexadecimal character")?;
    }
    Ok(digest)
}

fn numeric(text: &str) -> Result<u32, DatabaseError> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        u32::from_str_radix(hex, 16).map_err(|_| "invalid hexadecimal metadata number".into())
    } else {
        text.parse()
            .map_err(|_| "invalid decimal metadata number".into())
    }
}

fn bounded_field(text: &str) -> Result<String, DatabaseError> {
    let text = text.trim();
    if text.len() > MAX_TITLE_BYTES {
        return Err("database title exceeds 1024 bytes".into());
    }
    Ok(text.into())
}

fn bounded_type(text: &str) -> Result<String, DatabaseError> {
    let text = text.trim();
    if text.len() > MAX_TYPE_BYTES {
        return Err("database mapper type exceeds 128 bytes".into());
    }
    Ok(text.into())
}

fn mapping(kind: &str, start: Option<u16>) -> MapperHint {
    let lower = kind.to_ascii_lowercase();
    let mirrored = match lower.as_str() {
        "mirrored" => Some(None),
        "mirrored0000" => Some(Some(0)),
        "mirrored4000" => Some(Some(0x4000)),
        "mirrored8000" => Some(Some(0x8000)),
        "mirroredc000" => Some(Some(0xc000)),
        _ => None,
    };
    if let Some(implied) = mirrored {
        if let (Some(implied), Some(explicit)) = (implied, start)
            && implied != explicit
        {
            return MapperHint::Unsupported(format!(
                "type {kind} conflicts with its explicit start address"
            ));
        }
        return MapperHint::Mirrored {
            start_address: start.or(implied),
        };
    }
    let profile = match lower.as_str() {
        "8kb" | "generickonami" => Some(Profile::Generic8k),
        "16kb" => Some(Profile::Generic16k),
        "ascii8" => Some(Profile::Ascii8),
        "ascii16" => Some(Profile::Ascii16),
        "konami" | "konami4" => Some(Profile::Konami),
        "konamiscc" | "konami5" | "scc" => Some(Profile::KonamiScc),
        "konamisccextended" => Some(Profile::KonamiSccExtended),
        "fmpac" => Some(Profile::FmPac),
        "ascii8sram2" => Some(Profile::Ascii8Sram2),
        "ascii8sram8" => Some(Profile::Ascii8Sram8),
        // Our 32K profile has Koei's page-1 SRAM window. The separately named
        // ordinary ASCII8SRAM32 board is not an interchangeable alias.
        "koeisram32" => Some(Profile::Ascii8Sram32),
        "koeisram8" => Some(Profile::KoeiSram8),
        "wizardry" | "wizardrysram8" => Some(Profile::WizardrySram8),
        "snatcher" => Some(Profile::Snatcher),
        "sdsnatcher" => Some(Profile::SdSnatcher),
        "scc-i" | "scci128" => Some(Profile::SccI128),
        "gamemaster2" => Some(Profile::GameMaster2),
        "rtype" => Some(Profile::RType),
        "ascii16sram2" => Some(Profile::Ascii16Sram2),
        "ascii16sram8" => Some(Profile::Ascii16Sram8),
        _ => None,
    };
    if let Some(profile) = profile {
        if start.is_some() {
            return MapperHint::Unsupported(format!(
                "banked type {kind} has an unexpected fixed start address"
            ));
        }
        return MapperHint::Profile(profile);
    }
    let layout = match lower.as_str() {
        "normal" => Some((None, None)),
        "normal0000" => Some((Some(0), None)),
        "normal4000" => Some((Some(0x4000), None)),
        "normal8000" => Some((Some(0x8000), None)),
        "normalc000" => Some((Some(0xc000), None)),
        "page0" => Some((Some(0), Some(1))),
        "page1" => Some((Some(0x4000), Some(1))),
        "page2" => Some((Some(0x8000), Some(1))),
        "page3" => Some((Some(0xc000), Some(1))),
        "page01" => Some((Some(0), Some(2))),
        "page12" => Some((Some(0x4000), Some(2))),
        "page23" => Some((Some(0x8000), Some(2))),
        "page012" => Some((Some(0), Some(3))),
        "page123" => Some((Some(0x4000), Some(3))),
        "page0123" => Some((Some(0), Some(4))),
        _ => None,
    };
    if let Some((implied, pages)) = layout {
        if let (Some(implied), Some(explicit)) = (implied, start)
            && implied != explicit
        {
            return MapperHint::Unsupported(format!(
                "type {kind} conflicts with its explicit start address"
            ));
        }
        return MapperHint::Plain {
            start_address: start.or(implied),
            pages,
        };
    }
    MapperHint::Unsupported(if kind.is_empty() {
        "megarom record has no mapper type".into()
    } else {
        format!("unsupported cartridge type: {kind}")
    })
}

fn add(
    entries: &mut BTreeMap<[u8; 20], Accumulated>,
    title: &str,
    payload: Payload,
) -> Result<(), DatabaseError> {
    if title.is_empty() {
        return Err("software record has no title".into());
    }
    let digest = payload.hash.ok_or("ROM record has no SHA-1")?;
    // Legacy <rom> defaults to Mirrored; <megarom> has no such default.
    let source_type = payload.kind.unwrap_or_else(|| {
        if payload.legacy_rom {
            "Mirrored".into()
        } else {
            String::new()
        }
    });
    let mapper = mapping(&source_type, payload.start);
    let entry = RomEntry {
        title: title.into(),
        source_type: source_type.clone(),
        mapper,
        rom_bytes: payload.size,
    };
    if let Some(existing) = entries.get_mut(&digest) {
        existing.conflict |= existing.entry.mapper != entry.mapper
            || matches!((existing.entry.rom_bytes, entry.rom_bytes), (Some(a), Some(b)) if a != b);
        existing.entry.rom_bytes = existing.entry.rom_bytes.or(entry.rom_bytes);
        existing.titles.insert(title.into());
        existing.types.insert(source_type);
    } else {
        if entries.len() == MAX_DATABASE_ENTRIES {
            return Err("database exceeds 65536 unique ROM identities".into());
        }
        entries.insert(
            digest,
            Accumulated {
                entry,
                titles: [title.into()].into(),
                types: [source_type].into(),
                conflict: false,
            },
        );
    }
    Ok(())
}

impl SoftwareDatabase {
    pub fn parse(bytes: &[u8]) -> Result<Self, DatabaseError> {
        if bytes.len() > MAX_DATABASE_BYTES {
            return Err("software database exceeds 16 MiB".into());
        }
        let text = std::str::from_utf8(bytes).map_err(|_| "software database is not UTF-8")?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut stack: Vec<String> = Vec::new();
        let mut entries = BTreeMap::new();
        let mut title = String::new();
        let mut title_seen = false;
        let mut payload: Option<Payload> = None;
        let mut pending_payloads = Vec::new();
        let mut scalar: Option<(String, String)> = None;
        let mut root_seen = false;
        let mut root_closed = false;
        let mut record_count = 0;
        for event in xml::events(text).map_err(DatabaseError::from)? {
            match event {
                Event::Start { name, attrs, empty } => {
                    if scalar.is_some() {
                        return Err("nested markup inside a scalar database field".into());
                    }
                    let parent = stack.last().map(String::as_str);
                    let attr = |key: &str| attrs.get(key).map(String::as_str);
                    match name.as_str() {
                        "softwaredb" => {
                            if root_seen || parent.is_some() {
                                return Err("invalid softwaredb root".into());
                            }
                            root_seen = true;
                        }
                        "software" => {
                            if parent != Some("softwaredb") {
                                return Err("misnested software record".into());
                            }
                            title = attr("title")
                                .map(bounded_field)
                                .transpose()?
                                .unwrap_or_default();
                            title_seen = attrs.contains_key("title");
                            pending_payloads.clear();
                        }
                        "dump" => {
                            if parent != Some("software") {
                                return Err("misnested dump record".into());
                            }
                        }
                        "rom" | "megarom" => {
                            if payload.is_some() || !matches!(parent, Some("software" | "dump")) {
                                return Err("misnested ROM record".into());
                            }
                            let mut parsed = Payload {
                                legacy_rom: name == "rom",
                                ..Payload::default()
                            };
                            if let Some(value) = attr("sha1") {
                                parsed.hash = Some(hash(value)?);
                            }
                            if let Some(value) = attr("type") {
                                parsed.kind = Some(bounded_type(value)?);
                            }
                            if let Some(value) = attr("start") {
                                parsed.start = Some(
                                    u16::try_from(numeric(value)?)
                                        .map_err(|_| "start address exceeds FFFFh")?,
                                );
                            }
                            if let Some(value) = attr("size") {
                                parsed.size = Some(numeric(value)?);
                            }
                            payload = Some(parsed);
                        }
                        "title" => {
                            if parent != Some("software") || title_seen {
                                return Err("misnested or duplicate software title".into());
                            }
                            title_seen = true;
                            scalar = Some((name.clone(), String::new()));
                        }
                        "type" | "hash" | "start" | "size" => {
                            if !matches!(parent, Some("rom" | "megarom")) || payload.is_none() {
                                return Err("misnested ROM metadata field".into());
                            }
                            if name == "hash"
                                && attr("algo")
                                    .or_else(|| attr("algorithm"))
                                    .is_some_and(|algo| !algo.eq_ignore_ascii_case("sha1"))
                            {
                                return Err("ROM hash algorithm is not SHA-1".into());
                            }
                            scalar = Some((name.clone(), String::new()));
                        }
                        _ => {}
                    }
                    if parent.is_none() && name != "softwaredb" {
                        return Err("expected softwaredb root".into());
                    }
                    if root_closed {
                        return Err("multiple XML roots".into());
                    }
                    stack.push(name.clone());
                    if empty {
                        finish(
                            &name,
                            &mut stack,
                            &mut scalar,
                            &mut payload,
                            &mut pending_payloads,
                            &mut title,
                            &mut entries,
                            &mut record_count,
                            &mut root_closed,
                        )?;
                    }
                }
                Event::Text(text) => {
                    if let Some((field, value)) = &mut scalar {
                        let limit = if field == "title" {
                            MAX_TITLE_BYTES
                        } else {
                            MAX_TYPE_BYTES
                        };
                        if value.len() + text.len() > limit {
                            return Err("database scalar field exceeds its byte limit".into());
                        }
                        value.push_str(&text);
                    } else if stack.is_empty() && !text.trim().is_empty() {
                        return Err("text outside the softwaredb root".into());
                    }
                }
                Event::End(name) => finish(
                    &name,
                    &mut stack,
                    &mut scalar,
                    &mut payload,
                    &mut pending_payloads,
                    &mut title,
                    &mut entries,
                    &mut record_count,
                    &mut root_closed,
                )?,
            }
        }
        if !root_seen || !root_closed || !stack.is_empty() {
            return Err("missing or unclosed softwaredb root".into());
        }
        let mut final_entries = BTreeMap::new();
        for (digest, mut accumulated) in entries {
            accumulated.entry.title = bounded_field(
                &accumulated
                    .titles
                    .into_iter()
                    .collect::<Vec<_>>()
                    .join(" / "),
            )?;
            accumulated.entry.source_type = bounded_type(
                &accumulated
                    .types
                    .into_iter()
                    .collect::<Vec<_>>()
                    .join(" / "),
            )?;
            if accumulated.conflict {
                accumulated.entry.mapper = MapperHint::Unsupported(
                    "conflicting mapper or image-size records for this exact SHA-1".into(),
                );
            }
            final_entries.insert(digest, accumulated.entry);
        }
        Ok(Self {
            entries: final_entries,
        })
    }

    pub fn lookup_sha1(&self, digest: [u8; 20]) -> Option<&RomEntry> {
        self.entries.get(&digest)
    }
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[allow(clippy::too_many_arguments)]
fn finish(
    name: &str,
    stack: &mut Vec<String>,
    scalar: &mut Option<(String, String)>,
    payload: &mut Option<Payload>,
    pending: &mut Vec<Payload>,
    title: &mut String,
    entries: &mut BTreeMap<[u8; 20], Accumulated>,
    record_count: &mut usize,
    root_closed: &mut bool,
) -> Result<(), DatabaseError> {
    if stack.pop().as_deref() != Some(name) {
        return Err("mismatched database element".into());
    }
    if scalar.as_ref().is_some_and(|(field, _)| field == name) {
        let (_, value) = scalar.take().expect("checked scalar field");
        let value = if name == "title" {
            bounded_field(&value)?
        } else {
            bounded_type(&value)?
        };
        if name == "title" {
            *title = value;
        } else {
            let payload = payload
                .as_mut()
                .ok_or("ROM metadata outside a ROM record")?;
            match name {
                "type" => {
                    if payload.kind.replace(value).is_some() {
                        return Err("duplicate ROM type".into());
                    }
                }
                "hash" => {
                    if payload.hash.replace(hash(&value)?).is_some() {
                        return Err("duplicate ROM SHA-1".into());
                    }
                }
                "start" => {
                    if payload
                        .start
                        .replace(
                            u16::try_from(numeric(&value)?)
                                .map_err(|_| "start address exceeds FFFFh")?,
                        )
                        .is_some()
                    {
                        return Err("duplicate ROM start address".into());
                    }
                }
                "size" => {
                    if payload.size.replace(numeric(&value)?).is_some() {
                        return Err("duplicate ROM byte length".into());
                    }
                }
                _ => unreachable!(),
            }
        }
    }
    match name {
        "rom" | "megarom" => {
            let payload = payload.take().ok_or("closing ROM without an open record")?;
            if payload.size == Some(0) {
                return Err("zero ROM byte length".into());
            }
            *record_count += 1;
            if *record_count > MAX_DATABASE_ENTRIES * 2 {
                return Err("database record budget exhausted".into());
            }
            pending.push(payload);
        }
        "software" => {
            for payload in pending.drain(..) {
                add(entries, title, payload)?;
            }
        }
        "softwaredb" => *root_closed = true,
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests;
