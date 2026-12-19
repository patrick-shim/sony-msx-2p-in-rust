//! Independent cartridge checks use bank-tagged ROMs and synthetic CPU code.
//! No proprietary cartridge fixtures or writes to the C++ reference are needed.
use msx_disk_storage::{PersistentFile, WritePolicy};
use sony_msx::devices::{
    cartridge::{AudioWrite, Cartridge, MapperKind, trace::CartridgeTraceConfig},
    sram::Sram,
};
use sony_msx::{
    audio::{capture::CaptureConfig, mixer::MixConfig},
    bus::Bus,
    machine::{BiosImages, Machine},
};
#[path = "support/temp_workspace.rs"]
mod scratch;
use scratch::TempWorkspace;
use std::path::Path;

fn tagged_rom(banks: usize, bank_size: usize) -> Vec<u8> {
    (0..banks)
        .flat_map(|bank| std::iter::repeat_n(bank as u8, bank_size))
        .collect()
}

#[test]
fn ascii_bank_decode_boundaries_do_not_alias_the_unused_half_windows() {
    let mut eight = Cartridge::new(MapperKind::Ascii8, tagged_rom(16, 8192)).unwrap();
    for (address, region, bank) in [
        (0x67ff, 0, 3),
        (0x6800, 1, 5),
        (0x77ff, 2, 7),
        (0x7800, 3, 9),
    ] {
        eight.write(address, bank, 0);
        assert_eq!(eight.read(0x4000 + region * 8192), bank);
    }
    let before = eight.snapshot();
    for address in [0x5fff, 0x8000, 0xbfff] {
        eight.write(address, 15, 0);
    }
    assert_eq!(eight.snapshot(), before);

    let mut sixteen = Cartridge::new(MapperKind::Ascii16, tagged_rom(16, 16384)).unwrap();
    sixteen.write(0x67ff, 3, 0);
    sixteen.write(0x77ff, 7, 0);
    let before = sixteen.snapshot();
    for address in [0x5fff, 0x6800, 0x6fff, 0x7800, 0x7fff] {
        sixteen.write(address, 9, 0);
    }
    assert_eq!(sixteen.snapshot(), before);
    assert_eq!(sixteen.read(0x4000), 3);
    assert_eq!(sixteen.read(0x7fff), 3);
    assert_eq!(sixteen.read(0x8000), 7);
    assert_eq!(sixteen.read(0xbfff), 7);
}

#[test]
fn hydlide_profile_uses_bit_four_despite_only_eight_sixteen_k_rom_banks() {
    let mut cart = Cartridge::new(MapperKind::Ascii16Sram2, tagged_rom(8, 16384)).unwrap();
    assert_eq!(cart.snapshot().sram_select_bit, 0x10);
    cart.write(0x7000, 8, 0); // Unconnected ROM line, not SRAM select.
    assert!(!cart.sram_enabled());
    cart.write(0x6000, 0x10, 0);
    cart.write(0x7000, 0x10, 0);
    assert_eq!(cart.read(0x4001), 0xff);
    cart.write(0x4001, 0x22, 0); // Page1 has no SRAM write-enable connection.
    assert!(!cart.sram().unwrap().dirty());
    cart.write(0x8001, 0x63, 1);
    for base in [0x4000, 0x4800, 0x5800, 0x7800, 0x8000, 0x8800, 0xb800] {
        assert_eq!(cart.read(base + 1), 0x63);
    }
    let version = cart.sram().unwrap().version();
    cart.reset(2);
    assert!(!cart.sram_enabled());
    assert_eq!(cart.sram().unwrap().read(1), 0x63);
    assert_eq!(cart.sram().unwrap().version(), version);
    assert!(cart.sram().unwrap().dirty());
}

