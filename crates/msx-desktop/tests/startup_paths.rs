//! Installed and portable startup with authored assets in guarded OS-temp roots.
//! No native window, process environment mutation or user media is involved.
use msx_desktop::startup::{StartupContext, WorkspaceOrigin, prepare_workspace};
use msx_disk_storage::WritePolicy;
use sony_msx::machine::BiosImages;
use std::{
    fs,
    path::{Path, PathBuf},
};
mod scratch {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/support/temp_workspace.rs"
    ));
}
use scratch::TempWorkspace;

#[path = "startup_paths/seed.rs"]
mod seed;

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}
fn bios(root: &Path) {
    for (index, (name, size)) in BiosImages::FILES.into_iter().enumerate() {
        write(
            &root.join("local/bios").join(name),
            &vec![index as u8 + 1; size],
        );
    }
}
fn bundle(root: &Path) {
    bios(root);
    let mut rom = vec![0; 65536];
    rom[..2].copy_from_slice(b"AB");
    rom[0x18..0x20].copy_from_slice(b"PAC2OPLL");
    write(&root.join("roms/fmpac/fmpac.rom"), &rom);
    write(
        &root.join("local/catalogs/softwaredb.xml"),
        b"<softwaredb></softwaredb>",
    );
}
fn context(root: &Path) -> StartupContext {
    let install = root.join("Programs/MSX Studio 앱");
    let cwd = root.join("unrelated working directory");
    let data = root.join("User Data 사용자");
    fs::create_dir_all(&cwd).unwrap();
    fs::create_dir_all(&data).unwrap();
    write(
        &install.join("MSX Studio.exe"),
        b"synthetic executable path only",
    );
    StartupContext {
        executable: install.join("MSX Studio.exe"),
        current_directory: cwd,
        user_data_directory: Some(data),
        protected_directories: vec![root.join("protected")],
    }
}

fn remember(context: &StartupContext, path: &Path) {
    write(
        &context
            .executable
            .parent()
            .unwrap()
            .join("workspace-location.txt"),
        format!("MSX-STUDIO-WORKSPACE/1\n{}\n", path.display()).as_bytes(),
    );
}

#[test]
fn installed_direct_and_shortcut_startup_share_remembered_unicode_workspace() {
    let guard = TempWorkspace::new("desktop-remembered-workspace");
    let mut context = context(guard.path());
    bundle(&context.executable.parent().unwrap().join("assets"));
    let chosen = guard.join("saved data 사용자 with spaces");
    let save = chosen.join("local/saves/campaign.sram");
    write(&save, b"irreplaceable campaign");
    remember(&context, &chosen);
    // A pinned taskbar or direct executable launch may supply neither arguments
    // nor a useful working directory. The installer choice still wins.
    bios(&context.current_directory);
    write(
        &context.current_directory.join("Cargo.toml"),
        b"unrelated repo",
    );
    let direct = prepare_workspace(None, &context).unwrap();
    assert_eq!(direct.origin, WorkspaceOrigin::Remembered);
    assert_eq!(direct.path, chosen.canonicalize().unwrap());
    let shortcut = prepare_workspace(Some(&chosen), &context).unwrap();
    assert_eq!(shortcut.origin, WorkspaceOrigin::Explicit);
    assert_eq!(shortcut.path, direct.path);
    context.current_directory = guard.path().to_owned();
    context.user_data_directory = None;
    assert_eq!(prepare_workspace(None, &context).unwrap().path, direct.path);
    assert_eq!(fs::read(save).unwrap(), b"irreplaceable campaign");
    assert!(!context.executable.parent().unwrap().join("local").exists());
}

#[test]
fn explicit_workspace_can_recover_from_a_broken_installer_locator() {
    let guard = TempWorkspace::new("desktop-locator-override");
    let context = context(guard.path());
    bundle(&context.executable.parent().unwrap().join("assets"));
    write(
        &context
            .executable
            .parent()
            .unwrap()
            .join("workspace-location.txt"),
        b"unsupported or corrupt locator",
    );
    let chosen = guard.join("explicit recovery workspace");
    let selected = prepare_workspace(Some(&chosen), &context).unwrap();
    assert_eq!(selected.origin, WorkspaceOrigin::Explicit);
    assert_eq!(selected.path, chosen.canonicalize().unwrap());
}

