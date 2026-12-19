//! Original Sony firmware invokes a real cartridge header/init routine. The
//! initializer copies code to RAM before unlocking ROM-overlaid FM-PAC SRAM.
use msx_disk_storage::WritePolicy;
#[path = "support/temp_workspace.rs"]
mod scratch;
use scratch::TempWorkspace;
use std::{path::Path, process::Command};

fn fixture() -> TempWorkspace {
    TempWorkspace::in_artifacts(Path::new(env!("CARGO_MANIFEST_DIR")), "cartridge-host")
}
fn fmpac_rom() -> Vec<u8> {
    let mut rom = vec![0; 16384];
    rom[..4].copy_from_slice(&[b'A', b'B', 0x10, 0x40]);
    let payload = [
        0x3e, 0x4d, 0x32, 0xfe, 0x5f, // first magic byte
        0x3e, 0x69, 0x32, 0xff, 0x5f, // SRAM overlays the cartridge's code page
        0x3a, 0x23, 0x41, 0x3c, 0x32, 0x23, 0x41, // increment a battery counter
        0x3e, 0x5a, 0x32, 0xfd, 0x5f, // last actual SRAM byte
        0xaf, 0x32, 0xfe, 0x5f, // restore ROM before returning to its caller
        0xc9,
    ];
    let [low, high] = (payload.len() as u16).to_le_bytes();
    let init = [
        0x21, 0x30, 0x40, 0x11, 0x00, 0xd0, 0x01, low, high, 0xed, 0xb0, 0xcd, 0x00, 0xd0, 0xc9,
    ];
    rom[0x10..0x10 + init.len()].copy_from_slice(&init);
    rom[0x30..0x30 + payload.len()].copy_from_slice(&payload);
    rom
}

#[test]
fn native_bios_cartridge_init_persists_fmpac_then_fresh_process_loads_its_previous_counter() {
    let directory = fixture();
    let policy = WritePolicy::new(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
    let rom = directory.join("counter.rom");
    let save = directory.join("saves/counter.sram");
    let bytes = fmpac_rom();
    policy.create_bytes(&rom, &bytes).unwrap();
    for expected in 1..=2 {
        let output = Command::new(env!("CARGO_BIN_EXE_sony-msx"))
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .args(["boot", "--expect", "basic", "--cart1"])
            .arg(&rom)
            .args(["--cart1-type", "FMPAC", "--cart1-sram"])
            .arg(&save)
            .arg("--save-dir")
            .arg(directory.join("saves"))
            .args(["--type", "PRINT 2+2", "--cartridge-trace"])
            .arg(directory.join(format!("cart-{expected}.tsv")))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let screen = String::from_utf8(output.stdout).unwrap();
        assert!(
            screen.contains("BASIC") && screen.lines().any(|line| line.trim() == "4"),
            "{screen}"
        );
        let saved = std::fs::read(&save).unwrap();
        assert_eq!(saved.len(), 8206);
        assert_eq!(&saved[..16], b"PAC2 BACKUP DATA");
        assert_eq!(saved[16 + 0x123], expected);
        assert_eq!(saved[16 + 8189], 0x5a);
        assert_eq!(
            std::fs::read(&rom).unwrap(),
            bytes,
            "the immutable cartridge ROM was changed"
        );
        let trace =
            std::fs::read_to_string(directory.join(format!("cart-{expected}.tsv"))).unwrap();
        assert!(
            trace.contains("SramWrite") && trace.contains("FMPAC"),
            "{trace}"
        );
    }
    let rtc = std::fs::read(directory.join("saves/sony-hbf1xv-rtc.nvram")).unwrap();
    assert_eq!(rtc.len(), 52);
}

#[test]
fn expansion_cli_errors_and_bad_saves_fail_before_running_firmware() {
    for args in [
        &["boot", "--cart1-type", "unknown"][..],
        &["boot", "--cart2-type", "ASCII8"],
        &["boot", "--cart1-sram", "artifacts/unused.sram"],
        &["boot", "--save-dir", "src"],
        &["boot", "--rensha", "101"],
        &["boot", "--speed-level", "8"],
        &["boot", "--joystick1", "unknown"],
        &["boot", "--cassette-pattern", "001x"],
        &["boot", "--cassette-period", "0"],
        &["boot", "--peripheral-trace-limit", "1048577"],
        &["boot", "--cartridge-trace-limit", "1000001"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_sony-msx"))
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .args(args)
            .output()
            .unwrap();
        assert!(!output.status.success(), "{args:?}");
        assert!(
            !String::from_utf8_lossy(&output.stderr).contains("boot: Sony"),
            "{args:?}"
        );
    }
    let directory = fixture();
    let policy = WritePolicy::new(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
    let rom = directory.join("cart.rom");
    let save = directory.join("bad.sram");
    policy.create_bytes(&rom, &fmpac_rom()).unwrap();
    policy
        .create_bytes(&save, b"valuable malformed file")
        .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_sony-msx"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["boot", "--cart1"])
        .arg(rom)
        .args(["--cart1-type", "FMPAC", "--cart1-sram"])
        .arg(&save)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(!String::from_utf8_lossy(&output.stderr).contains("boot: Sony"));
    assert_eq!(std::fs::read(save).unwrap(), b"valuable malformed file");
}

#[test]
fn a_boot_budget_failure_still_flushes_the_cartridge_initializer_sram() {
    let directory = fixture();
    let policy = WritePolicy::new(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
    let rom = directory.join("counter.rom");
    let save = directory.join("budget.sram");
    policy.create_bytes(&rom, &fmpac_rom()).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_sony-msx"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["boot", "--frames", "600", "--cart1"])
        .arg(rom)
        .args(["--cart1-type", "FMPAC", "--cart1-sram"])
        .arg(&save)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("boot target"));
    let bytes = std::fs::read(save)
        .expect("accepted SRAM writes must be saved even when BASIC was not reached");
    assert_eq!(bytes[16 + 0x123], 1);
    assert_eq!(bytes[16 + 8189], 0x5a);
}
