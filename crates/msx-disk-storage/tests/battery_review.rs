//! Owned fixtures live in automatically removed OS-temp directories.
//! A nested workspace and sibling reference simulate protected external files.
use msx_disk_storage::{PersistentFile, PersistentFormat, WritePolicy};
use std::{
    fs, io,
    path::{Path, PathBuf},
};
mod scratch {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/support/temp_workspace.rs"
    ));
}
use scratch::TempWorkspace;

struct Fixture {
    _scratch: TempWorkspace,
    workspace: PathBuf,
    protected: PathBuf,
    policy: WritePolicy,
}
impl Fixture {
    fn new() -> Self {
        let root = TempWorkspace::new("battery-review");
        let workspace = root.join("workspace");
        let protected = root.join("protected-reference");
        fs::create_dir_all(workspace.join("artifacts")).unwrap();
        fs::create_dir_all(&protected).unwrap();
        Self {
            _scratch: root,
            policy: WritePolicy::battery(&workspace).unwrap(),
            workspace,
            protected,
        }
    }
    fn path(&self, name: &str) -> PathBuf {
        self.workspace.join("local/saves").join(name)
    }
    fn existing(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        path
    }
}

#[test]
fn battery_policy_is_explicit_and_never_expands_the_disk_policy() {
    let f = Fixture::new();
    let disk = WritePolicy::new(&f.workspace).unwrap();
    assert!(
        f.policy
            .validate(Path::new("local/saves/state.sram"))
            .is_ok()
    );
    assert!(disk.validate(Path::new("local/saves/state.sram")).is_err());
    assert!(
        f.policy
            .validate(Path::new("local/disks/state.sram"))
            .is_err()
    );
    assert!(disk.validate(Path::new("local/disks/image.dsk")).is_ok());
    for path in [
        "../state.sram",
        "local/bios/state.sram",
        "local/saves/../../source.cpp",
        "artifacts/state.sram:stream",
    ] {
        assert!(f.policy.validate(Path::new(path)).is_err(), "{path}");
    }
    assert!(!f.workspace.join("local").exists());
}

#[test]
fn opening_missing_state_is_pure_and_first_commit_publishes_complete_bytes() {
    let f = Fixture::new();
    let path = f.path("new/state.bin");
    let (mut file, mut bytes) = PersistentFile::open(&path, 16, 0xff, true, &f.policy).unwrap();
    assert_eq!(bytes, [0xff; 16]);
    assert!(!file.existed());
    assert!(!path.exists());
    assert!(!path.parent().unwrap().exists());
    bytes[3] = 0x51;
    assert!(file.commit(&bytes).unwrap());
    assert!(file.existed());
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert!(!file.commit(&bytes).unwrap());
    let (_, reopened) = PersistentFile::open(&path, 16, 0, true, &f.policy).unwrap();
    assert_eq!(reopened, bytes);
    assert!(
        fs::read_dir(path.parent().unwrap())
            .unwrap()
            .all(|entry| entry.unwrap().file_name() == "state.bin")
    );
}

#[test]
fn simultaneous_missing_file_sessions_never_overwrite_the_first_creator() {
    let f = Fixture::new();
    let path = f.path("race.bin");
    let (mut first, _) = PersistentFile::open(&path, 4, 0, true, &f.policy).unwrap();
    let (mut second, _) = PersistentFile::open(&path, 4, 0, true, &f.policy).unwrap();
    first.commit(&[1; 4]).unwrap();
    assert_eq!(
        second.commit(&[2; 4]).unwrap_err().kind(),
        io::ErrorKind::AlreadyExists
    );
    assert!(!second.existed());
    assert_eq!(fs::read(&path).unwrap(), [1; 4]);
    assert!(
        fs::read_dir(path.parent().unwrap())
            .unwrap()
            .all(|entry| entry.unwrap().file_name() == "race.bin")
    );
}

#[test]
fn conflict_failure_keeps_the_old_baseline_and_allows_a_safe_retry() {
    let f = Fixture::new();
    let path = f.existing("conflict.bin", &[1; 8]);
    let (mut file, _) = PersistentFile::open(&path, 8, 0, true, &f.policy).unwrap();
    fs::write(&path, [3; 8]).unwrap();
    assert!(file.commit(&[2; 8]).is_err());
    assert!(file.commit(&[1; 8]).is_err()); // Even an unchanged commit checks conflicts.
    assert_eq!(fs::read(&path).unwrap(), [3; 8]);
    fs::write(&path, [1; 8]).unwrap();
    assert!(file.commit(&[2; 8]).unwrap());
    assert_eq!(fs::read(&path).unwrap(), [2; 8]);
}

