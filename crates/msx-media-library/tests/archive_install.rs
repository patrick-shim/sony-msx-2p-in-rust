//! Authored archives and guarded OS-temp projects. No network/game/reference assets.
use msx_media_library::{
    CancellationToken, DownloadedArchive, ErrorKind, InstallContext, MachineGeneration, MediaKind,
    install_project, list_installed, prepare_install, scan_installed, scan_installed_with_cancel,
    verify_installed,
};
use std::{
    fs,
    io::{Cursor, Write},
    path::Path,
};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};
mod scratch {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/support/temp_workspace.rs"
    ));
}

fn context(kind: MediaKind) -> InstallContext {
    InstallContext {
        title: "Example II".into(),
        generation: MachineGeneration::Msx2,
        kind,
        language: Some("English".into()),
        variant: Some("v1.2".into()),
    }
}
fn download(filename: &str, bytes: Vec<u8>) -> DownloadedArchive {
    DownloadedArchive {
        filename: filename.into(),
        source_url: format!("https://example.invalid/{filename}"),
        bytes,
    }
}
fn archive(entries: &[(&str, &[u8])], method: CompressionMethod) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        zip.start_file(
            *name,
            SimpleFileOptions::default().compression_method(method),
        )
        .unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}
fn install_fixture(
    kind: MediaKind,
    filename: &str,
    bytes: Vec<u8>,
) -> msx_media_library::PreparedInstall {
    prepare_install(
        context(kind),
        &[download(filename, bytes)],
        &CancellationToken::new(),
    )
    .unwrap()
}
fn assert_clean_tree(path: &Path) {
    for entry in fs::read_dir(path).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().into_owned();
        assert!(
            !name.ends_with(".zip")
                && !name.starts_with(".msx-install-")
                && name != ".msx-install-owner"
        );
        if entry.file_type().unwrap().is_dir() {
            assert_clean_tree(&entry.path());
        }
    }
}

#[test]
fn multidisk_archive_is_published_complete_naturally_ordered_and_reused_offline() {
    let scratch = scratch::TempWorkspace::new("library-multidisk");
    let disk2 = vec![2; 737280];
    let disk10 = vec![10; 737280];
    let zip = archive(
        &[
            ("Example (EN) v1.2/disk10.dsk", &disk10),
            ("Example (EN) v1.2/disk2.dsk", &disk2),
            ("Read me.txt", b"original docs"),
        ],
        CompressionMethod::Deflated,
    );
    let prepared = install_fixture(MediaKind::Disk, "Example-II-English-v1.2.zip", zip);
    assert_eq!(prepared.media_count(), 2);
    assert_eq!(prepared.total_bytes(), 2 * 737280);
    let first = install_project(scratch.path(), &prepared, &CancellationToken::new()).unwrap();
    assert!(!first.reused);
    assert_eq!(first.language.as_deref(), Some("English"));
    assert_eq!(first.variant.as_deref(), Some("v1.2"));
    assert_eq!(
        first.source_urls,
        vec!["https://example.invalid/Example-II-English-v1.2.zip"]
    );
    assert_eq!(first.paths.len(), 2);
    assert_eq!(fs::read(&first.paths[0]).unwrap(), disk2);
    assert_eq!(fs::read(&first.paths[1]).unwrap(), disk10);
    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(&first.manifest).unwrap()).unwrap();
    assert_eq!(json["title"], "Example II");
    assert_eq!(json["language"], "English");
    assert_eq!(json["variant"], "v1.2");
    assert_eq!(
        json["sources"][0]["filename"],
        "Example-II-English-v1.2.zip"
    );
    assert_eq!(
        json["media"][0]["original_member"],
        "Example (EN) v1.2/disk2.dsk"
    );
    assert_eq!(json["media"][0]["sha256"].as_str().unwrap().len(), 64);
    let again = install_project(scratch.path(), &prepared, &CancellationToken::new()).unwrap();
    assert!(again.reused);
    assert_eq!(again.paths, first.paths);
    let listed = list_installed(scratch.path()).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].paths, first.paths);
    assert_clean_tree(scratch.path());
}

