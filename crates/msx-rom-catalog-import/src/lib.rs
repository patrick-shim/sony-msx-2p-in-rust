//! Offline importer for CC0 MAME MSX cartridge metadata. No ROM bytes are read.
#[path = "../../../src/diagnostics/digest.rs"]
mod digest;
mod xml;

use std::collections::{BTreeMap, BTreeSet};
use xml::Event;

pub const MAME_COMMIT: &str = "bd2c71cdf156f12fe63316caa682548df1855327";
pub const MSX1_SHA256: &str = "1243c1b1732b9eb0214331223bdfc6e04eb9d9fca90fbfb3a8885768d580a016";
pub const MSX2_SHA256: &str = "0000e7afe0137393da5b7fead960676ad914dfffc81f3f621a468a30d2fa586f";

#[derive(Debug, Clone, Default)]
struct Rom {
    hash: Option<[u8; 20]>,
    size: u32,
    offset: u32,
    loadflag: String,
}

#[derive(Debug, Clone, Default)]
struct Part {
    software_name: String,
    title: String,
    slot: Option<String>,
    mapper_chip: Option<String>,
    page: Option<u8>,
    region_size: u32,
    sram_size: u32,
    roms: Vec<Rom>,
    invalid: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Hardware {
    code: u8,
    page: u8,
    reason: String,
}

impl Hardware {
    fn profile(code: u8) -> Self {
        Self {
            code,
            page: 255,
            reason: String::new(),
        }
    }
    fn unsupported(reason: impl Into<String>) -> Self {
        Self {
            code: 0,
            page: 255,
            reason: reason.into(),
        }
    }
}

#[derive(Debug, Clone)]
struct Entry {
    hardware: Hardware,
    titles: BTreeSet<String>,
}

/// Byte-exact generated payloads. The runtime table has 36-byte sorted rows.
pub struct Generated {
    pub records: Vec<u8>,
    pub strings: Vec<u8>,
    pub manifest: String,
    pub entries: usize,
    pub supported: usize,
    pub unsupported: usize,
}

fn numeric(text: &str) -> Result<u32, String> {
    if let Some(hex) = text.strip_prefix("0x") {
        u32::from_str_radix(hex, 16).map_err(|_| format!("invalid hexadecimal number {text}"))
    } else {
        text.parse()
            .map_err(|_| format!("invalid decimal number {text}"))
    }
}

fn hash(text: &str) -> Result<[u8; 20], String> {
    if text.len() != 40 || !text.is_ascii() {
        return Err("invalid SHA-1 metadata".into());
    }
    let mut output = [0; 20];
    for (byte, hex) in output.iter_mut().zip(text.as_bytes().as_chunks::<2>().0) {
        *byte = u8::from_str_radix(std::str::from_utf8(hex).map_err(|_| "invalid SHA-1")?, 16)
            .map_err(|_| "invalid SHA-1 metadata")?;
    }
    Ok(output)
}

fn parse(input: &str) -> Result<Vec<Part>, String> {
    let mut output = Vec::new();
    let mut title = String::new();
    let mut software_name = String::new();
    let mut in_description = false;
    let mut part: Option<Part> = None;
    let mut area = String::new();
    for event in xml::events(input)? {
        match event {
            Event::Start { name, attrs, empty } => {
                let attr = |name: &str| attrs.get(name).map(String::as_str);
                match name.as_str() {
                    "software" => {
                        title.clear();
                        software_name = attr("name").unwrap_or("").into();
                    }
                    "description" => in_description = true,
                    "part" => {
                        if part.is_some() {
                            return Err("nested cartridge part".into());
                        }
                        if attr("interface") == Some("msx_cart") {
                            part = Some(Part {
                                software_name: software_name.clone(),
                                title: title.clone(),
                                ..Part::default()
                            });
                        }
                    }
                    "feature" => {
                        if let Some(part) = &mut part {
                            match (attr("name"), attr("value")) {
                                (Some("slot"), Some(slot)) => {
                                    if part.slot.replace(slot.into()).is_some() {
                                        return Err("duplicate slot feature".into());
                                    }
                                }
                                (Some("start_page"), Some(page)) => {
                                    let page = u8::try_from(numeric(page)?)
                                        .map_err(|_| "invalid start page")?;
                                    if part.page.replace(page).is_some() {
                                        return Err("duplicate start page".into());
                                    }
                                }
                                (Some("mapper"), Some(_)) if part.mapper_chip.is_some() => {
                                    return Err("duplicate mapper-chip feature".into());
                                }
                                (Some("mapper"), Some(chip)) => {
                                    part.mapper_chip = Some(chip.into())
                                }
                                _ => {}
                            }
                        }
                    }
                    "dataarea" => {
                        if let Some(part) = &mut part {
                            area = attr("name").unwrap_or("").into();
                            let size = numeric(attr("size").ok_or("dataarea has no size")?)?;
                            match area.as_str() {
                                "rom" => {
                                    if part.region_size != 0 {
                                        return Err("duplicate ROM dataarea".into());
                                    }
                                    part.region_size = size;
                                }
                                "sram" => part.sram_size = size,
                                _ => {}
                            }
                        }
                    }
                    "rom" => {
                        if let Some(part) = &mut part
                            && area == "rom"
                        {
                            if part.roms.len() >= 64 {
                                return Err("too many ROM operations".into());
                            }
                            let status = attr("status").unwrap_or("");
                            if status == "nodump" {
                                part.invalid = Some("undumped ROM component".into());
                            }
                            let hash = attr("sha1").map(hash).transpose()?;
                            part.roms.push(Rom {
                                hash,
                                size: numeric(attr("size").ok_or("ROM operation has no size")?)?,
                                offset: numeric(attr("offset").unwrap_or("0"))?,
                                loadflag: attr("loadflag").unwrap_or("").into(),
                            });
                        }
                    }
                    _ => {}
                }
                if empty {
                    if name == "dataarea" {
                        area.clear();
                    }
                    if name == "part"
                        && let Some(part) = part.take()
                    {
                        output.push(part);
                    }
                    if name == "description" {
                        in_description = false;
                    }
                }
            }
            Event::Text(text) if in_description => title.push_str(&text),
            Event::End(name) => match name.as_str() {
                "description" => in_description = false,
                "dataarea" => area.clear(),
                "part" => {
                    if let Some(part) = part.take() {
                        output.push(part);
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
    if output.len() > 10_000 {
        return Err("cartridge part limit exceeded".into());
    }
    Ok(output)
}

fn valid_size(code: u8, size: u32) -> bool {
    let bank = if [5, 8, 11].contains(&code) {
        16384
    } else {
        8192
    };
    let max = match code {
        1 | 3 | 8 => 65536,
        2 => 16384,
        5 => 4194304,
        6 | 11 => 262144,
        7 => 524288,
        9 | 10 => 1048576,
        _ => 2097152,
    };
    size != 0
        && size <= max
        && size.is_multiple_of(bank)
        && (!matches!(code, 9 | 10) || size.is_power_of_two())
}

/// Only complete, exact repetition may turn a plain ROM into Mirrored.
fn repeated_full_image(part: &Part, source: &Rom) -> bool {
    if source.size == 0
        || source.offset != 0
        || !source.loadflag.is_empty()
        || !part.region_size.is_multiple_of(source.size)
    {
        return false;
    }
    let mut ranges = Vec::new();
    for rom in &part.roms {
        if rom.size != source.size
            || (rom.hash.is_none() && rom.loadflag != "reload")
            || (rom.hash.is_some() && (rom.hash != source.hash || !rom.loadflag.is_empty()))
        {
            return false;
        }
        ranges.push(rom.offset);
    }
    ranges.sort_unstable();
    ranges
        == (0..part.region_size)
            .step_by(source.size as usize)
            .collect::<Vec<_>>()
}

fn classify(part: &Part, source: &Rom) -> Hardware {
    if let Some(reason) = &part.invalid {
        return Hardware::unsupported(reason);
    }
    if source.size == 0 || source.size > 4 * 1024 * 1024 {
        return Hardware::unsupported("raw ROM size outside supported profile limits");
    }
    let slot = part.slot.as_deref().unwrap_or("rom");
    let repeated = repeated_full_image(part, source);
    if !repeated {
        return Hardware::unsupported("split, interleaved or partial ROM load layout");
    }
    let code = match slot {
        "rom" => {
            if part.region_size == 65536 && part.roms.len() > 1 && valid_size(3, source.size) {
                return Hardware::profile(3);
            }
            if part.region_size != source.size || part.roms.len() != 1 {
                return Hardware::unsupported("plain ROM has unsupported partial mirroring");
            }
            match (part.page, source.size) {
                (Some(1), 8192 | 16384 | 32768) | (Some(0), 49152 | 65536) => 1,
                (Some(2), 8192 | 16384) => 2,
                (None, 65536) => 1, // All four pages; start_page is immaterial.
                (None, _) => {
                    return Hardware {
                        code: 12,
                        page: 255,
                        reason: String::new(),
                    };
                }
                (Some(page), _) => {
                    return Hardware::unsupported(format!(
                        "unsupported fixed ROM placement: page {page}, {} bytes",
                        source.size
                    ));
                }
            }
        }
        "ascii8" => 4,
        "ascii16" => 5,
        "konami" => 6,
        "konami_scc" => 7,
        "fmpac" => 8,
        "ascii8_sram" => match part.sram_size {
            // A broad upstream slot name does not establish SRAM wiring.
            // The pinned CC0 metadata names the LZ93A13 chip explicitly.
            // Koei8 exposes writable SRAM at 4000h; our classic 8K profile
            // writes SRAM only at 8000h..BFFFh. Preserve the exact identity,
            // but do not select that incompatible profile.
            8192 if part.mapper_chip.as_deref() == Some("LZ93A13") => {
                return Hardware::unsupported(
                    "Koei 8 KiB SRAM page-1 write wiring is not implemented",
                );
            }
            // This exact pinned software record is the Wizardry variant,
            // whose SRAM-enable bit is 80h rather than the 40h implied by
            // its 512K ROM size. Do not treat supported=no as a general
            // rejection rule: it can describe MAME's implementation.
            8192 if part.software_name == "wizardry"
                && part.mapper_chip.as_deref() == Some("M60002-0125SP")
                && source.size == 524288 =>
            {
                return Hardware::unsupported("Wizardry SRAM-enable bit 80h is not implemented");
            }
            8192 => 9,
            32768 => 10,
            _ => {
                return Hardware::unsupported(format!(
                    "unsupported ASCII8 SRAM capacity: {}",
                    part.sram_size
                ));
            }
        },
        "ascii16_sram" => match part.sram_size {
            2048 => 11,
            _ => {
                return Hardware::unsupported(format!(
                    "unsupported ASCII16 SRAM capacity: {}",
                    part.sram_size
                ));
            }
        },
        _ => return Hardware::unsupported(format!("unsupported MAME cartridge board: {slot}")),
    };
    if valid_size(code, source.size) {
        Hardware::profile(code)
    } else {
        Hardware::unsupported(format!(
            "{slot} image length not supported by the exact hardware profile"
        ))
    }
}

fn pool_string(pool: &mut Vec<u8>, offsets: &mut BTreeMap<String, u32>, value: &str) -> u32 {
    if let Some(&offset) = offsets.get(value) {
        return offset;
    }
    let offset = u32::try_from(pool.len()).expect("bounded metadata string pool");
    pool.extend_from_slice(value.as_bytes());
    pool.push(0);
    offsets.insert(value.into(), offset);
    offset
}

fn build(parts: Vec<Part>) -> Result<Generated, String> {
    let part_count = parts.len();
    let mut entries: BTreeMap<([u8; 20], u32), Entry> = BTreeMap::new();
    let mut partial_parts = 0;
    for part in parts {
        if part.title.is_empty() {
            return Err("cartridge has no description".into());
        }
        let sources: Vec<_> = part.roms.iter().filter(|rom| rom.hash.is_some()).collect();
        if sources.len() != 1 {
            partial_parts += 1;
        }
        for source in &sources {
            let hardware = if sources.len() == 1 {
                classify(&part, source)
            } else {
                Hardware::unsupported(
                    "component of a multi-ROM cartridge; combined-image identity is unknown",
                )
            };
            let key = (source.hash.expect("filtered"), source.size);
            if let Some(entry) = entries.get_mut(&key) {
                if entry.hardware != hardware {
                    entry.hardware = Hardware::unsupported(
                        "conflicting authoritative hardware records for this exact image",
                    );
                }
                entry.titles.insert(part.title.clone());
            } else {
                entries.insert(
                    key,
                    Entry {
                        hardware,
                        titles: [part.title.clone()].into(),
                    },
                );
            }
        }
    }
    let mut records = Vec::new();
    let mut strings = Vec::new();
    let mut offsets = BTreeMap::new();
    let mut supported = 0;
    let mut counts: BTreeMap<u8, usize> = BTreeMap::new();
    for ((hash, size), entry) in &entries {
        let title = entry.titles.iter().cloned().collect::<Vec<_>>().join(" / ");
        let title_offset = pool_string(&mut strings, &mut offsets, &title);
        let reason_offset = pool_string(&mut strings, &mut offsets, &entry.hardware.reason);
        records.extend_from_slice(hash);
        records.extend_from_slice(&size.to_le_bytes());
        records.extend_from_slice(&title_offset.to_le_bytes());
        records.extend_from_slice(&reason_offset.to_le_bytes());
        records.extend_from_slice(&[entry.hardware.code, entry.hardware.page, 0, 0]);
        if (1..12).contains(&entry.hardware.code) {
            supported += 1;
        }
        *counts.entry(entry.hardware.code).or_default() += 1;
    }
    let unsupported = entries.len() - supported;
    let manifest = format!(
        "format=msx-mame-catalog-v1\nlicense=CC0-1.0\ncommit={MAME_COMMIT}\nmsx1_cart.xml.sha256={MSX1_SHA256}\nmsx2_cart.xml.sha256={MSX2_SHA256}\nparts={part_count}\nnon_single_rom_parts={partial_parts}\nentries={}\nsupported={supported}\nunsupported={unsupported}\nprofile_counts={counts:?}\nrecords.sha256={}\nstrings.sha256={}\n",
        entries.len(),
        digest::sha256_hex(&records),
        digest::sha256_hex(&strings)
    );
    Ok(Generated {
        records,
        strings,
        manifest,
        entries: entries.len(),
        supported,
        unsupported,
    })
}

/// Rejects every input revision except the reviewed, CC0-labelled source pair.
pub fn generate(msx1: &[u8], msx2: &[u8]) -> Result<Generated, String> {
    let mut parts = Vec::new();
    for (input, expected) in [(msx1, MSX1_SHA256), (msx2, MSX2_SHA256)] {
        if input.len() > 4 * 1024 * 1024 {
            return Err("source XML too large".into());
        }
        if digest::sha256_hex(input) != expected {
            return Err("source XML hash differs from reviewed MAME revision".into());
        }
        let text = std::str::from_utf8(input).map_err(|_| "source XML is not UTF-8")?;
        // The pinned files use a multiline comment around this declaration.
        if !text.contains("license:CC0-1.0") {
            return Err("source XML has no CC0 declaration".into());
        }
        parts.extend(parse(text)?);
    }
    build(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "1111111111111111111111111111111111111111";
    fn fixture(slot: &str, page: &str, raw: u32, region: u32, extra: &str, ram: u32) -> String {
        format!(
            "<softwarelist><software><description>T&amp;E Test</description><part interface='msx_cart'>{slot}{page}<dataarea name='rom' size='{region}'><rom size='{raw}' offset='0' sha1='{HASH}'/>{extra}</dataarea><dataarea name='sram' size='{ram}'/></part></software></softwarelist>"
        )
    }
    fn hardware(input: &str) -> Hardware {
        let parts = parse(input).unwrap();
        classify(&parts[0], &parts[0].roms[0])
    }
    fn slot(value: &str) -> String {
        format!("<feature name='slot' value='{value}'/>")
    }
    fn page(value: u8) -> String {
        format!("<feature name='start_page' value='{value}'/>")
    }

    #[test]
    fn fixed_placement_is_explicit_and_page_two_is_not_normal() {
        assert_eq!(
            hardware(&fixture("", &page(2), 16384, 16384, "", 0)).code,
            2
        );
        assert_eq!(
            hardware(&fixture("", &page(1), 32768, 32768, "", 0)).code,
            1
        );
        assert_eq!(
            hardware(&fixture("", &page(0), 49152, 49152, "", 0)).code,
            1
        );
        for (start, size) in [(0, 16384), (3, 16384), (2, 32768), (1, 49152), (2, 4096)] {
            assert_eq!(
                hardware(&fixture("", &page(start), size, size, "", 0)).code,
                0
            );
        }
        assert_eq!(hardware(&fixture("", "", 16384, 16384, "", 0)).code, 12);
    }

    #[test]
    fn sram_capacity_and_exact_family_are_not_inferred_from_rom_size() {
        for (board, ram, expected) in [
            ("ascii8_sram", 8192, 9),
            ("ascii8_sram", 32768, 10),
            ("ascii16_sram", 2048, 11),
            ("ascii8_sram", 2048, 0),
            ("ascii16_sram", 8192, 0),
            ("gamemaster2", 8192, 0),
        ] {
            assert_eq!(
                hardware(&fixture(&slot(board), "", 131072, 131072, "", ram)).code,
                expected
            );
        }
    }

    #[test]
    fn chip_and_verified_board_variant_prevent_incompatible_sram_selection() {
        let classic = format!(
            "{}<feature name='mapper' value='M60002-0125SP'/>",
            slot("ascii8_sram")
        );
        let koei = format!(
            "{}<feature name='mapper' value='LZ93A13'/>",
            slot("ascii8_sram")
        );
        assert_eq!(
            hardware(&fixture(&classic, "", 524288, 524288, "", 8192)).code,
            9
        );
        assert_eq!(
            hardware(&fixture(&koei, "", 524288, 524288, "", 8192)).code,
            0
        );
        assert_eq!(
            hardware(&fixture(&koei, "", 524288, 524288, "", 32768)).code,
            10
        );
        let wizardry = fixture(&classic, "", 524288, 524288, "", 8192)
            .replace("<software>", "<software name='wizardry' supported='no'>");
        assert_eq!(hardware(&wizardry).code, 0);
        // Unrelated supported=no records keep their documented hardware.
        let unrelated = fixture(&classic, "", 524288, 524288, "", 8192)
            .replace("<software>", "<software name='other' supported='no'>");
        assert_eq!(hardware(&unrelated).code, 9);
    }

    #[test]
    fn only_complete_contiguous_reloads_can_be_mirrored() {
        let extra = "<rom size='16384' offset='16384' loadflag='reload'/><rom size='16384' offset='32768' loadflag='reload'/><rom size='16384' offset='49152' loadflag='reload'/>";
        assert_eq!(hardware(&fixture("", "", 16384, 65536, extra, 0)).code, 3);
        for extra in [
            "<rom size='16384' offset='16384' loadflag='fill'/>",
            "<rom size='16384' offset='0' loadflag='reload'/>",
            "",
        ] {
            assert_eq!(hardware(&fixture("", "", 16384, 65536, extra, 0)).code, 0);
        }
        assert_eq!(
            hardware(&fixture(
                "",
                &page(0),
                16384,
                32768,
                "<rom size='16384' offset='16384' loadflag='reload'/>",
                0
            ))
            .code,
            0
        );
    }

    #[test]
    fn conflicting_hardware_and_component_hashes_block_fallback() {
        let first = parse(&fixture(&slot("ascii8"), "", 131072, 131072, "", 0)).unwrap();
        let second = parse(&fixture(&slot("ascii16"), "", 131072, 131072, "", 0)).unwrap();
        let generated = build([first.clone(), second.clone()].concat()).unwrap();
        let reversed = build([second, first].concat()).unwrap();
        assert_eq!(generated.records, reversed.records);
        assert_eq!(generated.strings, reversed.strings);
        assert_eq!(generated.records[32], 0);
        let multiple = fixture(
            &slot("ascii8"),
            "",
            131072,
            262144,
            &format!("<rom size='131072' offset='131072' sha1='{HASH}'/>"),
            0,
        );
        assert_eq!(build(parse(&multiple).unwrap()).unwrap().records[32], 0);
    }

    #[test]
    fn unknown_or_changed_source_is_rejected_before_generation() {
        assert!(generate(b"<!-- license:CC0-1.0 -->", b"").is_err());
        assert!(numeric("-1").is_err());
        assert_eq!(numeric("0x8000").unwrap(), 32768);
        assert!(hash("xyz").is_err());
    }
}