#[test]
fn ascii8_sram_profile_matches_xanadu_style_select_and_page_two_write_gate() {
    let mut cart = Cartridge::new(MapperKind::Ascii8Sram8, tagged_rom(32, 8192)).unwrap();
    assert_eq!(cart.snapshot().sram_select_bit, 0x20);
    cart.write(0x6000, 0x20, 0);
    cart.write(0x7000, 0x20, 0);
    cart.write(0x7800, 0x3f, 0);
    cart.write(0x4004, 0x11, 0);
    assert!(!cart.sram().unwrap().dirty());
    cart.write(0x8004, 0x77, 0);
    assert_eq!(cart.read(0x4004), 0x77);
    assert_eq!(cart.read(0xa004), 0x77);
    cart.write(0x7800, 31, 0);
    assert_eq!(cart.read(0xa004), 31);
    assert_eq!(cart.sram().unwrap().read(4), 0x77);
}

#[test]
fn konami_fixed_bank_and_scc_magic_have_distinct_address_decoders() {
    let mut plain = Cartridge::new(MapperKind::Konami, tagged_rom(32, 8192)).unwrap();
    plain.write(0x5000, 9, 0);
    assert_eq!(plain.read(0x4000), 0);
    plain.write(0x6fff, 9, 0);
    assert_eq!(plain.read(0x6000), 9);
    assert_eq!(plain.read(0x2000), 9);
    let mut scc = Cartridge::new(MapperKind::KonamiScc, tagged_rom(64, 8192)).unwrap();
    scc.write(0x8fff, 0x3f, 0);
    assert!(!scc.scc_enabled());
    scc.write(0x97ff, 0xbf, 0);
    assert!(scc.scc_enabled());
    assert_eq!(scc.read(0x8000), 63);
    assert!(!scc.scc_address(0x1800));
    assert!(scc.scc_address(0x9fff));
    assert_eq!(
        scc.write(0x9a0b, 0x51, 0).effect,
        Some(AudioWrite::Scc {
            register: 0x0b,
            value: 0x51
        })
    );
    scc.write(0x9000, 0x3e, 0);
    assert!(!scc.scc_enabled());
    assert_eq!(scc.write(0x9800, 0x45, 0).effect, None);
}

#[test]
fn fmpac_requires_both_unlock_bytes_and_keeps_control_shadows_out_of_sram() {
    let mut cart = Cartridge::new(MapperKind::FmPac, tagged_rom(4, 16384)).unwrap();
    assert_eq!(cart.sram().unwrap().len(), 8190);
    cart.write(0x5ffe, 0x4d, 0);
    assert!(!cart.sram_enabled());
    cart.write(0x5fff, 0x69, 0);
    assert!(cart.sram_enabled());
    cart.write(0x5ffd, 0x81, 0);
    assert_eq!(cart.read(0x5ffd), 0x81);
    let version = cart.sram().unwrap().version();
    cart.write(0x5ffe, 0x4d, 0);
    cart.write(0x5fff, 0x69, 0);
    assert_eq!(cart.sram().unwrap().version(), version);
    assert_eq!(cart.read(0x5ffe), 0x4d);
    assert_eq!(cart.read(0x5fff), 0x69);
    assert_eq!(cart.read(0x6000), 0xff);
    assert_eq!(
        cart.write(0x7ff4, 0x10, 0).effect,
        Some(AudioWrite::FmSelect { value: 0x10 })
    );
    assert_eq!(
        cart.write(0x7ff5, 0x63, 0).effect,
        Some(AudioWrite::FmData { value: 0x63 })
    );
    cart.write(0x7ff6, 0x10, 0);
    assert!(!cart.sram_enabled());
    cart.write(0x5ffe, 0x4d, 0);
    cart.write(0x5fff, 0x69, 0);
    assert!(!cart.sram_enabled()); // Write-protect control also locks magic.
    cart.write(0x7ff6, 0, 0);
    cart.write(0x5ffe, 0x4d, 0);
    cart.write(0x5fff, 0x69, 0);
    assert_eq!(cart.read(0x5ffd), 0x81);
    cart.reset(0);
    assert_eq!(cart.sram().unwrap().read(8189), 0x81);
}