#[test]
fn raw_rom_and_disk_sources_install_without_archive_or_temp_residue() {
    let scratch = scratch::TempWorkspace::new("library-raw");
    for (kind, name, bytes) in [
        (MediaKind::Rom, "Title (Japan) v2.MX2", vec![0x41; 32768]),
        (MediaKind::Disk, "Title Disk 1 of 2.DSK", vec![0; 368640]),
    ] {
        let prepared = install_fixture(kind, name, bytes.clone());
        let installed =
            install_project(scratch.path(), &prepared, &CancellationToken::new()).unwrap();
        assert_eq!(fs::read(&installed.paths[0]).unwrap(), bytes);
        let leaf = installed.paths[0].file_name().unwrap().to_str().unwrap();
        assert!(!leaf.contains(' ') && !leaf.contains('('));
        assert_eq!(installed.kind, kind);
    }
    assert_eq!(list_installed(scratch.path()).unwrap().len(), 2);
    assert_clean_tree(scratch.path());
}

#[test]
fn same_title_with_distinct_source_identity_does_not_collide() {
    let scratch = scratch::TempWorkspace::new("library-identities");
    let a = download("same.rom", vec![0; 8192]);
    let mut b = a.clone();
    b.source_url = "https://example.invalid/other/same.rom".into();
    let a = prepare_install(context(MediaKind::Rom), &[a], &CancellationToken::new()).unwrap();
    let b = prepare_install(context(MediaKind::Rom), &[b], &CancellationToken::new()).unwrap();
    let a = install_project(scratch.path(), &a, &CancellationToken::new()).unwrap();
    let b = install_project(scratch.path(), &b, &CancellationToken::new()).unwrap();
    assert_ne!(a.directory, b.directory);
    assert_ne!(a.paths, b.paths);
}

#[test]
fn an_edited_existing_file_is_never_overwritten_or_claimed_as_verified() {
    let scratch = scratch::TempWorkspace::new("library-existing-edit");
    let prepared = install_fixture(MediaKind::Disk, "game.dsk", vec![0; 737280]);
    let set = install_project(scratch.path(), &prepared, &CancellationToken::new()).unwrap();
    fs::write(&set.paths[0], b"user progress must stay").unwrap();
    let result = install_project(scratch.path(), &prepared, &CancellationToken::new());
    assert_eq!(result.unwrap_err().kind, ErrorKind::AlreadyExists);
    assert_eq!(fs::read(&set.paths[0]).unwrap(), b"user progress must stay");
    assert!(list_installed(scratch.path()).is_err());
    assert_clean_tree(scratch.path());
}

#[test]
fn scanner_retains_healthy_releases_when_a_different_set_was_edited() {
    let scratch = scratch::TempWorkspace::new("library-partial-scan");
    let healthy = install_project(
        scratch.path(),
        &install_fixture(MediaKind::Rom, "healthy.rom", vec![1; 8192]),
        &CancellationToken::new(),
    )
    .unwrap();
    let changed = install_project(
        scratch.path(),
        &install_fixture(MediaKind::Rom, "changed.rom", vec![2; 8192]),
        &CancellationToken::new(),
    )
    .unwrap();
    fs::write(&changed.paths[0], b"user edited").unwrap();
    let scan = scan_installed(scratch.path()).unwrap();
    assert_eq!(scan.sets.len(), 1);
    assert_eq!(scan.sets[0].paths, healthy.paths);
    assert_eq!(scan.warnings.len(), 1);
    assert!(
        list_installed(scratch.path()).is_err(),
        "strict API keeps its contract"
    );
    assert_eq!(fs::read(&changed.paths[0]).unwrap(), b"user edited");
}

