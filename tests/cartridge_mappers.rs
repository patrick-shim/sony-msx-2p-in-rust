use sony_msx::devices::{
    cartridge::{
        AudioWrite, Cartridge, MapperKind,
        konami_scc::KonamiSccRom,
        trace::{CartridgeTraceConfig, Event},
    },
    sram::Sram,
};

fn image(banks: usize) -> Vec<u8> {
    let mut bytes = vec![0; banks * 8192];
    for (index, bank) in bytes.as_chunks_mut::<8192>().0.iter_mut().enumerate() {
        bank.fill(index as u8);
    }
    bytes
}
fn cartridge(kind: MapperKind, banks: usize) -> Cartridge {
    Cartridge::new(kind, image(banks)).unwrap()
}
fn pages(cart: &Cartridge) -> [u8; 8] {
    core::array::from_fn(|slot| cart.read((slot as u16) * 8192))
}

#[test]
fn sram_dirty_revisions_bounds_and_atomic_baseline_loading() {
    let mut sram = Sram::new(8, 0xff);
    assert!(!sram.dirty());
    assert_eq!(sram.version(), 0);
    assert!(!sram.write(0, 0xff));
    assert!(!sram.write(usize::MAX, 0));
    assert_eq!(sram.read(8), 0xff);
    assert_eq!(sram.version(), 0);
    assert!(sram.write(2, 7));
    assert_eq!(sram.version(), 1);
    let version = sram.version();
    assert!(sram.write(3, 9));
    assert!(!sram.mark_clean_if_version(version));
    assert!(sram.dirty());
    let before = sram.clone();
    let error = sram.load_bytes(&[1, 2, 3]).unwrap_err();
    assert_eq!(error.expected, 8);
    assert_eq!(error.actual, 3);
    assert_eq!(sram, before);
    assert!(sram.mark_clean_if_version(sram.version()));
    assert!(!sram.dirty());
    let version = sram.version();
    sram.load_bytes(&[5; 8]).unwrap();
    assert_eq!(sram.bytes(), [5; 8]);
    assert_eq!(sram.version(), version + 1);
    assert!(!sram.dirty());
    sram.load_bytes(&[5; 8]).unwrap();
    assert_eq!(sram.version(), version + 1);
    let empty = Sram::new(0, 0);
    assert!(empty.is_empty());
    assert_eq!(empty.read(0), 0xff);
}

#[test]
fn mapper_names_are_explicit_and_invalid_images_are_never_padded() {
    for kind in MapperKind::ALL {
        assert_eq!(kind.name().parse::<MapperKind>().unwrap(), kind);
        assert_eq!(
            kind.name()
                .to_ascii_lowercase()
                .parse::<MapperKind>()
                .unwrap(),
            kind
        );
        for size in [
            0,
            kind.bank_size() - 1,
            kind.max_rom_size() + kind.bank_size(),
        ] {
            assert!(
                Cartridge::new(kind, vec![0; size]).is_err(),
                "{kind} {size}"
            );
        }
    }
    assert!("guess".parse::<MapperKind>().is_err());
    assert!(" ASCII8".parse::<MapperKind>().is_err());
    assert!(Cartridge::new(MapperKind::Ascii8Sram8, image(3)).is_err());
    assert!(Cartridge::new(MapperKind::Normal, image(3)).is_err());
    assert!(Cartridge::new(MapperKind::Normal, image(5)).is_err());
}

#[test]
fn page2_plain_rom_has_only_its_fixed_window_and_eight_k_repeats_inside_that_page() {
    for banks in [1, 2] {
        let mut cart = cartridge(MapperKind::Page2, banks);
        assert_eq!(
            pages(&cart),
            if banks == 1 {
                [255, 255, 255, 255, 0, 0, 255, 255]
            } else {
                [255, 255, 255, 255, 0, 1, 255, 255]
            }
        );
        for address in [0, 0x4000, 0x6000, 0x8000, 0xa000, 0xc000, 0xffff] {
            cart.write(address, 7, 100);
        }
        cart.reset(101);
        assert_eq!(cart.peek(0x8000), 0);
        assert_eq!(cart.peek(0xa000), if banks == 1 { 0 } else { 1 });
        assert_eq!(cart.peek(0x7fff), 255);
        assert_eq!(cart.peek(0xc000), 255);
    }
    assert!(Cartridge::new(MapperKind::Page2, image(3)).is_err());
    assert_eq!("Page2".parse::<MapperKind>().unwrap(), MapperKind::Page2);
}