#[test]
fn sram_bounds_and_revision_acknowledgement_cannot_erase_newer_changes() {
    let mut sram = Sram::new(16, 0xff);
    assert!(!sram.write(16, 0));
    assert_eq!(sram.read(16), 0xff);
    assert!(!sram.dirty());
    assert!(!sram.write(0, 0xff));
    sram.write(0, 1);
    let saved_version = sram.version();
    let saved = sram.bytes().to_vec();
    sram.write(1, 2);
    assert!(!sram.mark_clean_if_version(saved_version));
    assert!(sram.dirty());
    let before = sram.clone();
    assert!(sram.load_bytes(&saved[..15]).is_err());
    assert_eq!(sram, before);
    assert!(sram.mark_clean_if_version(sram.version()));
    assert!(!sram.dirty());
}

#[test]
fn optional_mapper_trace_is_bounded_and_never_changes_mapping_or_sram() {
    let kind = MapperKind::Ascii16Sram2;
    let (mut plain, mut traced) = (
        Cartridge::new(kind, tagged_rom(8, 16384)).unwrap(),
        Cartridge::new(kind, tagged_rom(8, 16384)).unwrap(),
    );
    traced
        .set_trace(Some(CartridgeTraceConfig {
            start_cycle: 10,
            end_cycle: Some(30),
            max_events: 2,
            sram: true,
            ..Default::default()
        }))
        .unwrap();
    for cart in [&mut plain, &mut traced] {
        cart.write(0x7000, 0x10, 0);
        for cycle in 1..40 {
            cart.write(0x8000 + cycle as u16, cycle as u8, cycle);
        }
    }
    assert_eq!(plain.snapshot(), traced.snapshot());
    assert_eq!(
        plain.sram().unwrap().bytes(),
        traced.sram().unwrap().bytes()
    );
    let trace = traced.trace().unwrap();
    assert_eq!(trace.events().len(), 2);
    assert!(trace.dropped() > 0);
    assert!(
        trace
            .events()
            .iter()
            .all(|event| (10..30).contains(&event.cycle))
    );
}

fn machine(program: &[u8]) -> Machine {
    let mut bios = vec![0; 32768];
    bios[..program.len()].copy_from_slice(program);
    Machine::new(BiosImages {
        bios,
        extension: vec![0; 16384],
        disk: vec![0; 16384],
        kanji_driver: vec![0; 32768],
        music: vec![0; 16384],
        kanji_font: vec![0; 262144],
        firmware: vec![0; 1048576],
    })
    .unwrap()
}
fn out(program: &mut Vec<u8>, port: u8, value: u8) {
    program.extend([0x3e, value, 0xd3, port]);
}
fn store(program: &mut Vec<u8>, address: u16, value: u8) {
    let [lo, hi] = address.to_le_bytes();
    program.extend([0x3e, value, 0x32, lo, hi]);
}
fn read_into_ram(program: &mut Vec<u8>, address: u16, target: u16) {
    let [lo, hi] = address.to_le_bytes();
    let [dstlo, dsthi] = target.to_le_bytes();
    program.extend([0x3a, lo, hi, 0x32, dstlo, dsthi]);
}
fn run(machine: &mut Machine) {
    for _ in 0..10_000 {
        machine.step();
        if machine.cpu.halted {
            return;
        }
    }
    panic!("synthetic cartridge program did not halt");
}