#[test]
fn cancelled_operations_do_not_create_a_media_directory() {
    let scratch = scratch::TempWorkspace::new("library-cancel");
    let cancel = CancellationToken::new();
    cancel.cancel();
    assert!(
        prepare_install(
            context(MediaKind::Rom),
            &[download("game.rom", vec![0; 8192])],
            &cancel
        )
        .unwrap_err()
        .is_cancelled()
    );
    let prepared = install_fixture(MediaKind::Rom, "game.rom", vec![0; 8192]);
    assert!(
        install_project(scratch.path(), &prepared, &cancel)
            .unwrap_err()
            .is_cancelled()
    );
    assert!(!scratch.join("roms").exists());
    assert!(!scratch.join("disks").exists());
    assert!(
        scan_installed_with_cancel(scratch.path(), &cancel)
            .unwrap_err()
            .is_cancelled()
    );
}

#[test]
fn a_complete_64_member_release_respects_the_shared_count_limit() {
    let scratch = scratch::TempWorkspace::new("library-64-members");
    let mut downloads: Vec<_> = (1..=64)
        .map(|n| download(&format!("disk{n}.rom"), vec![n; 8192]))
        .collect();
    let prepared = prepare_install(
        context(MediaKind::Rom),
        &downloads,
        &CancellationToken::new(),
    )
    .unwrap();
    assert_eq!(prepared.media_count(), 64);
    let set = install_project(scratch.path(), &prepared, &CancellationToken::new()).unwrap();
    assert_eq!(set.paths.len(), 64);
    assert_eq!(scan_installed(scratch.path()).unwrap().sets.len(), 1);
    downloads.push(download("disk65.rom", vec![65; 8192]));
    assert_eq!(
        prepare_install(
            context(MediaKind::Rom),
            &downloads,
            &CancellationToken::new()
        )
        .unwrap_err()
        .kind,
        ErrorKind::LimitExceeded
    );
}

#[test]
fn a_padded_html_error_response_is_not_a_structurally_valid_rom() {
    for signature in [
        "  <!doctype HTML><html>error",
        "\u{feff}\r\n<HTML>unavailable",
    ] {
        let mut bytes = signature.as_bytes().to_vec();
        bytes.resize(8192, b' ');
        assert_eq!(
            prepare_install(
                context(MediaKind::Rom),
                &[download("error.rom", bytes)],
                &CancellationToken::new()
            )
            .unwrap_err()
            .kind,
            ErrorKind::InvalidMedia
        );
    }
}

#[test]
fn before_play_verification_accepts_only_rom_members_from_the_cached_release() {
    let scratch = scratch::TempWorkspace::new("library-verify-rom");
    let bytes = archive(
        &[("one.rom", &[1; 8192]), ("two.rom", &[2; 8192])],
        CompressionMethod::Stored,
    );
    let set = install_project(
        scratch.path(),
        &install_fixture(MediaKind::Rom, "game.zip", bytes),
        &CancellationToken::new(),
    )
    .unwrap();
    let mut choice = set.clone();
    choice.paths = vec![set.paths[1].clone()];
    let verified = verify_installed(scratch.path(), &choice, &CancellationToken::new()).unwrap();
    assert_eq!(verified.paths, choice.paths);
    assert_eq!(verified.manifest_sha256, set.manifest_sha256);
    fs::write(scratch.join("foreign.rom"), vec![3; 8192]).unwrap();
    choice.paths = vec![scratch.join("foreign.rom")];
    assert!(verify_installed(scratch.path(), &choice, &CancellationToken::new()).is_err());
    let cancel = CancellationToken::new();
    cancel.cancel();
    assert!(
        verify_installed(scratch.path(), &set, &cancel)
            .unwrap_err()
            .is_cancelled()
    );
}

