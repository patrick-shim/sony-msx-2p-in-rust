//! Explicit guest compatibility copies, never an emulator-specific ROM trap.
use msx_disk_cli::{
    Command,
    compatibility::{GRADIUS_INTERNAL_FM, prepare_copy},
};
use msx_disk_image::DiskImage;
use sony_msx::{
    devices::cartridge::MapperKind,
    diagnostics::digest::sha256_hex,
    machine::{BiosImages, Machine},
};
use std::{
    fs,
    path::{Path, PathBuf},
};
#[allow(dead_code)]
#[path = "support/game_driver.rs"]
mod driver;
#[path = "support/temp_workspace.rs"]
mod scratch;

fn ship_y(vm: &Machine) -> f64 {
    let frame = vm.bus.vdp.completed_frame().unwrap();
    assert_eq!(frame.width, 256);
    let pixels = frame.pixels.as_chunks::<3>().0;
    let mut count = 0;
    let mut sum = 0;
    for y in 24..168 {
        for x in 32..64 {
            if pixels[y * 256 + x] == [255; 3] {
                count += 1;
                sum += y;
            }
        }
    }
    assert!(
        (3..80).contains(&count),
        "active white player ship must be visible"
    );
    sum as f64 / f64::from(count)
}
fn title(vm: &Machine) -> bool {
    let frame = vm.bus.vdp.completed_frame().unwrap();
    if frame.width != 256 {
        return false;
    }
    let mut mask = Vec::new();
    for y in 30..110 {
        for x in 8..248 {
            let i = (y * 256 + x) * 3;
            mask.push(u8::from(frame.pixels[i..i + 3] == [255; 3]));
        }
    }
    // Independent title-letter mask from the working unmodified/no-external-FM
    // boot. Stars/animation and FM timing do not change these white logo glyphs.
    sha256_hex(&mask) == "6d1ef1ea8bccf43a3e57defe02331f12a68cec6fbfc70adbd4e069653b1c72f1"
}

fn case(repository: &Path, label: &str, source: &Path, expected: &str) {
    let original = fs::read(source).expect("explicit genuine G3 asset is required");
    assert_eq!(sha256_hex(&original), expected);
    let temp = scratch::TempWorkspace::new("gradius-compatibility");
    fs::create_dir_all(temp.join("local/disks")).unwrap();
    let destination = temp.join("local/disks/compatible.dsk");
    let mut provenance = Vec::new();
    msx_disk_cli::execute(
        Command::CompatibilityCopy {
            profile: GRADIUS_INTERNAL_FM.to_owned(),
            source: source.to_owned(),
            destination: destination.clone(),
        },
        temp.path(),
        &mut provenance,
    )
    .unwrap();
    let bytes = fs::read(&destination).unwrap();
    let copy = prepare_copy(GRADIUS_INTERNAL_FM, &original).unwrap();
    assert_eq!(bytes, copy.bytes);
    assert_eq!(
        String::from_utf8(provenance).unwrap().trim(),
        copy.provenance_json()
    );
    assert_eq!(
        original.iter().zip(&bytes).filter(|(a, b)| a != b).count(),
        12
    );
    assert!(
        prepare_copy(GRADIUS_INTERNAL_FM, &bytes).is_err(),
        "already repaired media must be refused"
    );
    assert!(
        msx_disk_cli::execute(
            Command::CompatibilityCopy {
                profile: GRADIUS_INTERNAL_FM.to_owned(),
                source: source.to_owned(),
                destination: destination.clone()
            },
            temp.path(),
            &mut Vec::new()
        )
        .is_err()
    );
    assert_eq!(fs::read(&destination).unwrap(), bytes);
    let mut vm = Machine::with_ram(
        BiosImages::load(&repository.join("local/bios")).unwrap(),
        524288,
    )
    .unwrap();
    vm.bus
        .load_cartridge(
            2,
            MapperKind::FmPac,
            fs::read(repository.join("roms/fmpac/fmpac.rom")).unwrap(),
        )
        .unwrap();
    vm.bus
        .fdc
        .insert(DiskImage::from_bytes(bytes).unwrap(), false, 0)
        .unwrap();
    driver::frames(&mut vm, 6000);
    driver::hold(&mut vm, "space", 3);
    driver::frames(&mut vm, 3840);
    driver::capture(&vm, &format!("g3-{label}-compat-title"));
    assert!(
        title(&vm),
        "derived compatibility copy must reach the real Gradius title"
    );
    driver::hold(&mut vm, "space", 3);
    driver::frames(&mut vm, 2760);
    driver::capture(&vm, &format!("g3-{label}-compat-stage"));
    let initial = ship_y(&vm);
    driver::hold(&mut vm, "up", 24);
    let up = ship_y(&vm);
    driver::capture(&vm, &format!("g3-{label}-compat-up"));
    assert!(up < initial - 12.0, "physical Up must move the ship");
    driver::hold(&mut vm, "down", 48);
    let down = ship_y(&vm);
    driver::capture(&vm, &format!("g3-{label}-compat-down"));
    assert!(down > up + 24.0, "physical Down must reverse the ship");
    assert_eq!(
        vm.bus.cartridge(2).unwrap().snapshot().kind,
        MapperKind::FmPac,
        "external FM must remain installed"
    );
    assert_eq!(
        fs::read(source).unwrap(),
        original,
        "never write original/configured source disk"
    );
    assert_eq!(
        fs::read(&destination).unwrap(),
        copy.bytes,
        "guest writes are private RAM only"
    );
    eprintln!(
        "{label}: explicit compatibility copy PASS source={} output={} frames={} ship_y={initial:.1}->{up:.1}->{down:.1} externalFM=slot2",
        copy.source_sha256,
        copy.output_sha256,
        vm.frames()
    );
}

#[test]
#[ignore = "requires genuine Sony BIOS/FM-PAC and two exact G3 read-only sources; creates guarded temporary compatibility copies"]
fn explicit_compatibility_copies_reach_title_and_controlled_stage_with_external_fm_present() {
    let repository = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let source = std::env::var_os("MSX_G3_ORIGINAL_DSK").map_or_else(
        || PathBuf::from("D:/Projects/sony-msx-hbf1xv/games/disks/gradius_3/G3.DSK"),
        PathBuf::from,
    );
    let configured = std::env::var_os("MSX_G3_CONFIGURED_DSK").map_or_else(
        || repository.join("local/disks/Gradius-III-Legends-configured.dsk"),
        PathBuf::from,
    );
    case(
        &repository,
        "original-derived",
        &source,
        "baad76edeb033c07c12a30aa1a8ef91b293012c0b50c6d6f2ce89301ac991796",
    );
    case(
        &repository,
        "configured-derived",
        &configured,
        "425b2097f2d03a343f078f1299809ebdf3815a6549d6dd1c4ba6700170ccb8ff",
    );
}