#[test]
fn z80_program_selects_two_independent_sram_slots_and_roundtrips_a_save_into_a_fresh_vm() {
    let mut program = Vec::new();
    out(&mut program, 0xa8, 0xd4);
    store(&mut program, 0x7000, 0x20);
    store(&mut program, 0x8005, 0xa1);
    read_into_ram(&mut program, 0x8005, 0xc000);
    out(&mut program, 0xa8, 0xe8);
    store(&mut program, 0x7000, 0x10);
    store(&mut program, 0x8005, 0xb2);
    read_into_ram(&mut program, 0x8005, 0xc001);
    out(&mut program, 0xa8, 0xd4);
    read_into_ram(&mut program, 0x8005, 0xc002);
    program.push(0x76);
    let mut vm = machine(&program);
    vm.bus
        .load_cartridge(1, MapperKind::Ascii8Sram8, tagged_rom(32, 8192))
        .unwrap();
    vm.bus
        .load_cartridge(2, MapperKind::Ascii16Sram2, tagged_rom(8, 16384))
        .unwrap();
    run(&mut vm);
    assert_eq!(
        [
            vm.bus.read_memory(0xc000),
            vm.bus.read_memory(0xc001),
            vm.bus.read_memory(0xc002)
        ],
        [0xa1, 0xb2, 0xa1]
    );
    assert_eq!(vm.bus.cartridge(2).unwrap().sram().unwrap().read(5), 0xb2);
    let sram = vm.bus.cartridge(1).unwrap().sram().unwrap();
    let version = sram.version();
    let bytes = sram.bytes().to_vec();
    let scratch = TempWorkspace::new("cartridge-review");
    let policy = WritePolicy::battery(scratch.path()).unwrap();
    let relative = "local/saves/slot1.sram";
    let (mut file, _) =
        PersistentFile::open(Path::new(&relative), 8192, 0xff, true, &policy).unwrap();
    file.commit(&bytes).unwrap();
    assert!(
        vm.bus
            .cartridge_mut(1)
            .unwrap()
            .sram_mut()
            .unwrap()
            .mark_clean_if_version(version)
    );
    assert!(vm.bus.unload_cartridge(1).unwrap().is_some());
    let (_, loaded) =
        PersistentFile::open(Path::new(&relative), 8192, 0xff, false, &policy).unwrap();
    let mut second_program = Vec::new();
    out(&mut second_program, 0xa8, 0xd4);
    store(&mut second_program, 0x7000, 0x20);
    read_into_ram(&mut second_program, 0x8005, 0xc000);
    second_program.push(0x76);
    let mut fresh = machine(&second_program);
    let mut restored = Cartridge::new(MapperKind::Ascii8Sram8, tagged_rom(32, 8192)).unwrap();
    restored.sram_mut().unwrap().load_bytes(&loaded).unwrap();
    fresh.bus.insert_cartridge(1, restored).unwrap();
    run(&mut fresh);
    assert_eq!(fresh.bus.read_memory(0xc000), 0xa1);
    assert!(!fresh.bus.cartridge(1).unwrap().sram().unwrap().dirty());
}

#[test]
fn dirty_slot_replacement_and_removal_fail_without_changing_either_connector() {
    let mut vm = machine(&[0x76]);
    vm.bus
        .load_cartridge(1, MapperKind::FmPac, tagged_rom(1, 16384))
        .unwrap();
    vm.bus
        .load_cartridge(2, MapperKind::KonamiScc, tagged_rom(4, 8192))
        .unwrap();
    vm.bus.output(0xa8, 0xc4);
    vm.bus.write_memory(0x5ffe, 0x4d);
    vm.bus.write_memory(0x5fff, 0x69);
    vm.bus.write_memory(0x4000, 0x91);
    let before = vm.bus.cartridge(1).unwrap().snapshot();
    let other = vm.bus.cartridge(2).unwrap().snapshot();
    assert!(vm.bus.unload_cartridge(1).is_err());
    assert!(
        vm.bus
            .load_cartridge(1, MapperKind::Mirrored, tagged_rom(2, 8192))
            .is_err()
    );
    assert!(
        vm.bus
            .load_cartridge(0, MapperKind::Mirrored, tagged_rom(2, 8192))
            .is_err()
    );
    assert_eq!(vm.bus.cartridge(1).unwrap().snapshot(), before);
    assert_eq!(vm.bus.cartridge(2).unwrap().snapshot(), other);
    assert!(vm.bus.audio.fmpac(1).is_some());
    assert!(vm.bus.audio.scc_in_slot(2).is_some());
    vm.bus.reset_cartridge(1).unwrap();
    assert_eq!(vm.bus.cartridge(1).unwrap().sram().unwrap().read(0), 0x91);
    assert!(vm.bus.cartridge(1).unwrap().sram().unwrap().dirty());
    assert!(!vm.bus.cartridge(1).unwrap().sram_enabled());
}

