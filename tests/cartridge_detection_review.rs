//! Independent policy contracts for byte-only mapper identification.
//! Synthetic ROMs are authored here; no proprietary ROM or reference execution.
use sony_msx::devices::cartridge::{
    MapperKind,
    detection::{DetectionConfidence, DetectionDecision, DetectionReport, detect_rom},
};

fn program_rom(size: usize, program: &[u8]) -> Vec<u8> {
    let mut rom = vec![0xff; size];
    rom[..16].fill(0);
    rom[..2].copy_from_slice(b"AB");
    rom[2..4].copy_from_slice(&0x4020_u16.to_le_bytes());
    rom[0x20..0x20 + program.len()].copy_from_slice(program);
    rom
}

fn writes(addresses: &[u16]) -> Vec<u8> {
    let mut code = vec![0x3e, 1]; // LD A,1
    for &address in addresses {
        code.push(0x32); // LD (nn),A
        code.extend_from_slice(&address.to_le_bytes());
    }
    code.push(0xc9); // RET; following bytes are not an instruction stream.
    code
}

fn automatic(report: &DetectionReport) -> Option<MapperKind> {
    match &report.decision {
        DetectionDecision::Automatic(kind) => Some(*kind),
        DetectionDecision::NeedsChoice => None,
    }
}

fn assert_well_formed(report: &DetectionReport, size: usize) {
    for (index, kind) in report.candidates.iter().enumerate() {
        assert!(
            kind.validate_size(size).is_ok(),
            "{kind} cannot load {size}"
        );
        assert!(!report.candidates[..index].contains(kind));
    }
    if let Some(suggested) = report.suggested {
        assert!(report.candidates.contains(&suggested));
    }
    if let Some(kind) = automatic(report) {
        assert!(report.unsupported.is_none());
        assert!(report.candidates.contains(&kind));
        assert!(kind.validate_size(size).is_ok());
        assert!(matches!(
            report.confidence,
            DetectionConfidence::High | DetectionConfidence::Medium
        ));
        assert!(!report.evidence.is_empty());
    }
}

#[test]
fn coherent_small_plain_images_can_load_without_a_manual_board_choice() {
    for size in [8192, 16384, 32768] {
        let rom = program_rom(size, &[0xc9]);
        let report = detect_rom(&rom);
        assert_eq!(automatic(&report), Some(MapperKind::Normal), "{report:?}");
        assert_well_formed(&report, size);
    }
}

#[test]
fn a_size_valid_headerless_blob_is_not_a_confident_plain_cartridge() {
    for size in [8192, 16384, 32768, 49152, 65536, 131072] {
        let report = detect_rom(&vec![0xff; size]);
        assert_eq!(automatic(&report), None, "{report:?}");
        assert_well_formed(&report, size);
    }
}

#[test]
fn a_plain_header_cannot_name_an_unmapped_initialization_address() {
    for (size, entry) in [(8192, 0x8000_u16), (16384, 0x8000), (32768, 0xc000)] {
        let mut rom = program_rom(size, &[0xc9]);
        rom[2..4].copy_from_slice(&entry.to_le_bytes());
        let report = detect_rom(&rom);
        assert_eq!(automatic(&report), None, "{report:?}");
        assert_well_formed(&report, size);
    }
}

#[test]
fn forty_eight_k_plain_placement_requires_the_header_at_cpu_page_one() {
    let misplaced = program_rom(49152, &[0xc9]);
    let report = detect_rom(&misplaced);
    assert_eq!(automatic(&report), None, "{report:?}");

    // This profile maps a 48 KiB dump at 0000, so the BIOS page-one header and
    // entry are physically at 4000 and 4020; a 32 KiB dump starts at 4000.
    let mut rom = vec![0xff; 49152];
    rom[0x4000..0x4010].fill(0);
    rom[0x4000..0x4002].copy_from_slice(b"AB");
    rom[0x4002..0x4004].copy_from_slice(&0x4020_u16.to_le_bytes());
    rom[0x4020] = 0xc9;
    let report = detect_rom(&rom);
    assert_eq!(automatic(&report), Some(MapperKind::Normal), "{report:?}");
    assert_well_formed(&report, rom.len());
}

#[test]
fn ascii8_code_does_not_decide_whether_battery_ram_exists_or_its_capacity() {
    let rom = program_rom(131072, &writes(&[0x6000, 0x6800, 0x7000, 0x7800]));
    let report = detect_rom(&rom);
    assert_eq!(automatic(&report), None, "{report:?}");
    for kind in [
        MapperKind::Ascii8,
        MapperKind::Ascii8Sram2,
        MapperKind::Ascii8Sram8,
    ] {
        assert!(
            report.candidates.contains(&kind),
            "missing {kind}: {report:?}"
        );
    }
    assert_well_formed(&report, rom.len());
}

#[test]
fn ascii16_code_does_not_decide_2k_versus_8k_sram() {
    let rom = program_rom(262144, &writes(&[0x6000, 0x7000, 0x77ff]));
    let report = detect_rom(&rom);
    assert_eq!(automatic(&report), None, "{report:?}");
    for kind in [
        MapperKind::Ascii16,
        MapperKind::Ascii16Sram2,
        MapperKind::Ascii16Sram8,
    ] {
        assert!(
            report.candidates.contains(&kind),
            "missing {kind}: {report:?}"
        );
    }
    assert_well_formed(&report, rom.len());
}

