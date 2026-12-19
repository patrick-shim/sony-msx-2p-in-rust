//! Board-level regressions discovered through the user's real cartridge set.
//! Synthetic bytes independently exercise address lines; no game ROM is copied.
use sony_msx::devices::cartridge::{Cartridge, MapperKind};

fn banked(size: usize) -> Vec<u8> {
    let mut bytes = vec![0; size];
    for (bank, page) in bytes.as_chunks_mut::<8192>().0.iter_mut().enumerate() {
        page.fill(bank as u8);
    }
    bytes
}

#[test]
fn koei_sram_has_four_independent_banks_and_cross_window_aliases() {
    let mut cart = Cartridge::new(MapperKind::Ascii8Sram32, banked(1048576)).unwrap();
    assert_eq!(cart.sram().unwrap().len(), 32768);
    assert_eq!(cart.snapshot().sram_select_bit, 0x80);
    for bank in 0..4u8 {
        cart.write(0x7000, 0x80 | bank, 0);
        cart.write(0x8123, 0x40 + bank, 0);
        cart.write(0x9fff, 0x70 + bank, 0);
    }
    for bank in 0..4u8 {
        cart.write(0x7800, 0x80 | bank, 0);
        assert_eq!(cart.read(0xa123), 0x40 + bank);
        assert_eq!(cart.read(0xbfff), 0x70 + bank);
        cart.write(0x6000, 0x80 | bank, 0);
        assert_eq!(cart.read(0x4123), 0x40 + bank);
        cart.write(0x4124, 0x20 + bank, 0);
        assert_eq!(cart.read(0xa124), 0x20 + bank);
    }
    for bank in 0..4usize {
        assert_eq!(
            cart.sram().unwrap().bytes()[bank * 8192 + 0x123],
            0x40 + bank as u8
        );
    }
    cart.write(0x7000, 7, 0);
    assert_eq!(
        cart.read(0x8000),
        7,
        "clearing SRAM-enable restores the selected ROM bank"
    );
}

#[test]
fn koei_persisted_bytes_are_exactly_32k_and_reset_preserves_dirty_data() {
    let mut cart = Cartridge::new(MapperKind::Ascii8Sram32, banked(1048576)).unwrap();
    for bank in 0..4u8 {
        cart.write(0x7000, 0x80 | bank, 0);
        cart.write(0x8000, bank + 1, 0);
    }
    let persisted = cart.sram().unwrap().bytes().to_vec();
    assert!(cart.sram().unwrap().dirty());
    let version = cart.sram().unwrap().version();
    cart.reset(99);
    assert!(cart.sram().unwrap().dirty());
    assert_eq!(cart.sram().unwrap().version(), version);
    assert_eq!(cart.sram().unwrap().bytes(), persisted);
    let mut restored = Cartridge::new(MapperKind::Ascii8Sram32, banked(1048576)).unwrap();
    assert!(
        restored
            .sram_mut()
            .unwrap()
            .load_bytes(&persisted[..8192])
            .is_err()
    );
    restored.sram_mut().unwrap().load_bytes(&persisted).unwrap();
    for bank in 0..4u8 {
        restored.write(0x7000, 0x80 | bank, 0);
        assert_eq!(restored.read(0x8000), bank + 1);
    }
    assert!(!restored.sram().unwrap().dirty());
}

#[test]
fn koei_control_window_does_not_accept_sram_data_and_size_validation_is_atomic() {
    for invalid in [0, 8193, 139264, 2097152] {
        assert!(Cartridge::new(MapperKind::Ascii8Sram32, vec![0; invalid]).is_err());
    }
    let mut cart = Cartridge::new(MapperKind::Ascii8Sram32, banked(1048576)).unwrap();
    cart.write(0x6800, 0x83, 0);
    assert_eq!(cart.snapshot().sram_pages & 8, 0);
    assert!(!cart.sram().unwrap().dirty());
    assert_eq!(
        "KoeiSRAM32".parse::<MapperKind>().unwrap(),
        MapperKind::Ascii8Sram32
    );
    assert_eq!(
        "ASCII8SRAM32".parse::<MapperKind>().unwrap(),
        MapperKind::Ascii8Sram32
    );
}

#[test]
fn extended_scc_exposes_all_eight_rom_bank_lines_without_changing_classic_limits() {
    assert!(Cartridge::new(MapperKind::KonamiScc, vec![0; 2097152]).is_err());
    let mut extended = Cartridge::new(MapperKind::KonamiSccExtended, banked(2097152)).unwrap();
    for bank in [0, 1, 63, 64, 127, 128, 254, 255] {
        extended.write(0x7000, bank, 0);
        assert_eq!(extended.read(0x6000), bank);
        assert_eq!(extended.read(0xe000), bank);
    }
    extended.write(0x9000, 0x3f, 0);
    assert!(extended.scc_enabled());
    assert!(extended.write(0x9800, 0x55, 0).effect.is_some());
    extended.write(0x9000, 0x40, 0);
    assert!(!extended.scc_enabled());
    assert_eq!(extended.read(0x8000), 64);
}

#[test]
#[ignore = "reads the seven user-supplied local game ROMs; never redistributes or changes them"]
fn exact_local_game_identities_select_verified_profiles_and_changed_bytes_lose_identity() {
    use sony_msx::{
        devices::cartridge::{DetectionDecision, detect_rom},
        diagnostics::digest::sha256_hex,
    };
    use std::{fs, path::Path};
    let root = Path::new("D:/Projects/sony-msx-hbf1xv/games/roms");
    for (relative, expected) in [
        ("Aleste 2/aleste2.rom", MapperKind::KonamiSccExtended),
        ("firebird/firebird.rom", MapperKind::KonamiScc),
        ("King's Valley 2/kings_valley2.rom", MapperKind::KonamiScc),
        ("Metal Gear/metal_gear.rom", MapperKind::Konami),
        ("Metal Gear 2/metal_gear2.rom", MapperKind::KonamiScc),
        ("Space Manbow/space_manbow.rom", MapperKind::KonamiScc),
        ("Sangokushi II (Japan).rom", MapperKind::Ascii8Sram32),
    ] {
        let path = root.join(relative);
        let mut bytes = fs::read(&path).unwrap();
        let original = sha256_hex(&bytes);
        let report = detect_rom(&bytes);
        assert_eq!(
            report.decision,
            DetectionDecision::Automatic(expected),
            "{relative}: {report:?}"
        );
        assert!(
            report
                .evidence
                .iter()
                .any(|line| line.starts_with("Known content identity:"))
        );
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        assert!(
            !detect_rom(&bytes)
                .evidence
                .iter()
                .any(|line| line.starts_with("Known content identity:"))
        );
        assert_eq!(
            sha256_hex(&fs::read(path).unwrap()),
            original,
            "source ROM must remain unchanged"
        );
    }
}
