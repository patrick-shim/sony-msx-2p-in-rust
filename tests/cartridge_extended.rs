use sony_msx::{
    audio::AudioSystem,
    bus::Bus,
    devices::{
        cartridge::{Cartridge, MapperKind},
        scc::Scc,
    },
    machine::{BiosImages, Machine},
};
use std::path::Path;

#[test]
fn koei8_page1_writes_and_wizardry_fixed_enable_do_not_change_classic_wiring() {
    for (kind, page1_write, select) in [
        (MapperKind::Ascii8Sram8, false, 0x20),
        (MapperKind::KoeiSram8, true, 0x20),
        (MapperKind::WizardrySram8, false, 0x80),
    ] {
        let mut cart = Cartridge::new(kind, vec![0x33; 262144]).unwrap();
        cart.write(0x6000, select, 0);
        cart.write(0x7000, select, 0);
        cart.write(0x4001, 0x71, 0);
        assert_eq!(
            cart.read(0x8001),
            if page1_write { 0x71 } else { 0xff },
            "{kind}"
        );
        cart.write(0x8001, 0x19, 0);
        assert_eq!(cart.read(0x4001), 0x19);
        if kind == MapperKind::WizardrySram8 {
            cart.write(0x7000, 0x20, 0);
            assert_eq!(
                cart.read(0x8001),
                0x33,
                "bit20 must not select Wizardry SRAM"
            );
        }
        assert!(cart.sram().unwrap().dirty());
        cart.reset(100);
        cart.write(0x7000, select, 100);
        assert_eq!(cart.read(0x8001), 0x19);
    }
}

#[test]
fn sound_cartridge_ram_presence_modes_mirrors_and_reset_are_real() {
    for kind in [
        MapperKind::Snatcher,
        MapperKind::SdSnatcher,
        MapperKind::SccI128,
    ] {
        let mut cart = Cartridge::sound_cartridge(kind).unwrap();
        assert!(cart.sram().is_none(), "volatile RAM is not a battery store");
        for bank in 0..16 {
            cart.write(0xbffe, 0, 0);
            cart.write(0x5000, bank, 0);
            cart.write(0xbfff, 1, 0);
            cart.write(0x4005, bank + 20, 0);
            let present =
                kind == MapperKind::SccI128 || (kind == MapperKind::Snatcher) == (bank < 8);
            assert_eq!(cart.read(0xc005), if present { bank + 20 } else { 0xff });
            assert_eq!(cart.banks()[0], bank, "RAM mode inhibits bank writes");
            cart.write(0x5000, 0x31, 0);
            assert_eq!(cart.banks()[0], bank);
        }
        cart.write(0xbffe, 0x20, 0);
        cart.write(0xb000, 0x80, 0);
        assert!(cart.scc_plus_mode() && cart.scc_address(0xb800) && !cart.scc_address(0xbffe));
        cart.write(0xb000, 0, 0);
        assert!(!cart.scc_enabled());
        cart.write(0xbffe, 0, 0);
        cart.write(0x9000, 0x3f, 0);
        assert!(cart.scc_address(0x9800) && !cart.scc_address(0x1800));
        let saved = cart.sound_ram().unwrap().to_vec();
        cart.reset(1);
        assert_eq!(cart.sound_ram().unwrap(), saved);
        assert!(!cart.scc_enabled());
    }
}

#[test]
fn scc_i_fifth_wave_control_map_and_mode_switch_keep_oscillators() {
    let mut chip = Scc::default();
    chip.set_plus_mode(true);
    chip.write(0x60, 0x30);
    chip.write(0x80, 0x70);
    assert_eq!((chip.peek(0x60), chip.peek(0x80)), (0x30, 0x70));
    chip.write(0xa8, 32);
    chip.write(0xa9, 0);
    chip.write(0xae, 15);
    chip.write(0xaf, 16);
    assert_eq!(chip.snapshot().periods[4], 32);
    let before = chip.snapshot();
    chip.set_plus_mode(false);
    chip.set_plus_mode(true);
    assert_eq!(chip.snapshot(), before);
    chip.write(0xe0, 0x40);
    assert_eq!(chip.snapshot().deformation, 0, "plus E0 is unused");
    chip.write(0xc0, 0x40);
    chip.write(0x80, 1);
    assert_eq!(chip.snapshot().wave[4][0], 0x70);
    let _ = chip.read(0xc0);
    assert_eq!(chip.snapshot().deformation, 0xff);
}