#[test]
fn mirrored_rom_has_explicit_zero_origin_and_conditional_odd_size_fallback() {
    let mut cart = cartridge(MapperKind::Mirrored, 3);
    assert_eq!(pages(&cart), [0, 1, 2, 2, 0, 0, 2, 2]);
    let before = cart.snapshot();
    for address in 0..=u16::MAX {
        cart.write(address, 0xa5, 0);
    }
    assert_eq!(cart.snapshot(), before);
    assert_eq!(cart.rom(), image(3));
    assert_eq!(
        pages(&cartridge(MapperKind::Mirrored, 4)),
        [0, 1, 2, 3, 0, 1, 2, 3]
    );
    assert_eq!(
        pages(&cartridge(MapperKind::Mirrored, 8)),
        [0, 1, 2, 3, 4, 5, 6, 7]
    );
}

#[test]
fn mirrored_4000_preserves_origin_across_all_pages_writes_and_reset() {
    for (banks, expected) in [(4, [2, 3, 0, 1, 2, 3, 0, 1]), (6, [4, 5, 0, 1, 2, 3, 4, 5])] {
        let mut cart = cartridge(MapperKind::Mirrored4000, banks);
        assert_eq!(pages(&cart), expected);
        for address in 0..=u16::MAX {
            cart.write(address, 0xa5, 1);
        }
        cart.reset(2);
        assert_eq!(pages(&cart), expected);
        assert_eq!(cart.rom(), image(banks));
    }
    for banks in [1, 2] {
        assert_eq!(
            pages(&cartridge(MapperKind::Mirrored4000, banks)),
            pages(&cartridge(MapperKind::Mirrored, banks))
        );
    }
    assert!(Cartridge::new(MapperKind::Mirrored4000, image(7)).is_err());
    assert!(Cartridge::new(MapperKind::Mirrored4000, image(8)).is_err());
}

#[test]
fn normal_fixed_dump_placement_is_distinct_from_mirrored_and_never_guesses_headers() {
    for (banks, expected) in [
        (1, [255, 255, 0, 0, 255, 255, 255, 255]),
        (2, [255, 255, 0, 1, 255, 255, 255, 255]),
        (4, [255, 255, 0, 1, 2, 3, 255, 255]),
        (6, [0, 1, 2, 3, 4, 5, 255, 255]),
        (8, [0, 1, 2, 3, 4, 5, 6, 7]),
    ] {
        let mut cart = cartridge(MapperKind::Normal, banks);
        assert_eq!(pages(&cart), expected);
        cart.write(0x6000, 7, 0);
        assert_eq!(pages(&cart), expected);
    }
}

#[test]
fn generic_eight_k_has_eight_independent_write_decoders_including_unmapped_pages() {
    let mut cart = cartridge(MapperKind::Generic8k, 6);
    assert_eq!(pages(&cart), [255, 255, 0, 1, 2, 3, 255, 255]);
    for slot in 0..8u16 {
        cart.write(slot * 8192 + 0x1fff, 3, u64::from(slot));
    }
    // Bank 3 is valid directly. An unconditional AND with (6-1) would give 1.
    assert_eq!(pages(&cart), [3; 8]);
    cart.write(0x0000, 7, 10);
    cart.write(0xffff, 6, 10);
    assert_eq!(cart.read(0), 5);
    assert_eq!(cart.read(0xffff), 4);
    cart.reset(11);
    assert_eq!(pages(&cart), [255, 255, 0, 1, 2, 3, 255, 255]);
}