#[test]
fn before_play_verification_preserves_full_disk_rotation_and_rejects_missing_disks() {
    let scratch = scratch::TempWorkspace::new("library-verify-disk");
    let disks = [vec![1; 737280], vec![2; 737280], vec![3; 737280]];
    let bytes = archive(
        &[
            ("disk1.dsk", &disks[0]),
            ("disk2.dsk", &disks[1]),
            ("disk3.dsk", &disks[2]),
        ],
        CompressionMethod::Deflated,
    );
    let set = install_project(
        scratch.path(),
        &install_fixture(MediaKind::Disk, "game.zip", bytes),
        &CancellationToken::new(),
    )
    .unwrap();
    let mut rotated = set.clone();
    rotated.paths.rotate_left(1);
    assert_eq!(
        verify_installed(scratch.path(), &rotated, &CancellationToken::new())
            .unwrap()
            .paths,
        rotated.paths
    );
    rotated.paths.swap(0, 1);
    assert!(verify_installed(scratch.path(), &rotated, &CancellationToken::new()).is_err());
    rotated.paths = vec![set.paths[0].clone()];
    assert!(verify_installed(scratch.path(), &rotated, &CancellationToken::new()).is_err());
}

#[test]
fn editing_media_and_its_sidecar_together_does_not_match_cached_provenance() {
    use sha2::{Digest, Sha256};
    let scratch = scratch::TempWorkspace::new("library-verify-provenance");
    let set = install_project(
        scratch.path(),
        &install_fixture(MediaKind::Rom, "game.rom", vec![1; 8192]),
        &CancellationToken::new(),
    )
    .unwrap();
    let changed = vec![2; 8192];
    fs::write(&set.paths[0], &changed).unwrap();
    let mut json: serde_json::Value =
        serde_json::from_slice(&fs::read(&set.manifest).unwrap()).unwrap();
    json["media"][0]["sha256"] = format!("{:x}", Sha256::digest(&changed)).into();
    fs::write(&set.manifest, serde_json::to_vec_pretty(&json).unwrap()).unwrap();
    assert!(verify_installed(scratch.path(), &set, &CancellationToken::new()).is_err());
    assert_eq!(fs::read(&set.paths[0]).unwrap(), changed);
}

#[cfg(any(windows, unix))]
#[test]
fn a_retargeted_cached_release_directory_is_rejected_before_play() {
    let scratch = scratch::TempWorkspace::new("library-verify-retarget");
    let original = install_project(
        scratch.path(),
        &install_fixture(MediaKind::Rom, "original.rom", vec![1; 8192]),
        &CancellationToken::new(),
    )
    .unwrap();
    let other = install_project(
        scratch.path(),
        &install_fixture(MediaKind::Rom, "other.rom", vec![2; 8192]),
        &CancellationToken::new(),
    )
    .unwrap();
    let backup = scratch.join("preserved-original");
    assert!(original.directory.starts_with(scratch.path()) && backup.starts_with(scratch.path()));
    fs::rename(&original.directory, &backup).unwrap();
    #[cfg(windows)]
    {
        let status = std::process::Command::new("powershell.exe").args(["-NoProfile", "-NonInteractive", "-Command", "$null=New-Item -ItemType Junction -Path $env:MSX_TEST_LINK -Value $env:MSX_TEST_TARGET -ErrorAction Stop"])
            .env("MSX_TEST_LINK", scratch::shell_path(&original.directory)).env("MSX_TEST_TARGET", scratch::shell_path(&other.directory)).status().unwrap();
        assert!(status.success());
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&other.directory, &original.directory).unwrap();
    assert_eq!(original.directory.canonicalize().unwrap(), other.directory);
    assert!(original.directory.join(".msx-media.json").is_file());
    assert!(verify_installed(scratch.path(), &original, &CancellationToken::new()).is_err());
    assert_eq!(fs::read(&other.paths[0]).unwrap(), vec![2; 8192]);
    assert!(backup.join(".msx-media.json").is_file());
}