#[test]
fn invalid_sizes_never_become_blank_stores_or_partial_commits() {
    let f = Fixture::new();
    for size in [7, 9] {
        let path = f.existing(&format!("bad-{size}.bin"), &vec![9; size]);
        assert!(PersistentFile::open(&path, 8, 0, true, &f.policy).is_err());
        assert_eq!(fs::read(&path).unwrap(), vec![9; size]);
    }
    for size in [0, 16 * 1024 * 1024 + 1, usize::MAX] {
        assert!(PersistentFile::open(&f.path("never.bin"), size, 0, true, &f.policy).is_err());
    }
    let path = f.existing("valid.bin", &[4; 8]);
    let (mut file, _) = PersistentFile::open(&path, 8, 0, true, &f.policy).unwrap();
    assert!(file.commit(&[7; 7]).is_err());
    assert_eq!(fs::read(path).unwrap(), [4; 8]);
}

#[test]
fn read_only_import_may_read_an_external_fixture_but_cannot_commit() {
    let f = Fixture::new();
    let path = f.protected.join("fixture.sram");
    fs::write(&path, [0x73; 8]).unwrap();
    assert!(PersistentFile::open(&path, 8, 0, true, &f.policy).is_err());
    let (mut file, bytes) = PersistentFile::open(&path, 8, 0, false, &f.policy).unwrap();
    assert_eq!(bytes, [0x73; 8]);
    assert!(!file.writable());
    assert_eq!(
        file.commit(&[0; 8]).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(fs::read(path).unwrap(), [0x73; 8]);
}

#[test]
fn replacing_a_battery_hard_link_preserves_the_protected_referent() {
    let f = Fixture::new();
    let source = f.protected.join("original.bin");
    fs::write(&source, [1; 8]).unwrap();
    let alias = f.path("alias.bin");
    fs::create_dir_all(alias.parent().unwrap()).unwrap();
    fs::hard_link(&source, &alias).unwrap();
    let (mut file, _) = PersistentFile::open(&alias, 8, 0, true, &f.policy).unwrap();
    file.commit(&[2; 8]).unwrap();
    assert_eq!(fs::read(source).unwrap(), [1; 8]);
    assert_eq!(fs::read(alias).unwrap(), [2; 8]);
}

#[cfg(windows)]
fn directory_link(link: &Path, target: &Path) {
    let result = std::process::Command::new("powershell.exe").args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command",
        "$ErrorActionPreference='Stop'; New-Item -ItemType Junction -Path $env:MSX_BATTERY_LINK -Target $env:MSX_BATTERY_TARGET | Out-Null"])
        .env("MSX_BATTERY_LINK", scratch::shell_path(link)).env("MSX_BATTERY_TARGET", scratch::shell_path(target)).output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        link.canonicalize().unwrap(),
        target.canonicalize().unwrap(),
        "junction fixture must reach its intended target"
    );
}
#[cfg(unix)]
fn directory_link(link: &Path, target: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[test]
fn battery_junction_escapes_are_rejected_before_open_or_creation() {
    let f = Fixture::new();
    let source = f.protected.join("existing.bin");
    fs::write(&source, [5; 8]).unwrap();
    let link = f.workspace.join("artifacts/escape");
    directory_link(&link, &f.protected);
    for name in ["existing.bin", "missing.bin"] {
        assert!(PersistentFile::open(&link.join(name), 8, 0, true, &f.policy).is_err());
    }
    assert_eq!(fs::read(source).unwrap(), [5; 8]);
    assert!(!f.protected.join("missing.bin").exists());
}

#[test]
fn pac_commit_rejects_a_retargeted_parent_and_preserves_both_stores() {
    let f = Fixture::new();
    let decoded = vec![0x21; 8190];
    let encoded = PersistentFormat::FmPac.encode(&decoded).unwrap();
    let first = f.existing("first/battery.pac", &encoded);
    let second = f.existing("second/battery.pac", &encoded);
    let link = f.workspace.join("artifacts/active");
    let parked = f.workspace.join("artifacts/previous");
    directory_link(&link, first.parent().unwrap());
    let (mut file, loaded) = PersistentFile::open_with_format(
        &link.join("battery.pac"),
        PersistentFormat::FmPac,
        true,
        &f.policy,
    )
    .unwrap();
    assert_eq!(loaded, decoded);
    fs::rename(&link, &parked).unwrap();
    directory_link(&link, second.parent().unwrap());
    assert!(
        file.commit(&decoded).is_err(),
        "even an unchanged commit must verify its binding"
    );
    let mut changed = decoded;
    changed[5] ^= 0xff;
    assert!(file.commit(&changed).is_err());
    assert_eq!(fs::read(&first).unwrap(), encoded);
    assert_eq!(fs::read(&second).unwrap(), encoded);

    fs::rename(&link, f.workspace.join("artifacts/redirected")).unwrap();
    fs::rename(&parked, &link).unwrap();
    assert!(file.commit(&changed).unwrap());
    changed[6] ^= 0xff;
    assert!(
        file.commit(&changed).unwrap(),
        "atomic file replacement must preserve the path binding"
    );
    assert_eq!(
        fs::read(first).unwrap(),
        PersistentFormat::FmPac.encode(&changed).unwrap()
    );
    assert_eq!(fs::read(second).unwrap(), encoded);
}

#[test]
fn missing_persistent_store_keeps_its_original_parent_binding() {
    let f = Fixture::new();
    let first = f.workspace.join("local/saves/first");
    let second = f.workspace.join("local/saves/second");
    fs::create_dir_all(&first).unwrap();
    fs::create_dir_all(&second).unwrap();
    let link = f.workspace.join("artifacts/active");
    directory_link(&link, &first);
    let (mut file, _) =
        PersistentFile::open(&link.join("new/battery.bin"), 16, 0, true, &f.policy).unwrap();
    assert!(!first.join("new").exists());
    fs::rename(&link, f.workspace.join("artifacts/previous")).unwrap();
    directory_link(&link, &second);
    assert!(file.commit(&[7; 16]).is_err());
    assert!(!file.existed());
    assert!(!first.join("new").exists());
    assert!(!second.join("new").exists());
}

#[cfg(windows)]
#[test]
fn read_only_destination_failure_preserves_file_baseline_and_retry() {
    let f = Fixture::new();
    let path = f.existing("readonly.bin", &[1; 8]);
    let (mut file, _) = PersistentFile::open(&path, 8, 0, true, &f.policy).unwrap();
    let original = fs::metadata(&path).unwrap().permissions();
    let mut readonly = original.clone();
    readonly.set_readonly(true);
    fs::set_permissions(&path, readonly).unwrap();
    assert!(file.commit(&[2; 8]).is_err());
    assert_eq!(fs::read(&path).unwrap(), [1; 8]);
    assert!(
        fs::read_dir(path.parent().unwrap())
            .unwrap()
            .all(|entry| entry.unwrap().file_name() == "readonly.bin")
    );
    fs::set_permissions(&path, original).unwrap();
    assert!(file.commit(&[2; 8]).unwrap());
    assert_eq!(fs::read(path).unwrap(), [2; 8]);
}

#[test]
fn fmpac_legacy_import_is_lazy_and_next_commit_uses_the_official_container() {
    let f = Fixture::new();
    let mut legacy = vec![0x41; 8192];
    legacy[8190..].copy_from_slice(&[0x4d, 0x69]);
    let path = f.existing("legacy.pac", &legacy);
    let (mut file, mut decoded) =
        PersistentFile::open_with_format(&path, PersistentFormat::FmPac, true, &f.policy).unwrap();
    assert_eq!(decoded, [0x41; 8190]);
    assert_eq!(fs::read(&path).unwrap(), legacy);
    decoded[0] = 0x72;
    let recovery = file.encode(&decoded).unwrap();
    assert_eq!(&recovery[..16], b"PAC2 BACKUP DATA");
    assert_eq!(recovery.len(), 8206);
    file.commit(&decoded).unwrap();
    assert_eq!(fs::read(&path).unwrap(), recovery);
    let (_, reopened) =
        PersistentFile::open_with_format(&path, PersistentFormat::FmPac, true, &f.policy).unwrap();
    assert_eq!(reopened, decoded);
}

#[test]
fn fmpac_bad_header_size_and_legacy_baseline_conflicts_are_not_silently_overwritten() {
    let f = Fixture::new();
    for (name, bytes) in [
        ("header.pac", vec![0; 8206]),
        ("short.pac", vec![0; 8191]),
        ("long.pac", vec![0; 8207]),
    ] {
        let path = f.existing(name, &bytes);
        assert!(
            PersistentFile::open_with_format(&path, PersistentFormat::FmPac, true, &f.policy)
                .is_err()
        );
        assert_eq!(fs::read(path).unwrap(), bytes);
    }
    let path = f.existing("conflict.pac", &[1; 8192]);
    let (mut file, _) =
        PersistentFile::open_with_format(&path, PersistentFormat::FmPac, true, &f.policy).unwrap();
    fs::write(&path, [2; 8192]).unwrap();
    assert!(file.commit(&[3; 8190]).is_err());
    assert_eq!(fs::read(&path).unwrap(), [2; 8192]);
    fs::write(&path, [1; 8192]).unwrap();
    assert!(file.commit(&[3; 8190]).unwrap());
}
