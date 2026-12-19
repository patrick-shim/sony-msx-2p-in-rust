//! Scratch cleanup is constrained to create-new owned roots, including unwind.
#[path = "support/temp_workspace.rs"]
mod scratch;
use scratch::TempWorkspace;
use std::{fs, path::Path};

#[test]
fn unique_os_temp_roots_remove_nested_outputs_when_dropped() {
    let first = TempWorkspace::new("lifecycle");
    let second = TempWorkspace::new("lifecycle");
    assert_ne!(first.path(), second.path());
    assert_eq!(
        first.parent(),
        Some(std::env::temp_dir().canonicalize().unwrap().as_path())
    );
    let path = first.path().to_owned();
    fs::create_dir_all(first.join("nested")).unwrap();
    fs::write(first.join("nested/output.log"), b"temporary").unwrap();
    drop(first);
    assert!(!path.exists());
    assert!(second.path().exists());
}

#[test]
fn unwind_cleans_scratch_without_touching_a_sibling_and_rejects_path_prefixes() {
    assert!(TempWorkspace::try_new("../escape").is_err());
    let sibling = TempWorkspace::new("unwind-sibling");
    let guard = TempWorkspace::new("unwind");
    let path = guard.path().to_owned();
    let failed = std::panic::catch_unwind(move || {
        let _guard = guard;
        panic!("simulated failing test");
    });
    assert!(failed.is_err());
    assert!(!path.exists());
    assert!(sibling.path().exists());
}

#[cfg(windows)]
fn link(link: &Path, target: &Path) {
    let output = std::process::Command::new("powershell.exe")
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command",
            "$ErrorActionPreference='Stop'; New-Item -ItemType Junction -Path $env:MSX_TEST_LINK -Target $env:MSX_TEST_TARGET | Out-Null"])
        .env("MSX_TEST_LINK", scratch::shell_path(link)).env("MSX_TEST_TARGET", scratch::shell_path(target)).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
#[cfg(unix)]
fn link(link: &Path, target: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[test]
fn removing_owned_scratch_does_not_follow_a_child_directory_link() {
    let protected = TempWorkspace::new("protected-sibling");
    fs::write(protected.join("valuable.bin"), b"keep").unwrap();
    let scratch = TempWorkspace::new("link-owner");
    link(&scratch.join("linked"), protected.path());
    assert_eq!(
        fs::read(scratch.join("linked/valuable.bin")).unwrap(),
        b"keep"
    );
    let path = scratch.path().to_owned();
    drop(scratch);
    assert!(!path.exists());
    assert_eq!(fs::read(protected.join("valuable.bin")).unwrap(), b"keep");
}

#[test]
fn artifact_guard_keeps_a_nonempty_shared_parent() {
    let workspace = TempWorkspace::new("artifact-policy");
    let first = TempWorkspace::in_artifacts(workspace.path(), "first");
    let second = TempWorkspace::in_artifacts(workspace.path(), "second");
    let parent = first.parent().unwrap().to_owned();
    drop(first);
    assert!(parent.exists() && second.path().exists());
    drop(second);
    assert!(!parent.exists());
    assert!(workspace.path().exists());
}
