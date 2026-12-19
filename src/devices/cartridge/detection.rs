//! Exact verified content identities, an offline CC0 mapper catalog, then
//! conservative byte-only structural identification. Absence of SRAM
//! instructions cannot establish SRAM capacity.
//!
//! Format facts: MSXgl's `ROM type signature` specification (offsets 10h and
//! 4010h), https://aoineko.org/msxgl/index.php?title=ROM_type_signature .
//! Register address facts: https://www.msx.org/wiki/MegaROM_Mappers . FM-PAC's
//! PAC2/OPLL marker is documented by MSX Datapack §3.1.3, table 7.21:
//! https://map.grauw.nl/resources/datapack/Vol2-3.1MSX-MUSICHardware.pdf .
//! These factual identifiers are independently implemented. The CC0 catalog
//! contains metadata, with no ROM bytes or external emulator implementation.
use super::{
    MapperKind,
    catalog::{CatalogMapper, CatalogMatch, lookup_rom},
};
use crate::diagnostics::digest::sha256_hex;
use std::collections::{BTreeSet, VecDeque};

/// Maximum accepted ROM length, matching the largest explicit core profile.
/// Oversized inputs are rejected before examining their contents.
pub const MAX_DETECTION_ROM_BYTES: usize = 4 * 1024 * 1024;
const MAX_CODE_INSTRUCTIONS: usize = 16_384;
const MAX_PENDING_BRANCHES: usize = 4096;
const MAX_PREFIXES: usize = 16;

