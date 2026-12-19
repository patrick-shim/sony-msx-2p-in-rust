//! Exercise the actual headless binary, including multiline keyboard pacing
//! during blocking BIOS disk I/O and automatic exit write-back.
use msx_disk_image::DiskImage;
use msx_disk_storage::WritePolicy;
#[path = "support/temp_workspace.rs"]
mod scratch;
use scratch::TempWorkspace;
use std::{path::Path, process::Command};

#[test]
fn cli_saves_then_reopens_and_paces_load_before_typing_run() {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR"));
    let policy = WritePolicy::new(workspace).unwrap();
    let directory = TempWorkspace::in_artifacts(workspace, "fdc-host");
    let path = directory.join("work.dsk");
    policy
        .create_image(&path, &DiskImage::formatted_720k())
        .unwrap();
    let save = Command::new(env!("CARGO_BIN_EXE_sony-msx"))
        .current_dir(workspace)
        .args(["boot", "--expect", "basic", "--disk"])
        .arg(&path)
        .args([
            "--disk-writable",
            "--type",
            "10 PRINT 42\nSAVE \"TEST.BAS\",A",
            "--settle-frames",
            "600",
        ])
        .output()
        .unwrap();
    assert!(
        save.status.success(),
        "{}",
        String::from_utf8_lossy(&save.stderr)
    );
    let saved = std::fs::read(&path).unwrap();
    assert!(
        saved
            .windows(14)
            .any(|bytes| bytes == b"10 PRINT 42\r\n\x1a")
    );
    let load = Command::new(env!("CARGO_BIN_EXE_sony-msx"))
        .current_dir(workspace)
        .args(["boot", "--expect", "basic", "--disk"])
        .arg(&path)
        .args(["--type", "LOAD \"TEST.BAS\"\nRUN", "--settle-frames", "600"])
        .output()
        .unwrap();
    assert!(
        load.status.success(),
        "{}",
        String::from_utf8_lossy(&load.stderr)
    );
    let screen = String::from_utf8(load.stdout).unwrap();
    assert!(screen.lines().any(|line| line.trim() == "42"), "{screen}");
    assert!(!screen.contains("Syntax error"), "{screen}");
    assert_eq!(
        std::fs::read(&path).unwrap(),
        saved,
        "default read-only mount changed the host image"
    );
}