#[test]
fn reachable_distinct_scc_bank_stores_have_an_automatic_supported_result() {
    let rom = program_rom(131072, &writes(&[0x5000, 0x9000, 0xb000]));
    let report = detect_rom(&rom);
    assert_eq!(
        automatic(&report),
        Some(MapperKind::KonamiScc),
        "{report:?}"
    );
    assert_well_formed(&report, rom.len());
}

#[test]
fn halt_does_not_hide_bank_stores_after_the_next_interrupt() {
    let mut code = vec![0xfb, 0x76]; // EI; HALT resumes at the following opcode.
    code.extend_from_slice(&writes(&[0x5000, 0x9000, 0xb000]));
    let mut rom = program_rom(32768, &code);
    // Keep executing the same startup bytes after switching its own 8K bank.
    for bank in 1..4 {
        let start = bank * 8192 + 0x20;
        rom[start..start + code.len()].copy_from_slice(&code);
    }
    let report = detect_rom(&rom);
    assert_eq!(
        automatic(&report),
        Some(MapperKind::KonamiScc),
        "{report:?}"
    );
    assert_well_formed(&report, rom.len());
}

#[test]
fn msx_interslot_inline_operands_cannot_create_a_confident_bank_store() {
    // RST 30h consumes slot byte 32 plus little-endian target 5000 as data.
    // Only the following 9000/B000 stores are ordinary instructions.
    let rom = program_rom(
        131072,
        &[
            0xf7, 0x32, 0x00, 0x50, 0x32, 0x00, 0x90, 0x32, 0x00, 0xb0, 0xc9,
        ],
    );
    let report = detect_rom(&rom);
    assert_eq!(automatic(&report), None, "{report:?}");
    assert_well_formed(&report, rom.len());
}

#[test]
fn unresolved_control_flow_never_claims_complete_automatic_bank_evidence() {
    let mut code = writes(&[0x5000, 0x9000, 0xb000]);
    *code.last_mut().unwrap() = 0xe9; // JP(HL), with unresolved continuation.
    let rom = program_rom(131072, &code);
    let report = detect_rom(&rom);
    assert_eq!(automatic(&report), None, "{report:?}");
    assert_well_formed(&report, rom.len());
}

#[test]
fn indirect_bank_register_writes_cannot_establish_absence_of_a_mapper() {
    // A mapper register can be written via HL; an opcode 32h scan misses it.
    let rom = program_rom(32768, &[0x21, 0x00, 0x68, 0x77, 0xc9]);
    let report = detect_rom(&rom);
    assert_eq!(automatic(&report), None, "{report:?}");
    assert_well_formed(&report, rom.len());
}

#[test]
fn embedded_bank_opcode_data_cannot_automatically_override_a_plain_entry_point() {
    let mut rom = program_rom(32768, &[0xc9]);
    let literals = writes(&[0x5000, 0x9000, 0xb000, 0x5000, 0x9000, 0xb000]);
    rom[0x100..0x100 + literals.len()].copy_from_slice(&literals);
    let report = detect_rom(&rom);
    assert!(
        matches!(automatic(&report), None | Some(MapperKind::Normal)),
        "{report:?}"
    );
    assert_well_formed(&report, rom.len());
}

#[test]
fn known_unsupported_format_markers_are_loud_even_inside_a_small_ab_image() {
    for marker in [b"ASCII16X", b"ROM_NEO8", b"ROM_NE16"] {
        let mut rom = program_rom(16384, &[0xc9]);
        rom[16..24].copy_from_slice(marker);
        let report = detect_rom(&rom);
        assert_eq!(automatic(&report), None, "{report:?}");
        assert!(report.unsupported.is_some(), "{report:?}");
        assert_well_formed(&report, rom.len());
    }
}

#[test]
fn fmpac_marker_is_checked_before_plain_rom_but_does_not_bypass_size_limits() {
    for size in [16384, 32768, 49152, 65536, 131072] {
        let mut rom = program_rom(size, &[0xc9]);
        rom[0x18..0x20].copy_from_slice(b"PAC2OPLL");
        let report = detect_rom(&rom);
        if MapperKind::FmPac.validate_size(size).is_ok() {
            assert_eq!(automatic(&report), Some(MapperKind::FmPac), "{report:?}");
        } else {
            assert_eq!(automatic(&report), None, "{report:?}");
            assert!(report.unsupported.is_some(), "{report:?}");
        }
        assert_well_formed(&report, size);
    }
}

#[test]
fn impossible_lengths_have_no_fake_size_valid_choices() {
    for size in [0, 1, 8191, 8193, 24577, 4 * 1024 * 1024 + 16384] {
        let report = detect_rom(&vec![0xff; size]);
        assert_eq!(automatic(&report), None, "{report:?}");
        assert!(report.candidates.is_empty(), "{report:?}");
        assert!(report.unsupported.is_some(), "{report:?}");
        assert_well_formed(&report, size);
    }
}

#[test]
fn detection_is_pure_deterministic_and_candidates_obey_every_profile_limit() {
    let mut seed = 0x2138_9958_u32;
    for size in [8192, 24576, 49152, 65536, 98304, 524288, 2097152, 4194304] {
        let mut rom = vec![0; size];
        for byte in &mut rom {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            *byte = seed as u8;
        }
        let before = rom.clone();
        let first = detect_rom(&rom);
        assert_eq!(detect_rom(&rom), first);
        assert_eq!(rom, before);
        assert_eq!(automatic(&first), None, "random data: {first:?}");
        assert_well_formed(&first, size);
    }
}