#[test]
fn unavailable_saved_workspace_never_creates_a_blank_fallback() {
    let guard = TempWorkspace::new("desktop-locator-unavailable");
    let context = context(guard.path());
    bundle(&context.executable.parent().unwrap().join("assets"));
    let missing = guard.join("disconnected data folder");
    remember(&context, &missing);
    let error = prepare_workspace(None, &context).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    assert!(error.to_string().contains("--workspace"));
    assert!(error.to_string().contains("No alternate data folder"));
    assert!(!missing.exists());
    assert!(
        !context
            .user_data_directory
            .unwrap()
            .join("MSX Studio")
            .exists()
    );
}

#[test]
fn locator_format_utf8_and_size_are_bounded_before_any_workspace_write() {
    for invalid in [
        b"MSX-STUDIO-WORKSPACE/2\nC:\\data\n".to_vec(),
        b"MSX-STUDIO-WORKSPACE/1\nrelative/path\n".to_vec(),
        b"MSX-STUDIO-WORKSPACE/1\nC:\\data\nextra\n".to_vec(),
        b"MSX-STUDIO-WORKSPACE/1\n\n".to_vec(),
        b"MSX-STUDIO-WORKSPACE/1\nC:\\bad\0path\n".to_vec(),
        vec![0xff; 40],
        vec![b'x'; 16 * 1024 + 1],
    ] {
        let guard = TempWorkspace::new("desktop-locator-format");
        let context = context(guard.path());
        bundle(&context.executable.parent().unwrap().join("assets"));
        write(
            &context
                .executable
                .parent()
                .unwrap()
                .join("workspace-location.txt"),
            &invalid,
        );
        assert!(prepare_workspace(None, &context).is_err());
        assert!(
            !context
                .user_data_directory
                .unwrap()
                .join("MSX Studio")
                .exists()
        );
    }
}

#[test]
fn saved_workspace_cannot_target_reference_installation_or_protected_roots() {
    let guard = TempWorkspace::new("desktop-locator-protected");
    let context = context(guard.path());
    bundle(&context.executable.parent().unwrap().join("assets"));
    for target in [
        guard.join("sony-msx-hbf1xv-codex"),
        guard.join("protected"),
        context.executable.parent().unwrap().to_owned(),
    ] {
        fs::create_dir_all(&target).unwrap();
        remember(&context, &target);
        assert!(prepare_workspace(None, &context).is_err());
        assert!(!target.join("local").exists());
    }
}

#[test]
fn saved_workspace_accepts_installer_utf8_bom_and_crlf() {
    let guard = TempWorkspace::new("desktop-locator-encoding");
    let context = context(guard.path());
    bundle(&context.executable.parent().unwrap().join("assets"));
    let chosen = guard.join("기존 workspace");
    fs::create_dir_all(&chosen).unwrap();
    write(
        &context
            .executable
            .parent()
            .unwrap()
            .join("workspace-location.txt"),
        format!("\u{feff}MSX-STUDIO-WORKSPACE/1\r\n{}\r\n", chosen.display()).as_bytes(),
    );
    assert_eq!(
        prepare_workspace(None, &context).unwrap().path,
        chosen.canonicalize().unwrap()
    );
}