#[test]
fn unsafe_archive_paths_are_rejected_even_when_not_media() {
    for name in [
        "../escape.rom",
        "/absolute.rom",
        "C:/drive.rom",
        "a\\escape.rom",
        "a/../b.rom",
        "CON.rom",
        " CON.rom",
        "LPT1 .txt",
        "aux.txt",
        "LPT1.txt",
        "COM¹.txt",
        "a/trailing. ",
        "a//double.rom",
        "a/./b.rom",
        "file.rom:stream",
        "escape?.txt",
    ] {
        let bytes = archive(
            &[("valid.rom", &[0; 8192]), (name, b"untrusted")],
            CompressionMethod::Stored,
        );
        let result = prepare_install(
            context(MediaKind::Rom),
            &[download("game.zip", bytes)],
            &CancellationToken::new(),
        );
        assert_eq!(
            result.unwrap_err().kind,
            ErrorKind::InvalidArchive,
            "accepted unsafe archive name {name}"
        );
    }
}

#[test]
fn symlinks_and_file_directory_overlaps_are_rejected() {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.add_symlink(
        "redirect.rom",
        "../../outside",
        SimpleFileOptions::default(),
    )
    .unwrap();
    let result = prepare_install(
        context(MediaKind::Rom),
        &[download("game.zip", zip.finish().unwrap().into_inner())],
        &CancellationToken::new(),
    );
    assert_eq!(result.unwrap_err().kind, ErrorKind::InvalidArchive);
    let bytes = archive(
        &[("folder.rom", &[0; 8192]), ("folder.rom/child.txt", b"bad")],
        CompressionMethod::Stored,
    );
    assert_eq!(
        prepare_install(
            context(MediaKind::Rom),
            &[download("game.zip", bytes)],
            &CancellationToken::new()
        )
        .unwrap_err()
        .kind,
        ErrorKind::InvalidArchive
    );
}

#[test]
fn case_aliases_and_duplicates_are_rejected() {
    let mut bytes = archive(
        &[("first.rom", &[0; 8192]), ("other.rom", &[1; 8192])],
        CompressionMethod::Stored,
    );
    let offsets: Vec<_> = bytes
        .windows(4)
        .enumerate()
        .filter_map(|(i, s)| (s == b"PK\x01\x02").then_some(i))
        .collect();
    let second = offsets[1] + 46;
    bytes[second..second + 9].copy_from_slice(b"FIRST.rom");
    assert!(
        prepare_install(
            context(MediaKind::Rom),
            &[download("game.zip", bytes)],
            &CancellationToken::new()
        )
        .is_err()
    );
}

#[test]
fn corrupt_payload_and_wrong_declared_size_are_rejected() {
    let original = archive(&[("game.rom", &[0x41; 8192])], CompressionMethod::Stored);
    let mut corrupt = original.clone();
    let name = usize::from(u16::from_le_bytes([corrupt[26], corrupt[27]]));
    let extra = usize::from(u16::from_le_bytes([corrupt[28], corrupt[29]]));
    corrupt[30 + name + extra] ^= 1;
    assert_eq!(
        prepare_install(
            context(MediaKind::Rom),
            &[download("game.zip", corrupt)],
            &CancellationToken::new()
        )
        .unwrap_err()
        .kind,
        ErrorKind::InvalidArchive
    );
    let mut wrong_size = original;
    let central = wrong_size
        .windows(4)
        .position(|s| s == b"PK\x01\x02")
        .unwrap();
    wrong_size[central + 24..central + 28].copy_from_slice(&9000u32.to_le_bytes());
    assert!(
        prepare_install(
            context(MediaKind::Rom),
            &[download("game.zip", wrong_size)],
            &CancellationToken::new()
        )
        .is_err()
    );
}

