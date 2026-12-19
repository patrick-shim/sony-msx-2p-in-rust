use super::{TempWorkspace, WorkspaceOrigin, bundle, context, fs, prepare_workspace, write};
use msx_disk_storage::PersistentFormat;
use sony_msx::diagnostics::digest::sha256_hex;
use std::path::{Path, PathBuf};

const ROM: &str = "roms/fmpac/fmpac.rom";

fn install_fixture(assets: &Path) -> (PathBuf, Vec<u8>) {
    bundle(assets);
    let hash = sha256_hex(&fs::read(assets.join(ROM)).unwrap());
    let save = PathBuf::from(format!("local/saves/cart2-FMPAC-{hash}.sram"));
    let format = PersistentFormat::FmPac;
    let bytes = format.encode(&vec![42; format.decoded_length()]).unwrap();
    write(&assets.join(&save), &bytes);
    (save, bytes)
}

#[test]
fn first_launch_seeds_only_the_fmpac_then_preserves_progress_even_after_upgrade() {
    let guard = TempWorkspace::new("desktop-first-battery");
    let context = context(guard.path());
    let assets = context.executable.parent().unwrap().join("assets");
    let (save, initial) = install_fixture(&assets);
    write(&assets.join("local/saves/game.sram"), b"excluded");
    let root = prepare_workspace(None, &context).unwrap();
    assert_eq!(root.warnings, Vec::<String>::new());
    assert!(!root.path.join("local/saves/game.sram").exists());
    let target = root.path.join(&save);
    assert_eq!(fs::read(&target).unwrap(), initial);
    // Existing progress, including legacy or malformed data, always wins.
    for bytes in [vec![7; 8192], vec![1; 12]] {
        write(&target, &bytes);
        write(&assets.join(&save), b"changed package");
        prepare_workspace(None, &context).unwrap();
        assert_eq!(fs::read(&target).unwrap(), bytes);
    }
}

#[test]
fn other_rom_revisions_and_damaged_seed_data_cannot_create_a_battery() {
    let guard = TempWorkspace::new("desktop-other-battery");
    let context = context(guard.path());
    let assets = context.executable.parent().unwrap().join("assets");
    let (save, mut bytes) = install_fixture(&assets);
    let mut rom = fs::read(assets.join(ROM)).unwrap();
    rom[0x200] ^= 1;
    let other = guard.join("different-rom");
    write(&other.join(ROM), &rom);
    prepare_workspace(Some(&other), &context).unwrap();
    assert_eq!(fs::read(other.join(ROM)).unwrap(), rom);
    assert!(
        fs::read_dir(other.join("local/saves"))
            .unwrap()
            .next()
            .is_none()
    );
    bytes[0] = 0;
    write(&assets.join(&save), &bytes);
    let result = prepare_workspace(None, &context).unwrap();
    assert!(result.warnings.iter().any(|w| w.contains("invalid PAC2")));
    assert!(!result.path.join(save).exists());
}

#[test]
fn installed_assets_are_never_selected_as_the_game_library() {
    let guard = TempWorkspace::new("desktop-immutable-install");
    let context = context(guard.path());
    let program = context.executable.parent().unwrap();
    let assets = program.join("assets");
    let (save, initial) = install_fixture(&assets);
    // Even stray files from a portable copy cannot turn a bundled app into a workspace.
    bundle(program);
    let result = prepare_workspace(None, &context).unwrap();
    assert_eq!(result.origin, WorkspaceOrigin::PerUser);
    write(&result.path.join(&save), b"user progress");
    write(&result.path.join("disks/working.dsk"), b"user disk");
    write(&result.path.join("roms/user.rom"), b"user game");
    prepare_workspace(None, &context).unwrap();
    assert_eq!(fs::read(assets.join(&save)).unwrap(), initial);
    assert_eq!(fs::read(result.path.join(&save)).unwrap(), b"user progress");
    assert_eq!(
        fs::read(result.path.join("disks/working.dsk")).unwrap(),
        b"user disk"
    );
    assert_eq!(
        fs::read(result.path.join("roms/user.rom")).unwrap(),
        b"user game"
    );
    assert!(!program.join("disks").exists());
    assert!(prepare_workspace(Some(&assets), &context).is_err());
}

#[test]
fn mac_bundle_bootstraps_from_resources_and_protects_entire_signed_app() {
    let guard = TempWorkspace::new("desktop-mac-bundle");
    let mut context = context(guard.path());
    let app = guard.join("Applications/MSX Studio.app");
    context.executable = app.join("Contents/MacOS/MSX Studio");
    write(&context.executable, b"synthetic");
    let assets = app.join("Contents/Resources/assets");
    let (save, initial) = install_fixture(&assets);
    let result = prepare_workspace(None, &context).unwrap();
    assert_eq!(result.origin, WorkspaceOrigin::PerUser);
    assert_eq!(fs::read(result.path.join(save)).unwrap(), initial);
    assert!(!app.join("Contents/MacOS/local").exists());
    for path in [&app, &assets, &app.join("Contents/New")] {
        assert!(prepare_workspace(Some(path), &context).is_err());
    }
}