#[test]
fn installed_bundle_uses_user_data_from_unrelated_cwd_and_never_the_source_repo() {
    let guard = TempWorkspace::new("desktop-installed-startup");
    let mut context = context(guard.path());
    let source = context.executable.parent().unwrap().join("assets");
    bundle(&source);
    bios(&context.current_directory);
    write(
        &context.current_directory.join("Cargo.toml"),
        b"source repository marker",
    );
    let selected = prepare_workspace(None, &context).unwrap();
    assert_eq!(selected.origin, WorkspaceOrigin::PerUser);
    assert_eq!(
        selected.path,
        context
            .user_data_directory
            .as_ref()
            .unwrap()
            .join("MSX Studio")
            .canonicalize()
            .unwrap()
    );
    assert!(selected.warnings.is_empty());
    for (name, size) in BiosImages::FILES {
        let relative = PathBuf::from("local/bios").join(name);
        assert_eq!(
            fs::read(selected.path.join(&relative)).unwrap(),
            fs::read(source.join(relative)).unwrap()
        );
        assert_eq!(
            fs::metadata(selected.path.join("local/bios").join(name))
                .unwrap()
                .len(),
            size as u64
        );
    }
    assert_eq!(
        fs::read(selected.path.join("roms/fmpac/fmpac.rom"))
            .unwrap()
            .len(),
        65536
    );
    assert!(selected.path.join("local/saves").is_dir());
    assert!(!context.executable.parent().unwrap().join("local").exists());
    // Explicit workspace remains usable even when per-user environment is absent.
    context.user_data_directory = None;
    let explicit = guard.join("custom chosen data");
    let selected = prepare_workspace(Some(&explicit), &context).unwrap();
    assert_eq!(selected.origin, WorkspaceOrigin::Explicit);
    assert_eq!(selected.path, explicit.canonicalize().unwrap());
    assert!(selected.path.join("local/bios/f1xvbios.rom").is_file());
}

#[test]
fn portable_adjacent_dist_and_developer_cwd_discovery_need_no_compiled_source_path() {
    let guard = TempWorkspace::new("desktop-portable-startup");
    let mut context = context(guard.path());
    let repo = guard.join("portable workspace");
    bios(&repo);
    write(&repo.join("dist/MSX Studio.exe"), b"fixture");
    context.executable = repo.join("dist/MSX Studio.exe");
    let selected = prepare_workspace(None, &context).unwrap();
    assert_eq!(selected.origin, WorkspaceOrigin::Portable);
    assert_eq!(selected.path, repo.canonicalize().unwrap());
    context.executable = repo.join("MSX Studio.exe");
    assert_eq!(
        prepare_workspace(None, &context).unwrap().path,
        selected.path
    );
    context.executable = guard.join("external target/debug/application.exe");
    fs::create_dir_all(context.executable.parent().unwrap()).unwrap();
    context.current_directory = repo.clone();
    write(&repo.join("Cargo.toml"), b"fixture");
    assert_eq!(
        prepare_workspace(None, &context).unwrap().path,
        selected.path
    );
    let relative = Path::new(".");
    assert_eq!(
        prepare_workspace(Some(relative), &context).unwrap().origin,
        WorkspaceOrigin::Explicit
    );
    assert!(
        !context
            .user_data_directory
            .as_ref()
            .unwrap()
            .join("MSX Studio")
            .exists()
    );
}

#[test]
fn bootstrap_preserves_existing_assets_preferences_games_saves_and_backups() {
    let guard = TempWorkspace::new("desktop-bootstrap-preserve");
    let context = context(guard.path());
    let source = context.executable.parent().unwrap().join("assets");
    bundle(&source);
    write(
        &source.join("local/saves/not-for-import.sram"),
        b"never copy saves",
    );
    write(&source.join("roms/unwanted-game.rom"), b"never copy games");
    let target = guard.join("existing user workspace");
    for (relative, bytes) in [
        (
            "local/bios/f1xvbios.rom",
            b"malformed but preserved".as_slice(),
        ),
        (
            "local/settings/desktop-preferences.txt",
            b"user preferences",
        ),
        ("local/saves/irreplaceable.sram", b"saved campaign"),
        ("local/saves/backups/old.pac", b"older save"),
        ("roms/my-game.rom", b"user game"),
    ] {
        write(&target.join(relative), bytes);
    }
    let selected = prepare_workspace(Some(&target), &context).unwrap();
    assert!(!selected.warnings.is_empty());
    assert_eq!(
        fs::read(target.join("local/bios/f1xvbios.rom")).unwrap(),
        b"malformed but preserved"
    );
    assert_eq!(
        fs::read(target.join("local/settings/desktop-preferences.txt")).unwrap(),
        b"user preferences"
    );
    assert_eq!(
        fs::read(target.join("local/saves/irreplaceable.sram")).unwrap(),
        b"saved campaign"
    );
    assert_eq!(
        fs::read(target.join("local/saves/backups/old.pac")).unwrap(),
        b"older save"
    );
    assert_eq!(
        fs::read(target.join("roms/my-game.rom")).unwrap(),
        b"user game"
    );
    assert!(!target.join("local/saves/not-for-import.sram").exists());
    assert!(!target.join("roms/unwanted-game.rom").exists());
    let before = fs::read(target.join("local/bios/f1xvext.rom")).unwrap();
    write(&source.join("local/bios/f1xvext.rom"), &vec![0xee; 16384]);
    prepare_workspace(Some(&target), &context).unwrap();
    assert_eq!(
        fs::read(target.join("local/bios/f1xvext.rom")).unwrap(),
        before
    );
}

