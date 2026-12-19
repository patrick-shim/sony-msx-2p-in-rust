//! Persistence guards tested against owned, automatically removed OS-temp
//! fixtures. The nested policy workspace lets tests
//! simulate a protected external reference without touching the real reference.
use msx_disk_image::DiskImage;
use msx_disk_storage::{DiskFile, WritePolicy};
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

struct Fixture {
    _scratch: TempWorkspace,
    workspace: PathBuf,
    protected: PathBuf,
    policy: WritePolicy,
}
impl Fixture {
    fn new() -> Self {
        let root = TempWorkspace::new("storage-review");
        let workspace = root.join("workspace");
        let protected = root.join("protected-reference");
        fs::create_dir_all(workspace.join("artifacts")).unwrap();
        fs::create_dir_all(&protected).unwrap();
        let policy = WritePolicy::new(&workspace).unwrap();
        Self {
            _scratch: root,
            workspace,
            protected,
            policy,
        }
    }
    fn image(&self, name: &str) -> PathBuf {
        let relative = PathBuf::from("artifacts").join(name);
        self.policy
            .create_image(&relative, &DiskImage::formatted_720k())
            .unwrap();
        self.policy.validate(&relative).unwrap()
    }
    fn source(&self) -> PathBuf {
        let path = self.protected.join("owned-reference.dsk");
        fs::write(&path, DiskImage::formatted_720k().bytes()).unwrap();
        path
    }
}

fn has_original_os_error(error: &std::io::Error) -> bool {
    let mut current: &(dyn std::error::Error + 'static) = error;
    for _ in 0..8 {
        if current
            .downcast_ref::<std::io::Error>()
            .is_some_and(|error| error.raw_os_error().is_some())
        {
            return true;
        }
        let Some(source) = current.source() else {
            return false;
        };
        current = source;
    }
    false
}

#[test]
fn replacement_io_failures_preserve_error_kind_os_source_and_missing_target() {
    let fixture = Fixture::new();
    let path = fixture.workspace.join("artifacts/missing.dsk");
    let error = fixture
        .policy
        .replace_if_unchanged(&path, b"before", b"after")
        .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    assert!(has_original_os_error(&error));
    assert!(!path.exists());
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 0);
}