#[test]
fn generic_sixteen_k_updates_both_halves_and_all_four_cpu_pages() {
    let mut cart = cartridge(MapperKind::Generic16k, 6);
    assert_eq!(pages(&cart), [255, 255, 0, 1, 2, 3, 255, 255]);
    cart.write(0, 2, 1);
    cart.write(0xffff, 1, 2);
    assert_eq!(pages(&cart), [4, 5, 0, 1, 2, 3, 2, 3]);
    cart.write(0x7fff, 1, 3);
    assert_eq!(cart.read(0x4000), 2);
    assert_eq!(cart.read(0x6000), 3);
    cart.write(0x8000, 3, 4); // A 48K image: conditional mask resolves bank 3 to 2.
    assert_eq!(cart.read(0x8000), 4);
    assert_eq!(cart.read(0xa000), 5);
}

#[test]
fn ascii_eight_k_decode_covers_exact_four_two_k_control_windows() {
    let mut cart = cartridge(MapperKind::Ascii8, 16);
    assert_eq!(pages(&cart), [255, 255, 0, 0, 0, 0, 255, 255]);
    for (address, value, region) in [
        (0x6000, 3, 0),
        (0x67ff, 4, 0),
        (0x6800, 5, 1),
        (0x6fff, 6, 1),
        (0x7000, 7, 2),
        (0x77ff, 8, 2),
        (0x7800, 9, 3),
        (0x7fff, 10, 3),
    ] {
        cart.write(address, value, 0);
        assert_eq!(cart.read(0x4000 + region * 8192), value);
    }
    let before = cart.snapshot();
    for address in [0, 0x4000, 0x5fff, 0x8000, 0x9000, 0xbfff, 0xc000, 0xffff] {
        cart.write(address, 15, 0);
    }
    assert_eq!(cart.snapshot(), before);
}

#[test]
fn ascii_sixteen_k_starts_both_windows_at_zero_and_keeps_decoder_holes() {
    let mut cart = cartridge(MapperKind::Ascii16, 8);
    assert_eq!(pages(&cart), [255, 255, 0, 1, 0, 1, 255, 255]);
    for address in [0x6000, 0x67ff] {
        cart.write(address, 2, 0);
    }
    for address in [0x7000, 0x77ff] {
        cart.write(address, 3, 0);
    }
    assert_eq!(pages(&cart), [255, 255, 4, 5, 6, 7, 255, 255]);
    let before = cart.snapshot();
    for address in [0x5fff, 0x6800, 0x6fff, 0x7800, 0x7fff, 0x8000] {
        cart.write(address, 1, 0);
    }
    assert_eq!(cart.snapshot(), before);
}

#[test]
fn konami_fixed_bank_and_distinct_mirrors_preserve_absent_bank_open_bus() {
    let mut cart = cartridge(MapperKind::Konami, 3);
    assert_eq!(pages(&cart), [0, 1, 0, 1, 2, 255, 2, 255]);
    cart.write(0x5fff, 2, 0);
    assert_eq!(cart.read(0x4000), 0);
    cart.write(0x6fff, 2, 0);
    assert_eq!(cart.read(0x6000), 2);
    assert_eq!(cart.read(0x2000), 2);
    cart.write(0x9fff, 31, 0);
    assert_eq!(cart.read(0x8000), 255);
    assert_eq!(cart.read(0xc000), 255);
    cart.write(0xbfff, 32, 0);
    assert_eq!(cart.read(0xa000), 0); // Five physical bank lines wrap 32 to 0.
    assert_eq!(cart.read(0xe000), 0);
    let before = cart.snapshot();
    for address in [0, 0x4000, 0x5fff, 0xc000, 0xffff] {
        cart.write(address, 2, 0);
    }
    assert_eq!(cart.snapshot(), before);
}