#[test]
fn missing_and_invalid_bundled_assets_warn_without_publishing_bad_files() {
    let guard = TempWorkspace::new("desktop-bootstrap-bad-assets");
    let context = context(guard.path());
    let source = context.executable.parent().unwrap().join("assets");
    bundle(&source);
    write(&source.join("local/bios/f1xvbios.rom"), b"too short");
    fs::remove_file(source.join("local/bios/f1xvdisk.rom")).unwrap();
    let selected = prepare_workspace(None, &context).unwrap();
    assert_eq!(selected.warnings.len(), 2);
    assert!(!selected.path.join("local/bios/f1xvbios.rom").exists());
    assert!(!selected.path.join("local/bios/f1xvdisk.rom").exists());
    assert_eq!(
        fs::read(source.join("local/bios/f1xvbios.rom")).unwrap(),
        b"too short"
    );
    assert!(selected.path.join("local/bios/f1xvext.rom").is_file());
}

#[test]
fn reference_installation_and_declared_protected_roots_reject_before_bootstrap_writes() {
    let guard = TempWorkspace::new("desktop-bootstrap-protected");
    let context = context(guard.path());
    bundle(&context.executable.parent().unwrap().join("assets"));
    let legacy = guard.join("sony-msx-hbf1xv-codex");
    fs::create_dir_all(&legacy).unwrap();
    assert!(prepare_workspace(Some(&legacy.join("new-data")), &context).is_err());
    assert!(!legacy.join("new-data").exists());
    let protected = guard.join("protected");
    fs::create_dir_all(&protected).unwrap();
    assert!(prepare_workspace(Some(&protected.join("new-data")), &context).is_err());
    assert!(!protected.join("new-data").exists());
    let install = context.executable.parent().unwrap();
    assert!(prepare_workspace(Some(install), &context).is_err());
    assert!(!install.join("local").exists());
}

#[test]
fn concurrent_first_launches_publish_only_complete_missing_assets() {
    let guard = TempWorkspace::new("desktop-bootstrap-race");
    let context = context(guard.path());
    let source = context.executable.parent().unwrap().join("assets");
    bundle(&source);
    let (first, second) = std::thread::scope(|scope| {
        let first = scope.spawn(|| prepare_workspace(None, &context));
        let second = scope.spawn(|| prepare_workspace(None, &context));
        (
            first.join().unwrap().unwrap(),
            second.join().unwrap().unwrap(),
        )
    });
    assert_eq!(first.path, second.path);
    assert!(first.warnings.is_empty() && second.warnings.is_empty());
    for (name, _) in BiosImages::FILES {
        assert_eq!(
            fs::read(first.path.join("local/bios").join(name)).unwrap(),
            fs::read(source.join("local/bios").join(name)).unwrap()
        );
    }
}