#[test]
fn z80_memory_fm_accesses_are_slot_local_and_shared_ports_obey_each_enable_gate() {
    let mut program = Vec::new();
    out(&mut program, 0xa8, 0xc4);
    store(&mut program, 0x7ff4, 0x10);
    store(&mut program, 0x7ff5, 0x11);
    out(&mut program, 0xa8, 0xc8);
    store(&mut program, 0x7ff4, 0x10);
    store(&mut program, 0x7ff5, 0x22);
    store(&mut program, 0x7ff6, 1);
    out(&mut program, 0x7c, 0x10);
    program.extend([0; 4]);
    out(&mut program, 0x7d, 0x33);
    program.push(0x76);
    let mut vm = machine(&program);
    for slot in 1..=2 {
        vm.bus
            .load_cartridge(slot, MapperKind::FmPac, tagged_rom(1, 16384))
            .unwrap();
    }
    run(&mut vm);
    assert_eq!(vm.bus.audio.fmpac(1).unwrap().register_value(0x10), 0x11);
    assert_eq!(vm.bus.audio.fmpac(2).unwrap().register_value(0x10), 0x33);
    assert_eq!(vm.bus.audio.ym2413().register_value(0x10), 0x33);
    vm.bus.output(0xa8, 0xc4);
    vm.bus.write_memory(0x7ff6, 1);
    vm.bus.output(0xa8, 0xc8);
    vm.bus.write_memory(0x7ff6, 0);
    vm.bus.output(0x7d, 0x44);
    assert_eq!(vm.bus.audio.fmpac(1).unwrap().register_value(0x10), 0x44);
    assert_eq!(vm.bus.audio.fmpac(2).unwrap().register_value(0x10), 0x33);
    assert_eq!(vm.bus.audio.ym2413().register_value(0x10), 0x44);
}

#[test]
fn two_slot_scc_programs_feed_independent_wave_engines_and_sum_to_pcm() {
    let mut program = Vec::new();
    for (primary, wave) in [(0xd0, 64), (0xe0, 32)] {
        out(&mut program, 0xa8, primary);
        store(&mut program, 0x9000, 0xbf);
        for offset in 0..32 {
            store(&mut program, 0x9800 + offset, wave);
        }
        for (address, value) in [(0x9880, 31), (0x9881, 0), (0x988a, 15), (0x988f, 1)] {
            store(&mut program, address, value);
        }
    }
    program.push(0x76);
    let mut vm = machine(&program);
    vm.bus
        .audio
        .configure(
            48_000,
            MixConfig {
                psg_gain: 0,
                scc_gain: 256,
                ym2413_gain: 0,
                master_gain: 256,
                dc_block: false,
            },
        )
        .unwrap();
    vm.bus
        .audio
        .configure_capture(Some(CaptureConfig {
            max_samples: 2000,
            ..Default::default()
        }))
        .unwrap();
    for slot in 1..=2 {
        vm.bus
            .load_cartridge(slot, MapperKind::KonamiScc, tagged_rom(4, 8192))
            .unwrap();
    }
    run(&mut vm);
    for _ in 0..1000 {
        vm.step();
    }
    assert_eq!(vm.bus.audio.scc_in_slot(1).unwrap().sample(), 60);
    assert_eq!(vm.bus.audio.scc_in_slot(2).unwrap().sample(), 30);
    assert_eq!(vm.bus.audio.capture().unwrap().samples().last(), Some(&90));
    vm.bus.unload_cartridge(1).unwrap();
    for _ in 0..100 {
        vm.step();
    }
    assert!(vm.bus.audio.scc_in_slot(1).is_none());
    assert_eq!(vm.bus.audio.capture().unwrap().samples().last(), Some(&30));
}