#[test]
fn scc_window_enable_mirrors_and_audio_actions_match_the_compatibility_mapper() {
    for banks in [4, 16, 64] {
        let mut cart = cartridge(MapperKind::KonamiScc, banks);
        let mut old = KonamiSccRom::new(image(banks)).unwrap();
        for value in 0..=255u8 {
            for address in [0x5000, 0x77ff, 0x97ff, 0xb000] {
                cart.write(address, value, 0);
                old.write_bank(address, value);
            }
            assert_eq!(cart.banks(), old.banks());
            for address in [0, 0x2000, 0x4000, 0x6000, 0x8000, 0xa000, 0xc000, 0xe000] {
                assert_eq!(cart.read(address), old.read_rom(address));
            }
            assert_eq!(cart.scc_address(0x9800), old.scc_address(0x9800));
        }
    }
    let mut cart = cartridge(MapperKind::KonamiScc, 8);
    assert_eq!(pages(&cart), [2, 3, 0, 1, 2, 3, 0, 1]);
    cart.write(0x9000, 0xbf, 0);
    assert!(cart.scc_address(0x9800));
    assert!(cart.scc_address(0x9fff));
    assert!(!cart.scc_address(0x1800));
    assert_eq!(cart.read(0x1800), 7);
    assert_eq!(cart.read(0x9800), 255); // machine supplies SCC read, never ROM.
    assert_eq!(
        cart.write(0x9ae0, 0x40, 1).effect,
        Some(AudioWrite::Scc {
            register: 0xe0,
            value: 0x40
        })
    );
    assert_eq!(
        cart.write(0x98ff, 1, 1).effect,
        Some(AudioWrite::Scc {
            register: 0xff,
            value: 1
        })
    );
    cart.write(0x9000, 0, 2);
    assert!(!cart.scc_enabled());
    assert_eq!(cart.write(0x98ff, 1, 2).effect, None);
}

#[test]
fn ascii_eight_k_sram_selects_the_documented_line_and_writes_only_upper_page() {
    for (kind, size) in [
        (MapperKind::Ascii8Sram2, 2048),
        (MapperKind::Ascii8Sram8, 8192),
    ] {
        for (rom_banks, select) in [(32, 0x20), (128, 0x80)] {
            let mut cart = cartridge(kind, rom_banks);
            assert_eq!(cart.sram().unwrap().len(), size);
            assert_eq!(cart.snapshot().sram_select_bit, select);
            cart.write(0x6000, select, 0); // Read-only SRAM at 4000.
            cart.write(0x7000, select, 0); // Writable SRAM at 8000.
            cart.write(0x7800, select, 0); // The same SRAM at A000.
            assert_eq!(cart.read(0x4000), 0xff);
            cart.write(0x4000, 1, 0);
            assert!(!cart.sram().unwrap().dirty());
            cart.write(0x8000, 7, 0);
            assert_eq!(cart.read(0x4000), 7);
            assert_eq!(cart.read(0xa000), 7);
            cart.write(0xbfff, 9, 0);
            assert_eq!(cart.read(0x8000 + (size - 1) as u16), 9);
            if size == 2048 {
                assert_eq!(cart.read(0x87ff), 9);
                assert_eq!(cart.read(0x8fff), 9);
            }
            assert!(cart.sram().unwrap().dirty());
            let data = cart.sram().unwrap().bytes().to_vec();
            let version = cart.sram().unwrap().version();
            cart.reset(1);
            assert!(!cart.sram_enabled());
            assert_eq!(cart.sram().unwrap().bytes(), data);
            assert_eq!(cart.sram().unwrap().version(), version);
            assert!(cart.sram().unwrap().dirty());
            assert_eq!(cart.read(0x8000), 0);
        }
    }
}

#[test]
fn ascii_sixteen_k_sram_uses_fixed_bit_four_and_small_ram_mirrors() {
    for (kind, size) in [
        (MapperKind::Ascii16Sram2, 2048),
        (MapperKind::Ascii16Sram8, 8192),
    ] {
        let mut cart = cartridge(kind, 16); // Hydlide's 128K ROM: eight 16K banks.
        assert_eq!(cart.snapshot().sram_select_bit, 0x10);
        cart.write(0x6000, 0x10, 0);
        cart.write(0x7000, 0x10, 0);
        cart.write(0x4000, 7, 0);
        cart.write(0x6800, 7, 0); // Decoder hole does not write page 1 SRAM.
        assert!(!cart.sram().unwrap().dirty());
        cart.write(0xbfff, 0x42, 0);
        for base in (0x8000..0xc000).step_by(size) {
            assert_eq!(cart.read((base + size - 1) as u16), 0x42);
        }
        assert_eq!(cart.read(0x4000 + (size - 1) as u16), 0x42);
        cart.write(0x7000, 8, 0); // Bit 3 selects ROM; the absent bank wraps to 0.
        assert_eq!(cart.read(0x8000), 0);
        cart.write(0x7000, 0x20, 0); // Unused upper bits are ignored.
        assert_eq!(cart.read(0x8000), 0);
        cart.write(0x7000, 0xff, 0);
        assert_eq!(cart.read(0x8000 + (size - 1) as u16), 0x42);
    }
}