#[cfg(windows)]
fn directory_link(link: &Path, target: &Path) {
    let output = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(link.canonicalize().unwrap(), target.canonicalize().unwrap());
}
#[cfg(unix)]
fn directory_link(link: &Path, target: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[test]
fn remembered_workspace_rejects_junction_targets_and_keeps_the_target_unchanged() {
    let guard = TempWorkspace::new("desktop-locator-links");
    let context = context(guard.path());
    bundle(&context.executable.parent().unwrap().join("assets"));
    let target = guard.join("original data");
    fs::create_dir_all(&target).unwrap();
    let link = guard.join("saved alias");
    directory_link(&link, &target);
    remember(&context, &link);
    assert!(prepare_workspace(None, &context).is_err());
    assert_eq!(fs::read_dir(target).unwrap().count(), 0);
    assert!(
        !context
            .user_data_directory
            .unwrap()
            .join("MSX Studio")
            .exists()
    );
}

#[test]
fn linked_data_directories_cannot_redirect_bootstrap_into_another_workspace() {
    let guard = TempWorkspace::new("desktop-bootstrap-links");
    let context = context(guard.path());
    bundle(&context.executable.parent().unwrap().join("assets"));
    let outside = guard.join("protected outside data");
    fs::create_dir_all(&outside).unwrap();
    let target = context
        .user_data_directory
        .as_ref()
        .unwrap()
        .join("MSX Studio");
    fs::create_dir_all(&target).unwrap();
    directory_link(&target.join("local"), &outside);
    assert!(prepare_workspace(None, &context).is_err());
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
    assert!(!target.join("roms").exists());
}

#[test]
fn protected_subtrees_inside_workspace_reject_before_any_data_directory_creation() {
    for relative in [
        "local",
        "local/saves",
        "local/states",
        "local/settings",
        "local/disks",
        "roms/fmpac",
        "artifacts",
    ] {
        let guard = TempWorkspace::new("desktop-bootstrap-protected-child");
        let mut context = context(guard.path());
        bundle(&context.executable.parent().unwrap().join("assets"));
        let target = guard.join("chosen workspace");
        let protected = target.join("reference");
        fs::create_dir_all(&protected).unwrap();
        context.protected_directories.push(protected.clone());
        let link = target.join(relative);
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        directory_link(&link, &protected);
        assert!(
            prepare_workspace(Some(&target), &context).is_err(),
            "protected link {relative} must be refused"
        );
        assert_eq!(
            fs::read_dir(&protected).unwrap().count(),
            0,
            "protected subtree {relative} must receive no directories/files"
        );
        assert!(
            !target.join("local/bios").exists(),
            "all data directories must be preflighted before creating any"
        );
        assert!(!target.join("disks").exists());
    }
    // Protection applies to a declared destination before that directory exists,
    // not just to existing junctions or files.
    let guard = TempWorkspace::new("desktop-bootstrap-protected-missing");
    let mut context = context(guard.path());
    bundle(&context.executable.parent().unwrap().join("assets"));
    let target = guard.join("chosen workspace");
    fs::create_dir_all(&target).unwrap();
    context
        .protected_directories
        .push(target.join("local/saves"));
    assert!(prepare_workspace(Some(&target), &context).is_err());
    assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
}

#[test]
fn bootstrap_policy_is_separate_from_disk_battery_and_settings_permissions() {
    let guard = TempWorkspace::new("bootstrap-policy");
    let root = guard.path();
    let assets = WritePolicy::bootstrap(root).unwrap();
    assets
        .create_atomic_bytes(Path::new("local/bios/test.rom"), b"complete")
        .unwrap();
    assets
        .create_atomic_bytes(Path::new("local/catalogs/test.xml"), b"complete")
        .unwrap();
    assert!(
        assets
            .create_atomic_bytes(Path::new("local/bios/test.rom"), b"replacement")
            .is_err()
    );
    assert_eq!(
        fs::read(root.join("local/bios/test.rom")).unwrap(),
        b"complete"
    );
    for relative in [
        "local/saves/test.sram",
        "local/settings/prefs",
        "roms/game.rom",
        "artifacts/output",
    ] {
        assert!(assets.validate(Path::new(relative)).is_err());
    }
    for policy in [
        WritePolicy::new(root).unwrap(),
        WritePolicy::battery(root).unwrap(),
        WritePolicy::settings(root).unwrap(),
    ] {
        assert!(policy.validate(Path::new("local/bios/other.rom")).is_err());
    }
}