#[test]
fn oversized_expansion_and_archive_entry_counts_are_rejected() {
    let huge = vec![0; 8 * 1024 * 1024 + 1];
    let bytes = archive(&[("bomb.txt", &huge)], CompressionMethod::Deflated);
    assert_eq!(
        prepare_install(
            context(MediaKind::Rom),
            &[download("game.zip", bytes)],
            &CancellationToken::new()
        )
        .unwrap_err()
        .kind,
        ErrorKind::LimitExceeded
    );
    let mut count = archive(&[("game.rom", &[0; 8192])], CompressionMethod::Stored);
    let end = count.windows(4).rposition(|s| s == b"PK\x05\x06").unwrap();
    count[end + 8..end + 10].copy_from_slice(&257u16.to_le_bytes());
    count[end + 10..end + 12].copy_from_slice(&257u16.to_le_bytes());
    assert_eq!(
        prepare_install(
            context(MediaKind::Rom),
            &[download("game.zip", count)],
            &CancellationToken::new()
        )
        .unwrap_err()
        .kind,
        ErrorKind::LimitExceeded
    );
}

#[test]
fn mismatched_or_invalid_media_cannot_publish_a_partial_valid_sibling() {
    for entries in [
        vec![("good.dsk", vec![0; 737280]), ("bad.dsk", vec![0; 100])],
        vec![("good.dsk", vec![0; 737280]), ("other.rom", vec![0; 8192])],
    ] {
        let refs: Vec<_> = entries.iter().map(|(n, b)| (*n, b.as_slice())).collect();
        assert!(
            prepare_install(
                context(MediaKind::Disk),
                &[download(
                    "game.zip",
                    archive(&refs, CompressionMethod::Deflated)
                )],
                &CancellationToken::new()
            )
            .is_err()
        );
    }
    assert!(
        prepare_install(
            context(MediaKind::Rom),
            &[download("game.rom", vec![0; 123])],
            &CancellationToken::new()
        )
        .is_err()
    );
}

#[test]
fn offline_listing_has_no_creation_side_effects_and_rejects_manifest_traversal() {
    let scratch = scratch::TempWorkspace::new("library-listing");
    assert!(list_installed(scratch.path()).unwrap().is_empty());
    assert!(!scratch.join("roms").exists() && !scratch.join("disks").exists());
    let set = install_project(
        scratch.path(),
        &install_fixture(MediaKind::Rom, "game.rom", vec![0; 8192]),
        &CancellationToken::new(),
    )
    .unwrap();
    fs::write(scratch.join("keep.rom"), b"keep").unwrap();
    let mut json: serde_json::Value =
        serde_json::from_slice(&fs::read(&set.manifest).unwrap()).unwrap();
    json["media"][0]["filename"] = "../../keep.rom".into();
    fs::write(&set.manifest, serde_json::to_vec(&json).unwrap()).unwrap();
    assert!(list_installed(scratch.path()).is_err());
    assert_eq!(fs::read(scratch.join("keep.rom")).unwrap(), b"keep");
}

#[cfg(any(windows, unix))]
#[test]
fn a_project_media_directory_link_cannot_redirect_install_writes() {
    let scratch = scratch::TempWorkspace::new("library-link-root");
    let outside = scratch::TempWorkspace::new("library-link-outside");
    fs::write(outside.join("keep.txt"), b"keep").unwrap();
    let link = scratch.join("roms");
    #[cfg(windows)]
    {
        let status = std::process::Command::new("powershell.exe").args(["-NoProfile", "-NonInteractive", "-Command", "$null=New-Item -ItemType Junction -Path $env:MSX_TEST_LINK -Value $env:MSX_TEST_TARGET -ErrorAction Stop"])
            .env("MSX_TEST_LINK", scratch::shell_path(&link)).env("MSX_TEST_TARGET", scratch::shell_path(outside.path())).status().unwrap();
        assert!(status.success());
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.path(), &link).unwrap();
    assert_eq!(link.canonicalize().unwrap(), outside.path());
    assert_eq!(fs::read(link.join("keep.txt")).unwrap(), b"keep");
    assert!(
        install_project(
            scratch.path(),
            &install_fixture(MediaKind::Rom, "game.rom", vec![0; 8192]),
            &CancellationToken::new()
        )
        .is_err()
    );
    assert_eq!(fs::read(outside.join("keep.txt")).unwrap(), b"keep");
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 2); // file + guard marker
}