#[test]
fn fmpac_unlock_requires_both_magic_bytes_and_keeps_latches_out_of_sram() {
    let mut cart = cartridge(MapperKind::FmPac, 8);
    assert_eq!(cart.sram().unwrap().len(), 8190);
    assert!(!cart.sram_enabled());
    assert_eq!(cart.read(0x5ffe), 0);
    cart.write(0x5ffe, 0x4d, 0);
    assert!(!cart.sram_enabled());
    cart.write(0x4000, 7, 0);
    assert!(!cart.sram().unwrap().dirty());
    cart.write(0x5fff, 0x69, 0);
    assert!(cart.sram_enabled());
    assert_eq!(cart.read(0x5ffe), 0x4d);
    assert_eq!(cart.read(0x5fff), 0x69);
    cart.write(0x4000, 7, 0);
    cart.write(0x5ffd, 9, 0);
    assert_eq!(cart.sram().unwrap().bytes()[0], 7);
    assert_eq!(cart.sram().unwrap().bytes()[8189], 9);
    assert_eq!(cart.read(0x6000), 255);
    assert_eq!(cart.read(0x7ff6), 0);
    assert_eq!(cart.read(0x7ff7), 0);
    cart.write(0x5ffe, 0, 0);
    assert!(!cart.sram_enabled());
    assert_eq!(cart.read(0x4000), 0);
    assert!(cart.sram().unwrap().dirty());
    assert_eq!(cart.rom(), image(8));
}

#[test]
fn fmpac_force_lock_io_control_and_memory_opll_actions_are_independent() {
    let mut cart = cartridge(MapperKind::FmPac, 2);
    assert!(!cart.fm_io_enabled());
    assert_eq!(
        cart.write(0x7ff4, 0x20, 0).effect,
        Some(AudioWrite::FmSelect { value: 0x20 })
    );
    assert_eq!(
        cart.write(0x7ff5, 0x10, 0).effect,
        Some(AudioWrite::FmData { value: 0x10 })
    );
    cart.write(0x7ff6, 0xff, 0);
    assert_eq!(cart.read(0x7ff6), 0x11);
    assert!(cart.fm_io_enabled());
    cart.write(0x5ffe, 0x4d, 0);
    cart.write(0x5fff, 0x69, 0);
    assert!(!cart.sram_enabled());
    assert_eq!(cart.snapshot().magic, [0, 0]);
    cart.write(0x7ff6, 1, 0);
    cart.write(0x5ffe, 0x4d, 0);
    cart.write(0x5fff, 0x69, 0);
    assert!(cart.sram_enabled());
    assert!(cart.fm_io_enabled());
    assert_eq!(
        cart.write(0x7ff5, 0x11, 0).effect,
        Some(AudioWrite::FmData { value: 0x11 })
    );
    cart.write(0x7ff6, 0x10, 0);
    assert!(!cart.sram_enabled());
    assert!(!cart.fm_io_enabled());
    assert_eq!(cart.snapshot().magic, [0, 0]);
    for address in [0x0000, 0x1ffe, 0x3fff, 0x8000, 0xbff4, 0xffff] {
        assert_eq!(cart.read(address), 255);
        assert_eq!(cart.write(address, 0xff, 0).effect, None);
    }
}