// Exact content identities verified against the user's read-only assets.
// No ROM bytes or copied software database are distributed here.
// SHA1/title/board corroboration: openMSX softwaredb.xml (matching exact dumps),
// and MAME's CC0 hash/msx2_cart.xml (Sangokushi II board/SRAM chip).
// Genuine FM-PAC SHA1 corroboration: https://openmsx.org/manual/setup.html .
// The Library conversions were independently booted through the Rust
// session with Sony BIOS and FM-PAC; their title and active-stage screens were
// checked. They do not identify other versions sharing the same title.
// The 160 KiB Metal Gear translation also selects bank 10h at A000h during
// INIT and switches 6000h/8000h/A000h, confirming the non-SCC Konami wiring.
const KNOWN_ROMS: [(&str, &str, MapperKind); 17] = [
    (
        "3cfe44646b69a622656b96305f1b975f48ca018839f7946895f7a1352d9720aa",
        "FM-PAC (Panasonic, 64 KiB startup ROM)",
        MapperKind::FmPac,
    ),
    (
        "eff7c341f1181892fcda40c2d08838a7e4bdcdac838acf16de89825b736e39e0",
        "Digital Invader (Aburi6800, 2025)",
        MapperKind::Normal,
    ),
    (
        "cfcab1d748935f87f0fb5c2a17f5bbc7977449a505bf344cddac87e159392e32",
        "4GRAVITY! (Marco Spedaletti, 2024, 32 KiB original)",
        MapperKind::Normal,
    ),
    (
        "d8442d2c08958f0bc9be7d2078e3cf07224e1ec3493ddce3215ed8df2bd37b1f",
        "1942 (MSX2, GoodMSX9 dump)",
        MapperKind::Ascii8,
    ),
    (
        "6f27eabc1cd7470ba84be93a27461c1d8b26113f6b317a425e2ce6d0cb8d6d7a",
        "Ghostly Manor (9958 Crew, 2022)",
        MapperKind::Ascii8,
    ),
    (
        "f37f768926dd6800d6112505c16ba1244b8a0979d90b325860c1043fc2da476f",
        "Aleste (English translation, Konami conversion)",
        MapperKind::Konami,
    ),
    (
        "02cb912e63dec81cccc4e416211077a5189da66fd4c73d94247735aee9a44aa0",
        "Lode Runner + (ASCII8 ROM conversion)",
        MapperKind::Ascii8,
    ),
    (
        "51475af0f566c37ede30981ade8ac638dca1d30b30690250f9c03ac37699d9e3",
        "R-Type (smooth-scroll/MSX-AUDIO patch, ASCII16 conversion)",
        MapperKind::Ascii16,
    ),
    (
        "4ea1e183467abe094df88901fc5dc70f0df5c1fc424de19f212692001bd5ad43",
        "Aleste 2 (large SCC ROM conversion)",
        MapperKind::KonamiSccExtended,
    ),
    (
        "90e5c69561721a44f2ae85f3cd5063925441f61bc3632dbdbc8504708a9d8de9",
        "Firebird (SCC conversion)",
        MapperKind::KonamiScc,
    ),
    (
        "c7f138f16ddb8c8bf7af2fbd136c1f949ab95c375205375a3509d8ad32e00d93",
        "King's Valley II (MSX2)",
        MapperKind::KonamiScc,
    ),
    (
        "399447d8012035b5a97dd3aec235a8e7d03b8da499196b6f047e1c7290a35760",
        "Metal Gear",
        MapperKind::Konami,
    ),
    (
        "89cfeee7d990a6bed050dcffa12ddff179e1632f13450247ee8860587adec6f4",
        "Metal Gear (Nekura_Hoka English translation v1.995c, 160 KiB)",
        MapperKind::Konami,
    ),
    (
        "84426787217ea263bb1908744ed96d9293e22ec6470eaa9d2f159595a1192979",
        "Vampire Killer (512 KiB Smooth/Hotfix2 SCC conversion)",
        MapperKind::KonamiScc,
    ),
    (
        "ccabee7715425a0583db4ac7933bad7973447eaf07919c4ad84589df1d54518d",
        "Metal Gear 2 - Solid Snake",
        MapperKind::KonamiScc,
    ),
    (
        "058f5768ad39a74dafc2dd4e3d7558b82117aee0b6735a02be379f1018694dc9",
        "Space Manbow",
        MapperKind::KonamiScc,
    ),
    (
        "5d881f0aaafb4c385546934c5003cf79251bf2fe4c3c470021b71ee0bfa96a9d",
        "Sangokushi II (Koei, 32 KB SRAM)",
        MapperKind::Ascii8Sram32,
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectionConfidence {
    /// An exact verified content identity, declared format marker, or several
    /// distinct reachable bank registers. Evidence describes which applies.
    High,
    /// A coherent plain-ROM startup routine or bounded linked BASIC program.
    Medium,
    /// Incomplete code or overlapping mapper-family evidence.
    Low,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectionDecision {
    Automatic(MapperKind),
    NeedsChoice,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectionReport {
    pub decision: DetectionDecision,
    pub suggested: Option<MapperKind>,
    pub confidence: DetectionConfidence,
    /// Ordered, duplicate-free, size-valid explicit profiles. Empty means no
    /// supported automatic interpretation, rather than a safe default mapper.
    pub candidates: Vec<MapperKind>,
    pub evidence: Vec<String>,
    pub unsupported: Option<String>,
}

impl DetectionReport {
    fn choose(candidates: Vec<MapperKind>, evidence: Vec<String>) -> Self {
        Self {
            decision: DetectionDecision::NeedsChoice,
            suggested: None,
            confidence: DetectionConfidence::Unknown,
            candidates,
            evidence,
            unsupported: None,
        }
    }

    fn automatic(kind: MapperKind, confidence: DetectionConfidence, evidence: Vec<String>) -> Self {
        Self {
            decision: DetectionDecision::Automatic(kind),
            suggested: Some(kind),
            confidence,
            candidates: vec![kind],
            evidence,
            unsupported: None,
        }
    }
}

/// A host-supplied match from an exact-content metadata source. The caller
/// must establish the content identity; this hook never accesses the host.
#[derive(Debug, Clone, Copy)]
pub struct RomMetadata<'a> {
    pub title: &'a str,
    pub source: &'a str,
    pub mapper: MetadataMapper<'a>,
}

#[derive(Debug, Clone, Copy)]
pub enum MetadataMapper<'a> {
    Profile(MapperKind),
    Unsupported(&'a str),
}

/// Historical catalog content identifier; not an authentication primitive.
pub fn rom_sha1(rom: &[u8]) -> [u8; 20] {
    super::sha1::sha1(rom)
}

/// Inspect a ROM without executing it, changing bytes or accessing the host.
/// Exact metadata precedes bounded linked-BASIC and first-mapping code
/// inspection. Unreached literal bytes never become mapper opcodes.
pub fn detect_rom(rom: &[u8]) -> DetectionReport {
    detect_rom_with_metadata(rom, None)
}

/// Verified identities outrank grounded physical exclusions, then host metadata.
/// Unsupported identities block subsequent catalog/structural guessing.
pub fn detect_rom_with_metadata(rom: &[u8], metadata: Option<RomMetadata<'_>>) -> DetectionReport {
    let compatible: Vec<_> = MapperKind::ALL
        .into_iter()
        .filter(|kind| !kind.is_sound_cartridge())
        .filter(|kind| kind.validate_size(rom.len()).is_ok())
        .collect();
    if rom.len() > MAX_DETECTION_ROM_BYTES || compatible.is_empty() {
        let reason = format!(
            "ROM length {} is unsupported; profiles require whole 8/16 KB banks, at most {} bytes",
            rom.len(),
            MAX_DETECTION_ROM_BYTES,
        );
        let mut report = DetectionReport::choose(Vec::new(), vec![reason.clone()]);
        report.unsupported = Some(reason);
        return report;
    }

    let identity = sha256_hex(rom);
    if let Some((_, title, kind)) = KNOWN_ROMS.iter().find(|(hash, _, _)| *hash == identity)
        && kind.validate_size(rom.len()).is_ok()
    {
        return DetectionReport::automatic(
            *kind,
            DetectionConfidence::High,
            vec![
                format!("Known content identity: {title}; profile {kind}"),
                format!("SHA-256 {identity}; exact content identity and Rust/Sony BIOS validation"),
            ],
        );
    }

    if let Some(report) = metadata_report(rom.len(), metadata, lookup_rom(rom)) {
        return report;
    }
    if let Some(report) = declared_format(rom) {
        return report;
    }
    if let Some(report) = basic_page2(rom, &compatible) {
        return report;
    }

    let mut writes = BTreeSet::new();
    let mut normal = false;
    let mut mirrored = false;
    let mut coherent_headers = 0;
    let mut inspected = 0;
    let mut incomplete = false;
    // Normal images >32 KB are explicitly placed at address 0000h. A header
    // at file offset zero therefore cannot be mistaken for a 4000h header.
    let origin = if rom.len() <= 32768 || rom.len() > 65536 {
        0x4000
    } else {
        0
    };
    for header in [0, 0x4000] {
        if !valid_header(rom, header) {
            continue;
        }
        let visible = origin + header;
        if [0x4000, 0x8000].contains(&visible) {
            let code = inspect_code(rom, header, origin);
            inspected += code.instructions;
            incomplete |= code.incomplete;
            writes.extend(code.writes.iter().copied());
            if code.coherent() {
                coherent_headers += 1;
                normal |= MapperKind::Normal.validate_size(rom.len()).is_ok();
            }
        }
        // An 8 KB Normal ROM repeats inside its 16 KB page; an INIT in its
        // second half must inspect the same physical bytes, not nonexistent
        // bytes after the dump.
        if header == 0 && rom.len() == 8192 {
            let code = inspect_code(rom, header, 0x6000);
            inspected += code.instructions;
            writes.extend(code.writes.iter().copied());
            normal |= code.coherent();
        }
        // Small page-2 entry points cannot be loaded with fixed Normal's
        // page-1 placement, but the explicitly mirrored profile supplies them.
        if header == 0 && rom.len() <= 16384 {
            let code = inspect_code(rom, header, 0x8000);
            inspected += code.instructions;
            writes.extend(code.writes.iter().copied());
            mirrored |= code.coherent();
        }
    }

    let mut evidence = vec![format!("ROM length: {} bytes", rom.len())];
    if inspected != 0 {
        evidence.push(format!(
            "Inspected {inspected} reachable startup instructions; {} distinct direct ROM-window stores",
            writes.len(),
        ));
    }
    if incomplete {
        evidence.push(
            "Startup graph has an indirect, unmapped, overlapping or bounded-out path".into(),
        );
    }
    if !writes.is_empty() {
        let addresses = writes
            .iter()
            .take(12)
            .map(|address| format!("{address:04X}h"))
            .collect::<Vec<_>>()
            .join(", ");
        evidence.push(format!(
            "Reachable direct ROM-window store destinations: {addresses}"
        ));
        return classify_writes(
            rom.len(),
            writes,
            compatible,
            evidence,
            !incomplete && coherent_headers != 0,
        );
    }
    if normal && !incomplete {
        evidence.push(format!(
            "Coherent AB header and entry point in conventional fixed placement ({coherent_headers} startup headers)"
        ));
        return DetectionReport::automatic(
            MapperKind::Normal,
            DetectionConfidence::Medium,
            evidence,
        );
    }
    if mirrored && !normal {
        evidence.push("Small AB image has a coherent page-2 entry requiring mirroring instead of fixed page-1 placement".into());
        return DetectionReport::automatic(
            MapperKind::Mirrored,
            DetectionConfidence::Medium,
            evidence,
        );
    }
    evidence.push("No sufficiently coherent header/code or declared mapper identity; size alone does not identify a board".into());
    DetectionReport::choose(compatible, evidence)
}

fn metadata_report(
    size: usize,
    metadata: Option<RomMetadata<'_>>,
    catalog: Option<CatalogMatch>,
) -> Option<DetectionReport> {
    if let Some(found) = catalog
        && matches!(
            found.mapper,
            CatalogMapper::UnsupportedHardware(_)
                | CatalogMapper::Profile(MapperKind::KoeiSram8 | MapperKind::WizardrySram8)
        )
    {
        return Some(catalog_report(found));
    }
    if let Some(metadata) = metadata {
        let mut evidence = vec![format!(
            "{} exact content identity: {}",
            metadata.source, metadata.title
        )];
        let selected = match metadata.mapper {
            MetadataMapper::Profile(kind) => kind
                .validate_size(size)
                .map(|()| kind)
                .map_err(|error| error.to_string()),
            MetadataMapper::Unsupported(reason) => Err(reason.to_owned()),
        };
        return Some(match selected {
            Ok(kind) => {
                evidence.push(format!("Documented cartridge profile: {kind}"));
                DetectionReport::automatic(kind, DetectionConfidence::High, evidence)
            }
            Err(reason) => {
                evidence.push(format!("Known cartridge layout is unsupported: {reason}"));
                let mut report = DetectionReport::choose(Vec::new(), evidence);
                report.confidence = DetectionConfidence::High;
                report.unsupported = Some(reason);
                report
            }
        });
    }
    catalog.map(catalog_report)
}

fn catalog_report(found: CatalogMatch) -> DetectionReport {
    let size = found.rom_bytes as usize;
    let selected = match found.mapper {
        CatalogMapper::Profile(kind) => Ok(kind),
        CatalogMapper::Plain { start_page } => match (start_page, size) {
            (Some(1), 8192 | 16384 | 32768) | (Some(0), 49152 | 65536) => Ok(MapperKind::Normal),
            (Some(2), 8192 | 16384) => Ok(MapperKind::Page2),
            (None, _) => Err("plain-ROM placement is not specified by the catalog".to_owned()),
            (Some(page), _) => Err(format!(
                "plain-ROM placement at page {page} with {size} bytes is not implemented"
            )),
        },
        CatalogMapper::Unsupported(reason) | CatalogMapper::UnsupportedHardware(reason) => {
            Err(reason.to_owned())
        }
    }
    .and_then(|kind| {
        kind.validate_size(size)
            .map(|()| kind)
            .map_err(|error| format!("catalog profile is incompatible with the raw image: {error}"))
    });
    let mut evidence = vec![format!(
        "MAME CC0 catalog exact SHA-1 and byte-length identity: {} ({size} bytes)",
        found.title
    )];
    match selected {
        Ok(kind) => {
            evidence.push(format!("Documented cartridge profile: {kind}"));
            DetectionReport::automatic(kind, DetectionConfidence::High, evidence)
        }
        Err(reason) => {
            evidence.push(format!("Known cartridge layout is unsupported: {reason}"));
            let mut report = DetectionReport::choose(Vec::new(), evidence);
            report.confidence = DetectionConfidence::High;
            report.unsupported = Some(reason);
            report
        }
    }
}

fn valid_header(rom: &[u8], offset: usize) -> bool {
    rom.get(offset..offset + 16)
        .is_some_and(|header| header[..2] == *b"AB" && header[10..16].iter().all(|byte| *byte == 0))
}

/// BASIC cartridges use TEXT, not a machine-code INIT entry. The TEXT address
/// names a leading zero followed by linked tokenized lines. This validates
/// placement and the complete bounded line chain; token bytes are never fed
/// to the Z80 instruction classifier. See MSX2 Technical Handbook chapter5 §7:
/// https://konamiman.github.io/MSX2-Technical-Handbook/md/Chapter5b.html
fn basic_page2(rom: &[u8], compatible: &[MapperKind]) -> Option<DetectionReport> {
    if rom.len() > 16384 || rom.get(..2) != Some(b"AB") {
        return None;
    }
    let text = u16::from_le_bytes([rom[8], rom[9]]);
    if text == 0 {
        return None;
    }
    let checked = validate_basic_lines(rom, text);
    Some(match checked {
        Ok(lines) => DetectionReport::automatic(
            MapperKind::Page2,
            DetectionConfidence::Medium,
            vec![format!(
                "BASIC-only AB header, TEXT={text:04X}h; {lines} bounded linked lines; fixed page2 ROM"
            )],
        ),
        Err(reason) => {
            let mut report = DetectionReport::choose(
                compatible.to_vec(),
                vec![format!("BASIC cartridge header rejected: {reason}")],
            );
            report.confidence = DetectionConfidence::Low;
            report
        }
    })
}

fn validate_basic_lines(rom: &[u8], text: u16) -> Result<usize, &'static str> {
    if !matches!(rom.len(), 8192 | 16384) {
        return Err("BASIC page2 image must be 8 or 16 KiB");
    }
    if rom[2..8].iter().any(|&byte| byte != 0) {
        return Err("mixed BASIC and machine-code entrypoints");
    }
    if rom[10..16].iter().any(|&byte| byte != 0) {
        return Err("nonzero reserved BASIC header bytes");
    }
    if !(0x8010..0xc000).contains(&text) {
        return Err("TEXT is outside page2 program space");
    }
    let start = usize::from(text - 0x8000) % rom.len();
    if start < 16 || rom[start] != 0 {
        return Err("TEXT does not name a leading zero after the header");
    }
    // An 8K image repeats within page2, but a linked program must fit inside
    // one physical copy rather than following its header again after a wrap.
    let origin = u32::from(text) - start as u32;
    let end = origin + rom.len() as u32;
    let mut cursor = u32::from(text) + 1;
    let mut previous = None;
    for lines in 0..rom.len() / 5 {
        let offset = (cursor - origin) as usize;
        let Some(pointer) = rom.get(offset..offset + 2) else {
            return Err("truncated linked-line pointer");
        };
        let next = u32::from(u16::from_le_bytes([pointer[0], pointer[1]]));
        if next == 0 {
            return if lines == 0 {
                Err("empty BASIC program")
            } else {
                Ok(lines)
            };
        }
        if next < cursor + 5 || next + 2 > end {
            return Err("line pointer is backward, cyclic, overlapping or outside the ROM");
        }
        let number = u16::from_le_bytes([rom[offset + 2], rom[offset + 3]]);
        if previous.is_some_and(|previous| number <= previous) {
            return Err("line numbers do not increase");
        }
        if rom[(next - origin) as usize - 1] != 0 {
            return Err("line has no terminating zero before the next record");
        }
        previous = Some(number);
        cursor = next;
    }
    Err("BASIC line budget exhausted")
}

fn declared_format(rom: &[u8]) -> Option<DetectionReport> {
    let mut declared = Vec::new();
    let mut failures = Vec::new();
    for offset in [0, 0x4000] {
        if rom.get(offset..offset + 2) != Some(b"AB") {
            continue;
        }
        if rom.get(offset + 0x18..offset + 0x20) == Some(b"PAC2OPLL") {
            if MapperKind::FmPac.validate_size(rom.len()).is_ok() && offset == 0 {
                declared.push((
                    MapperKind::FmPac,
                    "FM-PAC PAC2OPLL identification at 0018h".into(),
                ));
            } else {
                failures.push("FM-PAC marker has unsupported ROM length or placement".into());
            }
        }
        let Some(marker) = rom.get(offset + 16..offset + 24) else {
            continue;
        };
        let named = match marker {
            b"ROM_ASC8" => Some(MapperKind::Ascii8),
            b"ROM_AS16" => Some(MapperKind::Ascii16),
            b"ROM_KON4" => Some(MapperKind::Konami),
            b"ROM_KON5" => Some(MapperKind::KonamiScc),
            b"ROM_16P1" if rom.len() == 16384 && offset == 0 => Some(MapperKind::Normal),
            b"ROM_16P2" if rom.len() == 16384 && offset == 0 => Some(MapperKind::Page2),
            b"ROM_32P1" if rom.len() == 32768 => Some(MapperKind::Normal),
            b"ROM_48P0" if rom.len() == 49152 && offset == 0x4000 => Some(MapperKind::Normal),
            b"ROM_64P0" if rom.len() == 65536 && offset == 0x4000 => Some(MapperKind::Normal),
            b"ASCII16X" | b"ROM_NEO8" | b"ROM_NE16" | b"ROM_YAM8" | b"ROM_PSCC" | b"ROM_16P0"
            | b"ROM_16P2" | b"ROM_16P3" | b"ROM_32P0" | b"ROM_32P2" | b"ROM_48P1" | b"ROM_16P1"
            | b"ROM_32P1" | b"ROM_48P0" | b"ROM_64P0" => {
                failures.push(format!(
                    "Declared format {} has unsupported hardware, size or fixed placement",
                    String::from_utf8_lossy(marker)
                ));
                None
            }
            _ => None,
        };
        if let Some(kind) = named {
            let ascii_header =
                !matches!(kind, MapperKind::Ascii8 | MapperKind::Ascii16) || offset == 0;
            if kind.validate_size(rom.len()).is_ok() && ascii_header {
                declared.push((
                    kind,
                    format!(
                        "Declared {} format at file offset {:04X}h",
                        String::from_utf8_lossy(marker),
                        offset + 16
                    ),
                ));
            } else {
                failures.push(format!(
                    "Declared {kind} does not support {} bytes at this header placement",
                    rom.len()
                ));
            }
        }
    }
    let mut candidates = Vec::new();
    for (kind, _) in &declared {
        if !candidates.contains(kind) {
            candidates.push(*kind);
        }
    }
    if failures.is_empty() && candidates.len() == 1 {
        return Some(DetectionReport::automatic(
            candidates[0],
            DetectionConfidence::High,
            declared.into_iter().map(|(_, reason)| reason).collect(),
        ));
    }
    if !failures.is_empty() || candidates.len() > 1 {
        let mut evidence: Vec<_> = declared.into_iter().map(|(_, reason)| reason).collect();
        if candidates.len() > 1 {
            failures.push("Conflicting declared mapper identities".into());
        }
        evidence.extend(failures.clone());
        let mut report = DetectionReport::choose(candidates, evidence);
        report.unsupported = Some(failures.join("; "));
        return Some(report);
    }
    None
}

fn classify_writes(
    size: usize,
    writes: BTreeSet<u16>,
    compatible: Vec<MapperKind>,
    mut evidence: Vec<String>,
    complete_startup: bool,
) -> DetectionReport {
    let region = |start, end| writes.range(start..=end).next().is_some();
    let scc = [
        region(0x5000, 0x57ff),
        region(0x9000, 0x97ff),
        region(0xb000, 0xb7ff),
    ]
    .into_iter()
    .filter(|hit| *hit)
    .count();
    let konami = [
        region(0x6000, 0x7fff),
        region(0x8000, 0x9fff),
        region(0xa000, 0xbfff),
    ]
    .into_iter()
    .filter(|hit| *hit)
    .count();
    let ascii8 = region(0x6800, 0x6fff) && region(0x7800, 0x7fff);
    let ascii16 = region(0x6000, 0x67ff) && region(0x7000, 0x77ff);
    let non_scc = writes.iter().any(|address| !matches!(address, 0x5000..=0x57ff | 0x7000..=0x77ff | 0x9000..=0x97ff | 0xb000..=0xb7ff | 0x9800..=0x9fff));
    let non_konami = region(0x4000, 0x5fff);
    if complete_startup && scc == 3 && !non_scc && MapperKind::KonamiScc.validate_size(size).is_ok()
    {
        evidence.push(
            "Three distinct reachable Konami SCC bank-register windows; no incompatible stores"
                .into(),
        );
        return DetectionReport::automatic(
            MapperKind::KonamiScc,
            DetectionConfidence::High,
            evidence,
        );
    }
    if complete_startup
        && konami == 3
        && !non_konami
        && scc == 0
        && !ascii8
        && MapperKind::Konami.validate_size(size).is_ok()
    {
        evidence.push("Three distinct reachable Konami bank-register windows; fixed first bank is not written".into());
        return DetectionReport::automatic(MapperKind::Konami, DetectionConfidence::High, evidence);
    }
    let mut candidates = Vec::new();
    if ascii8 || ascii16 {
        let families: &[MapperKind] = if ascii8 {
            &[
                MapperKind::Ascii8,
                MapperKind::Ascii8Sram2,
                MapperKind::Ascii8Sram8,
                MapperKind::Ascii8Sram32,
            ]
        } else {
            &[
                MapperKind::Ascii16,
                MapperKind::Ascii16Sram2,
                MapperKind::Ascii16Sram8,
                MapperKind::Ascii8,
                MapperKind::Ascii8Sram2,
                MapperKind::Ascii8Sram8,
                MapperKind::Ascii8Sram32,
            ]
        };
        candidates.extend(
            families
                .iter()
                .copied()
                .filter(|kind| kind.validate_size(size).is_ok()),
        );
        evidence.push("ASCII register-family evidence cannot establish SRAM presence or distinguish 2 KB from 8 KB SRAM".into());
    }
    if scc > 0
        && compatible.contains(&MapperKind::KonamiScc)
        && !candidates.contains(&MapperKind::KonamiScc)
    {
        candidates.push(MapperKind::KonamiScc);
    }
    if candidates.is_empty() {
        candidates = compatible;
    }
    evidence.push(
        "Overlapping or insufficient bank-write evidence; choose an explicit hardware profile"
            .into(),
    );
    let mut report = DetectionReport::choose(candidates, evidence);
    report.confidence = DetectionConfidence::Low;
    report.suggested = if ascii8 {
        Some(MapperKind::Ascii8)
    } else if ascii16 {
        Some(MapperKind::Ascii16)
    } else {
        None
    };
    report.suggested = report
        .suggested
        .filter(|kind| report.candidates.contains(kind));
    report
}

#[derive(Default)]
struct CodeEvidence {
    instructions: usize,
    meaningful: usize,
    ended: bool,
    incomplete: bool,
    writes: BTreeSet<u16>,
}
impl CodeEvidence {
    fn coherent(&self) -> bool {
        self.instructions != 0 && self.meaningful != 0 && self.ended && !self.incomplete
    }
}

/// Follow only statically reachable instructions in a proposed initial map.
/// Calls outside ROM can return normally; unmapped jumps and indirect control
/// flow explicitly make the graph incomplete. Bank changes are not simulated.
fn inspect_code(rom: &[u8], header: usize, origin: usize) -> CodeEvidence {
    let mut result = CodeEvidence::default();
    let length = rom.len().min(0xc000usize.saturating_sub(origin));
    let mapped = |address: u16| {
        usize::from(address)
            .checked_sub(origin)
            .filter(|offset| *offset < length)
    };
    let mut pending = VecDeque::new();
    // INIT, CALL and DEVICE are code pointers; the BASIC text pointer is not.
    for field in [2, 4, 6] {
        let address = u16::from_le_bytes([rom[header + field], rom[header + field + 1]]);
        if address != 0 {
            if let Some(offset) =
                mapped(address).filter(|offset| !(*offset >= header && *offset < header + 16))
            {
                pending.push_back(offset);
            } else {
                result.incomplete = true;
            }
        }
    }
    if pending.is_empty() {
        return result;
    }
    let mut owners = vec![usize::MAX; length];
    let mut visited = vec![false; length];
    while let Some(mut pc) = pending.pop_front() {
        loop {
            if pc >= length || result.instructions >= MAX_CODE_INSTRUCTIONS {
                result.incomplete = true;
                break;
            }
            if visited[pc] {
                result.ended = true;
                break;
            }
            let Some((opcode_at, size)) = instruction(rom, pc) else {
                result.incomplete = true;
                break;
            };
            if pc + size > length
                || owners[pc..pc + size]
                    .iter()
                    .any(|owner| *owner != usize::MAX && *owner != pc)
            {
                result.incomplete = true;
                break;
            }
            owners[pc..pc + size].fill(pc);
            visited[pc] = true;
            result.instructions += 1;
            let opcode = rom[opcode_at];
            result.meaningful += usize::from(!matches!(opcode, 0x00 | 0xff));
            if matches!(opcode, 0x22 | 0x32) || opcode == 0xed && rom[opcode_at + 1] & 0xcf == 0x43
            {
                let operand_at = opcode_at + 1 + usize::from(opcode == 0xed);
                let address = u16::from_le_bytes([rom[operand_at], rom[operand_at + 1]]);
                if (0x4000..0xc000).contains(&address) {
                    result.writes.insert(address);
                }
            }
            // Without register data flow an indirect store could select a
            // mapper bank. It cannot justify a plain-ROM or bank-family
            // automatic result by silently assuming its destination is RAM.
            let indirect_store = matches!(opcode, 0x02 | 0x12 | 0x34..=0x36 | 0x70..=0x75 | 0x77)
                || opcode == 0xed
                    && matches!(
                        rom[opcode_at + 1],
                        0x67 | 0x6f | 0xa0 | 0xa2 | 0xa8 | 0xaa | 0xb0 | 0xb2 | 0xb8 | 0xba
                    )
                || opcode == 0xcb && {
                    let indexed = opcode_at != pc;
                    let operation = rom[opcode_at + if indexed { 2 } else { 1 }];
                    operation >> 6 != 1 && (indexed || operation & 7 == 6)
                };
            result.incomplete |= indirect_store;
            let next = pc + size;
            let mut branch = None;
            let mut stop = false;
            match opcode {
                0xc9 => {
                    result.ended = true;
                    stop = true;
                }
                0xe9 => {
                    result.incomplete = true;
                    stop = true;
                }
                0xc3 | 0xc2 | 0xca | 0xd2 | 0xda | 0xe2 | 0xea | 0xf2 | 0xfa | 0xcd | 0xc4
                | 0xcc | 0xd4 | 0xdc | 0xe4 | 0xec | 0xf4 | 0xfc => {
                    let address = u16::from_le_bytes([rom[opcode_at + 1], rom[opcode_at + 2]]);
                    branch = mapped(address);
                    let call = opcode == 0xcd || opcode & 0xc7 == 0xc4;
                    if branch.is_none() && (!call || address >= 0x4000) {
                        result.incomplete = true;
                    }
                    stop = opcode == 0xc3;
                }
                0x10 | 0x18 | 0x20 | 0x28 | 0x30 | 0x38 => {
                    let address = ((origin + next) as u16)
                        .wrapping_add_signed(i16::from(rom[opcode_at + 1] as i8));
                    branch = mapped(address);
                    if branch.is_none() {
                        result.incomplete = true;
                    }
                    stop = opcode == 0x18;
                }
                0xed if rom[opcode_at + 1] & 0xc7 == 0x45 => {
                    result.ended = true;
                    stop = true;
                }
                // Slot-call RSTs can be followed by inline operands, so a
                // linear fallthrough cannot establish a complete graph.
                opcode if opcode & 0xc7 == 0xc7 => {
                    result.incomplete = true;
                    stop = true;
                }
                _ => {}
            }
            if let Some(target) = branch {
                if pending.len() < MAX_PENDING_BRANCHES {
                    pending.push_back(target);
                } else {
                    result.incomplete = true;
                }
            }
            if stop {
                break;
            }
            pc = next;
        }
    }
    result
}

/// Z80 instruction framing only. Prefixes cannot expose operand bytes as
/// apparent stores, and arbitrary DD/FD chains consume a fixed bounded budget.
fn instruction(rom: &[u8], pc: usize) -> Option<(usize, usize)> {
    let mut at = pc;
    let mut indexed = false;
    while matches!(rom.get(at), Some(0xdd | 0xfd)) {
        indexed = true;
        at += 1;
        if at - pc > MAX_PREFIXES {
            return None;
        }
    }
    let opcode = *rom.get(at)?;
    let bytes = match opcode {
        0xcb => {
            if indexed {
                3
            } else {
                2
            }
        }
        0xed => {
            if *rom.get(at + 1)? & 0xc7 == 0x43 {
                4
            } else {
                2
            }
        }
        0x01 | 0x11 | 0x21 | 0x31 | 0x22 | 0x2a | 0x32 | 0x3a | 0xc2 | 0xca | 0xd2 | 0xda
        | 0xe2 | 0xea | 0xf2 | 0xfa | 0xc3 | 0xc4 | 0xcc | 0xd4 | 0xdc | 0xe4 | 0xec | 0xf4
        | 0xfc | 0xcd => 3,
        0x06 | 0x0e | 0x16 | 0x1e | 0x26 | 0x2e | 0x36 | 0x3e | 0x10 | 0x18 | 0x20 | 0x28
        | 0x30 | 0x38 | 0xc6 | 0xce | 0xd6 | 0xde | 0xe6 | 0xee | 0xf6 | 0xfe | 0xd3 | 0xdb => 2,
        _ => 1,
    };
    let displacement = indexed
        && (matches!(opcode, 0x34..=0x36)
            || (0x40..=0x7f).contains(&opcode)
                && opcode != 0x76
                && (opcode & 7 == 6 || opcode >> 3 & 7 == 6)
            || (0x80..=0xbf).contains(&opcode) && opcode & 7 == 6);
    let size = at - pc + bytes + usize::from(displacement);
    rom.get(pc..pc.checked_add(size)?)?;
    Some((at, size))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_wiring_exclusions_outrank_coarse_external_aliases_but_soft_catalog_limits_do_not() {
        let external = RomMetadata {
            title: "Old database SRAM alias",
            source: "Local database",
            mapper: MetadataMapper::Profile(MapperKind::Ascii8Sram8),
        };
        let physical = CatalogMatch {
            title: "Grounded board fixture",
            rom_bytes: 262144,
            mapper: CatalogMapper::UnsupportedHardware("page-1 SRAM write wiring is absent"),
        };
        let blocked = metadata_report(262144, Some(external), Some(physical)).unwrap();
        assert_eq!(blocked.decision, DetectionDecision::NeedsChoice);
        assert!(blocked.candidates.is_empty() && blocked.unsupported.is_some());
        let unresolved = CatalogMatch {
            mapper: CatalogMapper::Unsupported("old catalog cannot determine this mapper"),
            ..physical
        };
        assert_eq!(
            metadata_report(262144, Some(external), Some(unresolved))
                .unwrap()
                .decision,
            DetectionDecision::Automatic(MapperKind::Ascii8Sram8),
        );
    }

    #[test]
    fn exact_host_metadata_precedes_structural_guessing_and_blocks_unsupported_boards() {
        let image = rom(32768, &[0xc9]);
        assert_eq!(
            detect_rom(&image).decision,
            DetectionDecision::Automatic(MapperKind::Normal)
        );
        let matched = |mapper| RomMetadata {
            title: "Exact host fixture",
            source: "Local database",
            mapper,
        };
        let known = detect_rom_with_metadata(
            &image,
            Some(matched(MetadataMapper::Profile(MapperKind::Konami))),
        );
        assert_eq!(
            known.decision,
            DetectionDecision::Automatic(MapperKind::Konami)
        );
        assert_eq!(known.confidence, DetectionConfidence::High);
        let unsupported = detect_rom_with_metadata(
            &image,
            Some(matched(MetadataMapper::Unsupported("unimplemented board"))),
        );
        assert_eq!(unsupported.decision, DetectionDecision::NeedsChoice);
        assert!(unsupported.candidates.is_empty() && unsupported.unsupported.is_some());
        let invalid_size = detect_rom_with_metadata(
            &vec![0; 8192],
            Some(matched(MetadataMapper::Profile(MapperKind::FmPac))),
        );
        assert!(invalid_size.candidates.is_empty() && invalid_size.unsupported.is_some());
        assert_eq!(detect_rom_with_metadata(&image, None), detect_rom(&image));
    }

    #[test]
    fn catalog_fixed_layouts_require_explicit_supported_placement_and_size() {
        for (page, size, expected) in [
            (1, 8192, MapperKind::Normal),
            (1, 16384, MapperKind::Normal),
            (1, 32768, MapperKind::Normal),
            (0, 49152, MapperKind::Normal),
            (0, 65536, MapperKind::Normal),
            (2, 8192, MapperKind::Page2),
            (2, 16384, MapperKind::Page2),
        ] {
            let report = catalog_report(CatalogMatch {
                title: "Catalog layout fixture",
                rom_bytes: size,
                mapper: CatalogMapper::Plain {
                    start_page: Some(page),
                },
            });
            assert_eq!(report.decision, DetectionDecision::Automatic(expected));
            assert_eq!(report.confidence, DetectionConfidence::High);
        }
        for mapper in [
            CatalogMapper::Plain { start_page: None },
            CatalogMapper::Plain {
                start_page: Some(0),
            },
            CatalogMapper::Plain {
                start_page: Some(3),
            },
            CatalogMapper::Unsupported("unimplemented cartridge controller"),
            CatalogMapper::Profile(MapperKind::FmPac),
        ] {
            let report = catalog_report(CatalogMatch {
                title: "Unsupported catalog fixture",
                rom_bytes: 8192,
                mapper,
            });
            assert_eq!(report.decision, DetectionDecision::NeedsChoice);
            assert!(report.candidates.is_empty());
            assert!(report.suggested.is_none() && report.unsupported.is_some());
        }
    }

    fn rom(size: usize, program: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0xff; size];
        bytes[..16].fill(0);
        bytes[..2].copy_from_slice(b"AB");
        bytes[2..4].copy_from_slice(&0x4020u16.to_le_bytes());
        bytes[0x20..0x20 + program.len()].copy_from_slice(program);
        bytes
    }

    #[test]
    fn supported_declared_mapper_formats_cover_families_without_guessing_sram() {
        for (marker, kind) in [
            (b"ROM_ASC8", MapperKind::Ascii8),
            (b"ROM_AS16", MapperKind::Ascii16),
            (b"ROM_KON4", MapperKind::Konami),
            (b"ROM_KON5", MapperKind::KonamiScc),
        ] {
            let mut image = rom(131072, &[0xc9]);
            image[16..24].copy_from_slice(marker);
            assert_eq!(
                detect_rom(&image).decision,
                DetectionDecision::Automatic(kind)
            );
        }
        let mut page2 = rom(16384, &[0xc9]);
        page2[16..24].copy_from_slice(b"ROM_16P2");
        assert_eq!(
            detect_rom(&page2).decision,
            DetectionDecision::Automatic(MapperKind::Page2)
        );
    }

    #[test]
    fn size_and_ab_bytes_alone_are_not_code_or_a_mapper_identity() {
        for size in [8192, 16384, 32768, 49152, 65536, 131072] {
            let mut image = vec![0; size];
            image[..2].copy_from_slice(b"AB");
            assert_eq!(detect_rom(&image).decision, DetectionDecision::NeedsChoice);
            image[2..4].copy_from_slice(&0x4002u16.to_le_bytes());
            assert_eq!(detect_rom(&image).decision, DetectionDecision::NeedsChoice);
        }
    }

    #[test]
    fn decoded_operands_and_unreached_tables_cannot_become_mapper_stores() {
        let mut image = rom(32768, &[0x01, 0x32, 0x00, 0x21, 0x32, 0x90, 0xc9]);
        image[0x200..0x209].copy_from_slice(&[0x32, 0, 0x50, 0x32, 0, 0x90, 0x32, 0, 0xb0]);
        assert_eq!(
            detect_rom(&image).decision,
            DetectionDecision::Automatic(MapperKind::Normal)
        );
    }

    #[test]
    fn relative_branches_and_calls_reach_real_bank_write_routines() {
        let mut image = rom(131072, &[0xcd, 0x40, 0x40, 0xc9]);
        image[0x40..0x4b].copy_from_slice(&[0x18, 0, 0x32, 0, 0x50, 0x32, 0, 0x90, 0x32, 0, 0xb0]);
        image[0x4b] = 0xc9;
        assert_eq!(
            detect_rom(&image).decision,
            DetectionDecision::Automatic(MapperKind::KonamiScc)
        );
    }

    #[test]
    fn fixed_48k_placement_requires_the_header_in_a_bios_visible_page() {
        let wrong = rom(49152, &[0xc9]);
        assert_eq!(detect_rom(&wrong).decision, DetectionDecision::NeedsChoice);
        let mut correct = vec![0xff; 49152];
        correct[0x4000..0x4010].fill(0);
        correct[0x4000..0x4002].copy_from_slice(b"AB");
        correct[0x4002..0x4004].copy_from_slice(&0x4020u16.to_le_bytes());
        correct[0x4020] = 0xc9;
        assert_eq!(
            detect_rom(&correct).decision,
            DetectionDecision::Automatic(MapperKind::Normal)
        );
    }

    #[test]
    fn prefix_chains_and_indexed_operands_are_bounded_and_framed() {
        let image = rom(16384, &[0xdd; 32]);
        assert_eq!(detect_rom(&image).decision, DetectionDecision::NeedsChoice);
        let image = rom(
            16384,
            &[0xdd, 0x36, 0x32, 0x90, 0xfd, 0xcb, 0x32, 0xb0, 0xc9],
        );
        assert_eq!(instruction(&image, 0x20), Some((0x21, 4)));
        assert_eq!(instruction(&image, 0x24), Some((0x25, 4)));
        // The framed instructions really write through unknown IX/IY values;
        // correct framing must not turn those writes into a plain-ROM claim.
        assert_eq!(detect_rom(&image).decision, DetectionDecision::NeedsChoice);
    }

    #[test]
    fn ignored_index_prefix_on_register_alu_does_not_hide_bank_stores() {
        let image = rom(
            131072,
            &[
                0xdd, 0xb0, 0x32, 0, 0x50, 0xfd, 0xb1, 0x32, 0, 0x90, 0xdd, 0xb7, 0x32, 0, 0xb0,
                0xc9,
            ],
        );
        assert_eq!(
            detect_rom(&image).decision,
            DetectionDecision::Automatic(MapperKind::KonamiScc)
        );
    }

    #[test]
    fn unexamined_memory_writes_and_incomplete_control_flow_forbid_automatic() {
        for program in [
            &[0x21, 0, 0x68, 0x77, 0xc9][..],
            &[0x22, 0, 0x68, 0xc9][..],
            &[0xed, 0x43, 0, 0x68, 0xc9][..],
            &[0xed, 0xb2, 0xc9][..],
            &[0x32, 0, 0x50, 0x32, 0, 0x90, 0x32, 0, 0xb0, 0xe9][..],
        ] {
            assert_eq!(
                detect_rom(&rom(32768, program)).decision,
                DetectionDecision::NeedsChoice
            );
        }
    }

    #[test]
    fn dense_all_byte_data_and_maximum_images_never_force_a_mapper() {
        let image: Vec<_> = (0..MAX_DETECTION_ROM_BYTES)
            .map(|index| index as u8)
            .collect();
        assert_eq!(detect_rom(&image).decision, DetectionDecision::NeedsChoice);
        let oversized = vec![0; MAX_DETECTION_ROM_BYTES + 8192];
        assert!(detect_rom(&oversized).candidates.is_empty());
    }

    #[test]
    fn conflicting_signatures_and_unsupported_page_layouts_are_loud() {
        let mut image = rom(32768, &[0xc9]);
        image[16..24].copy_from_slice(b"ROM_ASC8");
        image[0x4000..0x4002].copy_from_slice(b"AB");
        image[0x4010..0x4018].copy_from_slice(b"ROM_KON5");
        assert!(detect_rom(&image).unsupported.is_some());
        image[16..24].copy_from_slice(b"ROM_16P2");
        assert_eq!(detect_rom(&image).decision, DetectionDecision::NeedsChoice);
    }
    fn basic_image(size: usize, text: u16) -> Vec<u8> {
        let mut image = vec![0xff; size];
        image[..16].fill(0);
        image[..2].copy_from_slice(b"AB");
        image[8..10].copy_from_slice(&text.to_le_bytes());
        let start = usize::from(text - 0x8000) % size;
        image[start] = 0;
        let mut position = start + 1;
        let mut address = text + 1;
        for (number, tokens) in [(10u16, &[0x91, 0x1c, 0, 1][..]), (20, &[0x8f, b'A'][..])] {
            let next = address + 5 + tokens.len() as u16;
            image[position..position + 2].copy_from_slice(&next.to_le_bytes());
            image[position + 2..position + 4].copy_from_slice(&number.to_le_bytes());
            image[position + 4..position + 4 + tokens.len()].copy_from_slice(tokens);
            image[position + 4 + tokens.len()] = 0;
            position += 5 + tokens.len();
            address = next;
        }
        image[position..position + 2].fill(0);
        image
    }

    #[test]
    fn basic_text_only_roms_choose_fixed_page2_without_machine_code_or_known_hashes() {
        for size in [8192, 16384] {
            for text in [0x8010, 0xa010] {
                let image = basic_image(size, text);
                assert_eq!(validate_basic_lines(&image, text), Ok(2));
                assert_eq!(
                    detect_rom(&image).decision,
                    DetectionDecision::Automatic(MapperKind::Page2)
                );
            }
        }
    }

    #[test]
    fn basic_line_validation_rejects_bad_pointers_cycles_overlaps_and_truncated_records() {
        let original = basic_image(16384, 0x8010);
        for pointer in [0x8000u16, 0x8011, 0x8014, 0xbfff, 0xc000] {
            let mut image = original.clone();
            image[17..19].copy_from_slice(&pointer.to_le_bytes());
            assert_eq!(detect_rom(&image).decision, DetectionDecision::NeedsChoice);
        }
        let mut no_terminator = original.clone();
        let next = usize::from(u16::from_le_bytes([original[17], original[18]]) - 0x8000);
        no_terminator[next - 1] = 1;
        assert!(validate_basic_lines(&no_terminator, 0x8010).is_err());
        let mut cycle = original.clone();
        cycle[next..next + 2].copy_from_slice(&0x8011u16.to_le_bytes());
        assert!(validate_basic_lines(&cycle, 0x8010).is_err());
        let mut unordered = original.clone();
        unordered[next + 2..next + 4].copy_from_slice(&5u16.to_le_bytes());
        assert!(validate_basic_lines(&unordered, 0x8010).is_err());
        let mut truncated = original.clone();
        truncated[0x3fff] = 0;
        truncated[8..10].copy_from_slice(&0xbfffu16.to_le_bytes());
        assert!(validate_basic_lines(&truncated, 0xbfff).is_err());
        for text in [0x4000, 0x8000, 0xc000, 0xffff] {
            assert!(validate_basic_lines(&original, text).is_err());
        }
    }

    #[test]
    fn basic_headers_cannot_claim_empty_or_mixed_machine_code_programs() {
        for entry in [2usize, 4, 6] {
            let mut image = basic_image(16384, 0x8010);
            image[entry..entry + 2].copy_from_slice(&0x4020u16.to_le_bytes());
            assert_eq!(detect_rom(&image).decision, DetectionDecision::NeedsChoice);
        }
        let mut empty = basic_image(8192, 0x8010);
        empty[17..19].fill(0);
        assert_eq!(detect_rom(&empty).decision, DetectionDecision::NeedsChoice);
        empty[16] = 1;
        assert!(validate_basic_lines(&empty, 0x8010).is_err());
        let mut wrap = basic_image(8192, 0x8010);
        wrap[0x1ff0] = 0;
        wrap[0x1ff1..0x1ff3].copy_from_slice(&0xa001u16.to_le_bytes());
        assert!(validate_basic_lines(&wrap, 0x9ff0).is_err());
    }
}