#[test]
fn machine_routes_scc_plus_registers_and_independent_audio_without_rom_hooks() {
    let images =
        BiosImages::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("local/bios")).unwrap();
    let mut machine = Machine::new(images).unwrap();
    machine
        .bus
        .insert_cartridge(1, Cartridge::sound_cartridge(MapperKind::SccI128).unwrap())
        .unwrap();
    machine.bus.output(0xa8, 0x14); // connector1 on pages1 and2
    machine.bus.write(0xbffe, 0x20);
    machine.bus.write(0xb000, 0x80);
    machine.bus.write(0xb880, 127);
    machine.bus.write(0xb8a8, 32);
    machine.bus.write(0xb8a9, 0);
    machine.bus.write(0xb8ae, 15);
    machine.bus.write(0xb8af, 16);
    assert_eq!(machine.bus.read(0xb880), 127);
    assert_eq!(
        machine.bus.audio.scc_in_slot(1).unwrap().snapshot().wave[4][0],
        127
    );
    assert_eq!(
        machine.bus.audio.scc_in_slot(1).unwrap().snapshot().wave[3][0],
        -1
    );
    let mut audio = AudioSystem::default();
    audio.attach_scc_in_slot(1, 0);
    audio.scc_set_plus_mode_in_slot(1, true, 0);
    audio.scc_write_in_slot(1, 0x80, 127, 0);
    audio.scc_write_in_slot(1, 0xa8, 32, 0);
    audio.scc_write_in_slot(1, 0xaf, 16, 0);
    audio.advance_to(1000);
    assert!(audio.scc_in_slot(1).unwrap().snapshot().cycles >= 1000);
}

#[test]
fn gamemaster2_sram_banks_mirror_in_four_k_and_write_only_b000_window() {
    let mut rom = Vec::new();
    for bank in 0..16 {
        rom.extend_from_slice(&vec![bank; 8192]);
    }
    let mut cart = Cartridge::new(MapperKind::GameMaster2, rom).unwrap();
    assert_eq!(
        (
            cart.read(0x4000),
            cart.read(0x6000),
            cart.read(0x8000),
            cart.read(0xa000)
        ),
        (0, 1, 2, 3)
    );
    cart.write(0xa000, 0x10, 0);
    cart.write(0xa001, 0x10, 0);
    cart.write(0xb007, 0x51, 0);
    assert_eq!((cart.read(0xa007), cart.read(0xb007)), (0x51, 0x51));
    cart.write(0xa000, 0x30, 0);
    cart.write(0xb007, 0x82, 0);
    assert_eq!(cart.read(0xa007), 0x82);
    cart.write(0x6000, 0x10, 0);
    assert_eq!(cart.read(0x6007), 0x51);
    cart.write(0x7007, 0x99, 0);
    assert_eq!(cart.read(0x6007), 0x51);
    cart.write(0x8000, 0x30, 0);
    assert_eq!(cart.read(0x9007), 0x82);
    cart.write(0x9007, 0x99, 0);
    assert_eq!(cart.read(0x9007), 0x82);
    assert_eq!(cart.read(0x4000), 0);
    assert_eq!(cart.read(0xc000), 0xff);
    assert!(cart.sram().unwrap().dirty());
    assert_eq!(cart.sram().unwrap().bytes()[7], 0x51);
    assert_eq!(cart.sram().unwrap().bytes()[4096 + 7], 0x82);
}

#[test]
fn original_rtype_dual_chip_select_is_not_a_generic_ascii16_mask() {
    let mut rom = Vec::new();
    for bank in 0..24 {
        rom.extend_from_slice(&vec![bank; 16384]);
    }
    let mut cart = Cartridge::new(MapperKind::RType, rom).unwrap();
    assert_eq!(cart.read(0x4000), 15);
    assert_eq!(cart.read(0x8000), 0);
    cart.write(0x6000, 1, 0);
    assert_eq!(cart.read(0x4000), 15, "fixed bank never switches");
    for value in 0..=255 {
        cart.write(0x7800, value, 0);
        assert_eq!(
            cart.read(0x8000),
            if value & 16 != 0 {
                16 + (value & 7)
            } else {
                value & 15
            }
        );
    }
    assert_eq!(cart.read(0xc000), 0xff);
    cart.reset(1);
    assert_eq!(cart.read(0x4000), 15);
    assert!(
        Cartridge::new(MapperKind::RType, vec![0; 524288]).is_err(),
        "512K conversions use their explicit board instead"
    );
}