#[test]
fn fmpac_rom_banks_are_masked_and_small_odd_images_preserve_reference_wrap() {
    for bank_count in 1..=4 {
        let mut cart = cartridge(MapperKind::FmPac, bank_count * 2);
        for value in 0..=255u8 {
            cart.write(0x7ff7, value, 0);
            assert_eq!(cart.read(0x7ff7), value & 3);
            assert_eq!(
                cart.read(0x4000),
                ((usize::from(value & 3) % bank_count) * 2) as u8
            );
        }
        cart.write(0x5ffe, 0x4d, 0);
        cart.write(0x5fff, 0x69, 0);
        cart.write(0x4000, 0x42, 0);
        cart.write(0x7ff7, 2, 0);
        assert_eq!(cart.read(0x4000), 0x42);
        cart.write(0x7ff6, 1, 0);
        let before = cart.sram().unwrap().clone();
        cart.reset(10);
        assert_eq!(cart.read(0x7ff7), 0);
        assert_eq!(cart.read(0x7ff6), 0);
        assert!(!cart.sram_enabled());
        assert_eq!(cart.sram().unwrap(), &before);
    }
}

#[test]
fn tracing_is_bounded_filtered_optional_and_cannot_change_mapper_or_sram() {
    let mut plain = cartridge(MapperKind::Ascii8Sram2, 32);
    let mut traced = cartridge(MapperKind::Ascii8Sram2, 32);
    traced
        .set_trace(Some(CartridgeTraceConfig {
            start_cycle: 10,
            end_cycle: Some(30),
            max_events: 3,
            sram: true,
            ..Default::default()
        }))
        .unwrap();
    for cart in [&mut plain, &mut traced] {
        cart.write(0x7000, 0x20, 9);
        cart.write(0x8000, 0xff, 10);
        cart.write(0x8000, 1, 11);
        cart.write(0x8001, 2, 12);
        cart.write(0x7000, 3, 30);
    }
    assert!(plain.trace().is_none());
    assert_eq!(plain.snapshot(), traced.snapshot());
    assert_eq!(plain.sram().unwrap(), traced.sram().unwrap());
    let events = traced.trace().unwrap().events().to_vec();
    assert_eq!(events.len(), 3);
    assert_eq!(traced.trace().unwrap().dropped(), 1);
    assert!(events.iter().all(|entry| (10..30).contains(&entry.cycle)));
    assert!(matches!(
        events[0].event,
        Event::SramWrite { changed: false, .. }
    ));
    assert!(matches!(
        events[2].event,
        Event::SramDirty { dirty: true, .. }
    ));
    assert!(
        traced
            .set_trace(Some(CartridgeTraceConfig {
                max_events: 1_000_001,
                ..Default::default()
            }))
            .is_err()
    );
    assert_eq!(traced.trace().unwrap().events(), events);
    assert!(
        traced
            .set_trace(Some(CartridgeTraceConfig {
                start_cycle: 5,
                end_cycle: Some(5),
                ..Default::default()
            }))
            .is_err()
    );
    assert_eq!(traced.trace().unwrap().events(), events);
    traced.set_trace(None).unwrap();
    assert!(traced.trace().is_none());
}

#[test]
fn absent_konami_banks_and_scc_control_have_explicit_trace_categories() {
    let mut cart = cartridge(MapperKind::Konami, 3);
    cart.set_trace(Some(CartridgeTraceConfig::default()))
        .unwrap();
    cart.write(0x8000, 31, 1);
    assert!(
        cart.trace()
            .unwrap()
            .events()
            .iter()
            .any(|entry| matches!(entry.event, Event::Error { .. }))
    );
    let mut scc = cartridge(MapperKind::KonamiScc, 4);
    scc.set_trace(Some(CartridgeTraceConfig {
        banks: false,
        ..Default::default()
    }))
    .unwrap();
    scc.write(0x9000, 0x3f, 1);
    assert!(matches!(
        scc.trace().unwrap().events()[0].event,
        Event::Control {
            scc_enabled: true,
            ..
        }
    ));
}

fn blank_machine() -> sony_msx::machine::Machine {
    sony_msx::machine::Machine::new(sony_msx::machine::BiosImages {
        bios: vec![0; 32768],
        extension: vec![0; 16384],
        disk: vec![0; 16384],
        kanji_driver: vec![0; 32768],
        music: vec![0; 16384],
        kanji_font: vec![0; 262144],
        firmware: vec![0; 1048576],
    })
    .unwrap()
}

