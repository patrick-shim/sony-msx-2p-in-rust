//! Explicit post-release verification only. Never execute a downloaded file.
use super::*;
use crate::updates::endpoint::TOKEN;
use std::io::Seek;

mod scratch {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/support/temp_workspace.rs"
    ));
}

#[test]
#[ignore = "requires the current public GitHub release and downloads all installers"]
fn verify_published_installers() {
    assert!(
        std::env::var_os(TOKEN).is_none(),
        "Unset MSX_STUDIO_GITHUB_TOKEN for anonymous release verification"
    );
    let root = scratch::TempWorkspace::new("live-updates");
    let initial = std::fs::read_dir(root.path()).unwrap().count();
    let bytes = latest().expect("read the public stable release");
    for (platform, suffix, magic) in [
        (
            Platform::WindowsX64,
            "windows-x64-Setup.exe",
            b"MZ".as_slice(),
        ),
        (
            Platform::WindowsArm,
            "windows-arm64-Setup.exe",
            b"MZ".as_slice(),
        ),
        (
            Platform::MacUniversal,
            "macos-universal.pkg",
            b"xar!".as_slice(),
        ),
    ] {
        let release = release::select(&bytes, platform, "1.1.0")
            .expect("validate release URL, target, size and digest")
            .expect("an update must be available to the previous build");
        assert_eq!(release.version.to_string(), CURRENT);
        assert_eq!(release.filename, format!("MSX-Studio-{CURRENT}-{suffix}"));
        assert!(
            release::select(&bytes, platform, CURRENT)
                .unwrap()
                .is_none()
        );
        let transfer = Transfer::default();
        let installer = download_into(release.clone(), &transfer, root.path())
            .expect("download and verify the selected installer");
        assert_eq!(transfer.received.load(Ordering::Relaxed), release.size);
        let mut verified = installer.recheck().expect("verify the staged installer");
        verified.rewind().unwrap();
        let mut header = [0; 4];
        verified.read_exact(&mut header).unwrap();
        assert!(header.starts_with(magic), "unexpected installer file type");
        drop(verified);
        drop(installer);
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), initial);
        println!("Verified {} ({} bytes)", release.filename, release.size);
    }
}
