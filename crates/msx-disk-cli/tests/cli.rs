//! Exercise the actual standalone executable and its persistence boundary.
use msx_disk_image::DiskImage;
use msx_disk_storage::WritePolicy;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};
mod scratch {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/support/temp_workspace.rs"
    ));
}
use scratch::TempWorkspace;

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}
fn fixture(name: &str) -> (TempWorkspace, PathBuf) {
    let directory = TempWorkspace::in_artifacts(&workspace(), "disk-cli");
    let path = directory.join(name);
    (directory, path)
}
fn run(arguments: &[&std::ffi::OsStr]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_msx-disk"))
        .args(arguments)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap()
}
fn text(value: &str) -> &std::ffi::OsStr {
    std::ffi::OsStr::new(value)
}
fn code(output: &Output, expected: i32) {
    assert_eq!(
        output.status.code(),
        Some(expected),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn creation_is_canonical_unicode_and_never_overwrites() {
    let (_scratch, path) = fixture("한국어 디스크.dsk");
    let output = run(&[text("--create"), path.as_os_str()]);
    code(&output, 0);
    let absolute = workspace().join(&path);
    let bytes = fs::read(&absolute).unwrap();
    assert_eq!(bytes, DiskImage::formatted_720k().bytes());
    assert_eq!(bytes.len(), 737280);
    assert_eq!(bytes[0x1e], 0xc9, "boot hook must return to Disk BASIC");
    assert_eq!(&bytes[510..515], &[0x55, 0xaa, 0xf9, 0xff, 0xff]);
    code(&run(&[text("--create"), path.as_os_str()]), 2);
    code(
        &run(&[text("--create"), path.as_os_str(), text("--force")]),
        1,
    );
    assert_eq!(fs::read(absolute).unwrap(), bytes);
}

#[test]
fn real_hex_dump_selects_exact_bytes_and_rejects_out_of_bounds_before_output() {
    let (_scratch, path) = fixture("read.dsk");
    let policy = WritePolicy::new(&workspace()).unwrap();
    policy
        .create_image(&path, &DiskImage::formatted_720k())
        .unwrap();
    let row = run(&[
        text("--read"),
        path.as_os_str(),
        text("--range"),
        text("0-10"),
    ]);
    code(&row, 0);
    assert_eq!(
        String::from_utf8(row.stdout).unwrap(),
        "00000000: eb fe 90 53 4f 4e 59 4d  53 58 20 00 02 02 01 00  |...SONYMSX .....|\n"
    );
    let last = run(&[
        text("--read"),
        path.as_os_str(),
        text("--sector"),
        text("1439"),
    ]);
    code(&last, 0);
    let output = String::from_utf8(last.stdout).unwrap();
    assert_eq!(output.lines().count(), 32);
    assert!(output.starts_with("000b3e00:"));
    for arguments in [
        ["--range", "0-b4001"],
        ["--range", "fffffffffffffffe-ffffffffffffffff"],
    ] {
        let output = run(&[
            text("--read"),
            path.as_os_str(),
            text(arguments[0]),
            text(arguments[1]),
        ]);
        code(&output, 3);
        assert!(output.stdout.is_empty());
    }
    let (_short_scratch, short) = fixture("short.bin");
    policy.create_bytes(&short, b"abc").unwrap();
    let output = run(&[text("--read"), short.as_os_str()]);
    code(&output, 0);
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .ends_with("|abc|\n")
    );
    let output = run(&[
        text("--read"),
        short.as_os_str(),
        text("--sector"),
        text("0"),
    ]);
    code(&output, 3);
    assert!(output.stdout.is_empty());
}

#[test]
fn format_requires_exact_size_without_force_and_preserves_refused_files() {
    let root = workspace();
    let policy = WritePolicy::new(&root).unwrap();
    let (_short_scratch, short) = fixture("short.dsk");
    policy.create_bytes(&short, &[0xa5; 512]).unwrap();
    code(&run(&[text("--format"), short.as_os_str()]), 3);
    assert_eq!(fs::read(root.join(&short)).unwrap(), [0xa5; 512]);
    code(
        &run(&[text("--format"), short.as_os_str(), text("--force")]),
        0,
    );
    assert_eq!(
        fs::read(root.join(&short)).unwrap(),
        DiskImage::formatted_720k().bytes()
    );
    let (_full_scratch, full) = fixture("full.dsk");
    policy.create_bytes(&full, &vec![0xa5; 737280]).unwrap();
    code(&run(&[text("--format"), full.as_os_str()]), 0);
    assert_eq!(
        fs::read(root.join(full)).unwrap(),
        DiskImage::formatted_720k().bytes()
    );
}

#[test]
fn parser_and_write_policy_refuse_source_and_workspace_code_targets() {
    // Exercise confinement with a native absolute path, never the real reference.
    // A Windows drive prefix on Unix would fail pathname parsing first.
    let outside = TempWorkspace::new("disk-cli-outside");
    let candidate = outside.join("sony-msx-hbf1xv-codex/forbidden.dsk");
    let source = candidate.as_os_str();
    for arguments in [
        vec![text("--create"), source],
        vec![text("--format"), source, text("--force")],
        vec![text("--format"), text("Cargo.toml"), text("--force")],
        vec![text("--create"), text("artifacts/../Cargo.toml")],
    ] {
        let output = run(&arguments);
        code(&output, 3);
        assert!(output.stdout.is_empty());
        assert!(!candidate.exists());
    }
    for arguments in [
        vec![text("--read"), text("x"), text("--sector"), text("1440")],
        vec![text("--read"), text("x"), text("--range"), text("0x0-10")],
        vec![text("--create"), text("--format"), text("x")],
    ] {
        code(&run(&arguments), 1);
    }
    let help = run(&[text("--help")]);
    code(&help, 0);
    assert!(
        String::from_utf8(help.stdout)
            .unwrap()
            .contains("always refuses overwrite")
    );
}