#[test]
fn legacy_scc_loader_preserves_strict_size_validation_before_replacing_a_live_cart() {
    let mut vm = blank_machine();
    vm.bus.load_scc_cartridge(image(4)).unwrap();
    vm.bus.slots.primary = 0x10;
    vm.bus.write_memory(0x9000, 0x3f);
    vm.bus.write_memory(0x9800, 0x42);
    for _ in 0..7 {
        vm.step();
    }
    let mapper = vm.bus.cartridge(1).unwrap().snapshot();
    let audio = vm.bus.audio.snapshot();
    let chip = vm.bus.audio.scc().unwrap().snapshot();
    for invalid_banks in [1, 2, 3, 6, 65] {
        assert!(
            vm.bus.load_scc_cartridge(image(invalid_banks)).is_err(),
            "legacy accepted{invalid_banks}banks"
        );
        assert_eq!(vm.bus.cartridge(1).unwrap().snapshot(), mapper);
        assert_eq!(vm.bus.audio.snapshot(), audio);
        assert_eq!(vm.bus.audio.scc().unwrap().snapshot(), chip);
    }
    // The general typed mapper supports whole-bank odd images explicitly.
    assert!(Cartridge::new(MapperKind::KonamiScc, image(3)).is_ok());
}

#[test]
fn firmware_and_s1985_resets_preserve_changed_battery_bytes_and_exact_load_baselines() {
    use sony_msx::devices::{chipset::S1985, firmware::Firmware};
    let mut firmware = Firmware::new(vec![0xa5; 1048576]);
    firmware.write(0, 7);
    assert!(!firmware.sram().dirty()); // SRAM is disabled at reset.
    firmware.write(0x4fff, 0x80);
    firmware.write(0, 0x12);
    firmware.write(0x3fff, 0x34);
    let saved = firmware.sram().bytes().to_vec();
    let version = firmware.sram().version();
    assert_eq!(firmware.read(0), 0x12);
    assert_eq!(firmware.read(0x3fff), 0x34);
    firmware.reset();
    assert_eq!(firmware.read(0), 0xff);
    assert_eq!(firmware.sram().bytes(), saved);
    assert_eq!(firmware.sram().version(), version);
    assert!(firmware.sram().dirty());
    let mut fresh = Firmware::new(vec![0xa5; 1048576]);
    assert!(fresh.sram_mut().load_bytes(&saved[..8192]).is_err());
    fresh.sram_mut().load_bytes(&saved).unwrap();
    fresh.write(0x4fff, 0x80);
    assert_eq!(fresh.read(0), 0x12);
    assert_eq!(fresh.read(0x3fff), 0x34);
    assert!(!fresh.sram().dirty());
    assert_eq!(fresh.image(), vec![0xa5; 1048576]);

    let mut chipset = S1985::default();
    chipset.write(0x42, 0x12); // Writes are ignored before selecting manufacturer FE.
    assert!(!chipset.sram().dirty());
    chipset.write(0x40, 0xfe);
    chipset.write(0x41, 0xff); // The address latch has only four bits.
    chipset.write(0x42, 0x56);
    chipset.write(0x42, 0x56);
    assert_eq!(chipset.sram().version(), 1);
    let saved = chipset.sram().bytes().to_vec();
    chipset.reset();
    assert_eq!(chipset.read(0x42), 0xff);
    assert_eq!(chipset.sram().bytes(), saved);
    assert!(chipset.sram().dirty());
    chipset.write(0x40, 0xfe);
    chipset.write(0x41, 15);
    assert_eq!(chipset.read(0x42), 0x56);
    chipset.write(0x46, 0x12);
    chipset.write(0x46, 0x34);
    chipset.write(0x47, 0xa5);
    for expected in [0x12, 0x34, 0x12, 0x34, 0x34, 0x12, 0x34, 0x12, 0x12] {
        assert_eq!(chipset.read(0x47), expected);
    }
    assert_eq!(chipset.sram().bytes(), saved);
    assert_eq!(chipset.sram().version(), 1);
    let mut fresh = S1985::default();
    fresh.sram_mut().load_bytes(&saved).unwrap();
    fresh.write(0x40, 0xfe);
    fresh.write(0x41, 15);
    assert_eq!(fresh.read(0x42), 0x56);
    assert!(!fresh.sram().dirty());
}