#[cfg(windows)]
fn directory_link(link: &Path, target: &Path) {
    // A directory junction needs no symlink privilege and exercises a real
    // Windows reparse point. Both paths are inside the owned OS-temp root.
    let output=std::process::Command::new("powershell.exe")
        .args(["-NoLogo","-NoProfile","-NonInteractive","-Command",
            "$ErrorActionPreference='Stop'; New-Item -ItemType Junction -Path $env:MSX_STORAGE_REVIEW_LINK -Target $env:MSX_STORAGE_REVIEW_TARGET | Out-Null"])
        .env("MSX_STORAGE_REVIEW_LINK",scratch::shell_path(link))
        .env("MSX_STORAGE_REVIEW_TARGET",scratch::shell_path(target))
        .output().unwrap();
    assert!(
        output.status.success(),
        "junction fixture failed: {}",
        String::from_utf8_lossy(&output.stderr)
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
fn a_read_only_mount_can_read_a_protected_fixture_but_never_save_back_to_it() {
    let fixture = Fixture::new();
    let source = fixture.source();
    let original = fs::read(&source).unwrap();
    assert!(DiskFile::open(&source, true, &fixture.policy).is_err());
    let (mut file, mut image) = DiskFile::open(&source, false, &fixture.policy).unwrap();
    assert!(!file.writable());
    image.write_sector(0, 0, 2, &[0x5a; 512]).unwrap();
    assert!(file.flush(&mut image).is_err());
    assert!(image.is_dirty());
    assert_eq!(fs::read(&source).unwrap(), original);
}

#[test]
fn a_failed_conflict_save_preserves_the_baseline_so_retry_can_succeed() {
    let fixture = Fixture::new();
    let path = fixture.image("conflict.dsk");
    let (mut file, mut image) = DiskFile::open(&path, true, &fixture.policy).unwrap();
    let baseline = image.bytes().to_vec();
    image.write_sector(0, 0, 2, &[0x73; 512]).unwrap();
    let mut external = baseline.clone();
    external[1000] ^= 0xff;
    fs::write(&path, &external).unwrap();
    assert!(file.flush(&mut image).is_err());
    assert!(image.is_dirty());
    assert_eq!(fs::read(&path).unwrap(), external);
    fs::write(&path, &baseline).unwrap();
    assert!(file.flush(&mut image).unwrap());
    assert!(!image.is_dirty());
    assert_eq!(fs::read(&path).unwrap(), image.bytes());
}

#[test]
fn replacing_a_hard_link_destination_changes_only_the_alias_directory_entry() {
    let fixture = Fixture::new();
    let source = fixture.source();
    let original = fs::read(&source).unwrap();
    let alias = fixture.workspace.join("artifacts/alias.dsk");
    fs::hard_link(&source, &alias).unwrap();
    let (mut file, mut image) = DiskFile::open(&alias, true, &fixture.policy).unwrap();
    image.write_sector(0, 0, 2, &[0x4c; 512]).unwrap();
    file.flush(&mut image).unwrap();
    assert_eq!(fs::read(&source).unwrap(), original);
    assert_eq!(fs::read(&alias).unwrap(), image.bytes());
    assert_ne!(fs::read(&source).unwrap(), fs::read(&alias).unwrap());
}

#[test]
fn writable_disk_mount_rejects_a_retargeted_parent_even_with_identical_bytes() {
    let fixture = Fixture::new();
    let original = fixture.image("first/disk.dsk");
    let other = fixture.image("second/disk.dsk");
    let baseline = fs::read(&original).unwrap();
    let link = fixture.workspace.join("artifacts/active");
    let parked = fixture.workspace.join("artifacts/previous");
    directory_link(&link, original.parent().unwrap());
    let (mut file, mut image) =
        DiskFile::open(&link.join("disk.dsk"), true, &fixture.policy).unwrap();
    image.write_sector(0, 0, 2, &[0x91; 512]).unwrap();
    fs::rename(&link, &parked).unwrap();
    directory_link(&link, other.parent().unwrap());

    assert!(
        file.flush(&mut image).is_err(),
        "a changed parent must not redirect dirty disk bytes into another image"
    );
    assert!(image.is_dirty());
    assert_eq!(fs::read(&original).unwrap(), baseline);
    assert_eq!(fs::read(&other).unwrap(), baseline);

    fs::rename(&link, fixture.workspace.join("artifacts/redirected")).unwrap();
    fs::rename(&parked, &link).unwrap();
    assert!(file.flush(&mut image).unwrap());
    image.write_sector(0, 0, 3, &[0x92; 512]).unwrap();
    assert!(file.flush(&mut image).unwrap());
    assert_eq!(fs::read(original).unwrap(), image.bytes());
    assert_eq!(fs::read(other).unwrap(), baseline);
}

#[test]
fn a_real_directory_link_cannot_redirect_create_or_replace_into_the_protected_fixture() {
    let fixture = Fixture::new();
    let source = fixture.source();
    let original = fs::read(&source).unwrap();
    let link = fixture.workspace.join("artifacts/escape");
    directory_link(&link, &fixture.protected);
    let through = link.join("owned-reference.dsk");
    assert!(fixture.policy.validate(&through).is_err());
    assert!(
        fixture
            .policy
            .create_bytes(&link.join("new.dsk"), b"new")
            .is_err()
    );
    assert!(
        fixture
            .policy
            .replace_if_unchanged(&through, &original, b"changed")
            .is_err()
    );
    assert!(DiskFile::open(&through, true, &fixture.policy).is_err());
    assert_eq!(fs::read(&source).unwrap(), original);
    assert!(!fixture.protected.join("new.dsk").exists());
}

#[test]
fn links_into_a_forbidden_directory_inside_the_policy_workspace_are_also_rejected() {
    let fixture = Fixture::new();
    let forbidden = fixture.workspace.join("bios");
    fs::create_dir(&forbidden).unwrap();
    fs::write(forbidden.join("marker"), b"preserve").unwrap();
    let link = fixture.workspace.join("artifacts/local-alias");
    directory_link(&link, &forbidden);
    assert!(fixture.policy.validate(&link.join("marker")).is_err());
    assert!(
        fixture
            .policy
            .create_bytes(&link.join("new.dsk"), b"no")
            .is_err()
    );
    assert_eq!(fs::read(forbidden.join("marker")).unwrap(), b"preserve");
    assert!(!forbidden.join("new.dsk").exists());
}

#[test]
fn preflight_rejection_is_pure_and_never_creates_parent_directories() {
    let fixture = Fixture::new();
    let before = fs::read_dir(&fixture.workspace).unwrap().count();
    for candidate in [
        "../protected-reference/new.dsk",
        "local/bios/new.dsk",
        "artifacts/../../new.dsk",
        "artifacts/file.dsk:stream",
    ] {
        assert!(
            fixture.policy.validate(Path::new(candidate)).is_err(),
            "{candidate}"
        );
    }
    assert_eq!(fs::read_dir(&fixture.workspace).unwrap().count(), before);
    assert!(!fixture.workspace.join("local").exists());
}

#[cfg(windows)]
#[test]
fn a_windows_read_only_target_save_failure_keeps_dirty_memory_original_bytes_and_no_staging_files()
{
    let fixture = Fixture::new();
    let path = fixture.image("readonly.dsk");
    let (mut file, mut image) = DiskFile::open(&path, true, &fixture.policy).unwrap();
    let before = fs::read(&path).unwrap();
    image.write_sector(0, 0, 2, &[0x9a; 512]).unwrap();
    let original_permissions = fs::metadata(&path).unwrap().permissions();
    let mut readonly = original_permissions.clone();
    readonly.set_readonly(true);
    fs::set_permissions(&path, readonly).unwrap();
    let result = file.flush(&mut image);
    fs::set_permissions(&path, original_permissions).unwrap();
    let error = result.unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    assert!(has_original_os_error(&error));
    assert!(image.is_dirty());
    assert_eq!(fs::read(&path).unwrap(), before);
    assert!(fs::read_dir(path.parent().unwrap()).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".msx-disk-")
    }));
    assert!(file.flush(&mut image).unwrap());
    assert!(!image.is_dirty());
}
