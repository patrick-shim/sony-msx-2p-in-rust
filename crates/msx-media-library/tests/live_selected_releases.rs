//! Explicit network acceptance coverage. Ordinary `cargo test` remains offline.
//! This selects eight named ZIPs for six releases; it never bulk-downloads a
//! directory. All archive bytes remain in RAM and installed files use RAII temp.
use msx_media_library::{
    CancellationToken, Catalog, CatalogEntry, CatalogRelease, CatalogSource, InstallContext,
    Language, LibraryClient, MediaKind, install_project, prepare_install, scan_installed,
};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

mod scratch {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/support/temp_workspace.rs"
    ));
}

// Exact catalog identities, not "the first available file". Changes require
// review rather than silently fetching a different/larger release.
const SELECTIONS: [(usize, &[&str]); 6] = [
    (0, &["Digital Invader - aburi6800 (2025).zip"]),
    (1, &["AntiAir (2024)(Inufuto).zip"]),
    (2, &["1942 - Capcom (1987) [GoodMSX] [9].zip"]),
    (3, &["Feedback (1988)(Tecno Soft)(ja).zip"]),
    (4, &["Ghostly Manor - 9958 Crew (2022).zip"]),
    (
        5,
        &[
            "F-1 Spirit 3D Special (1988)(Konami)(Disk 1 of 3)(Opening Disk).zip",
            "F-1 Spirit 3D Special (1988)(Konami)(Disk 2 of 3)(Game Disk A).zip",
            "F-1 Spirit 3D Special (1988)(Konami)(Disk 3 of 3)(Game Disk B).zip",
        ],
    ),
];

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn selected_release(catalog: &Catalog, source: CatalogSource, names: &[&str]) -> CatalogRelease {
    let entries: Vec<&CatalogEntry> = names
        .iter()
        .map(|name| {
            catalog
                .entries
                .iter()
                .find(|entry| entry.source == source && entry.filename == *name)
                .unwrap_or_else(|| {
                    panic!(
                        "Reviewed selection missing from {}: {name}",
                        source.directory_url()
                    )
                })
        })
        .collect();
    let groups = catalog.groups(&entries[0].title, Some(source.machine), Some(source.kind));
    let release = groups
        .iter()
        .filter(|group| group.title == entries[0].title)
        .flat_map(|group| &group.releases)
        .find(|release| {
            release.entries.len() == names.len()
                && release
                    .entries
                    .iter()
                    .all(|entry| names.contains(&entry.filename.as_str()))
        })
        .unwrap_or_else(|| panic!("Selected filenames did not form one unmixed release: {names:?}"))
        .clone();
    assert!(
        release.complete,
        "Selected disk set is incomplete: {names:?}"
    );
    if names.len() > 1 {
        assert_eq!(release.expected_disks, Some(names.len() as u8));
        for (index, entry) in release.entries.iter().enumerate() {
            assert_eq!(usize::from(entry.disk.unwrap().number), index + 1);
        }
    }
    release
}

fn assert_no_archives_or_stages(root: &Path) {
    for entry in fs::read_dir(root).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().into_owned();
        assert!(
            !name.to_ascii_lowercase().ends_with(".zip"),
            "Retained ZIP: {}",
            entry.path().display()
        );
        assert!(
            !name.starts_with(".msx-install-"),
            "Retained stage: {}",
            entry.path().display()
        );
        if entry.file_type().unwrap().is_dir() {
            assert_no_archives_or_stages(&entry.path());
        }
    }
}

#[test]
#[ignore = "Opt-in: six reviewed File-Hunter releases, eight sequential ZIPs; OS-temp only"]
fn selected_rom_and_disk_releases_install_and_reuse_offline_across_all_generations() {
    let scratch = scratch::TempWorkspace::new("library-live-selected");
    let cancel = CancellationToken::new();
    let mut client = LibraryClient::new().unwrap();
    let catalog = client.fetch_catalog(&cancel, |_| {}).unwrap();
    println!(
        "Catalog: {} entries across six reviewed sources",
        catalog.entries.len()
    );
    let mut installed = Vec::new();
    let mut compressed_total = 0usize;
    let mut selected_archives = 0;
    for (source_index, names) in SELECTIONS {
        let source = CatalogSource::ALL[source_index];
        let release = selected_release(&catalog, source, names);
        let mut downloads = Vec::new();
        for entry in &release.entries {
            let download = client.download(entry, &cancel, |_| {}).unwrap();
            assert!(
                download.bytes.starts_with(b"PK\x03\x04"),
                "Named ZIP is not a ZIP: {}",
                entry.filename
            );
            assert!(
                download.bytes.len() <= 2 * 1024 * 1024,
                "Reviewed small selection grew beyond 2 MiB"
            );
            compressed_total += download.bytes.len();
            assert!(
                compressed_total <= 8 * 1024 * 1024,
                "Selected acceptance fixtures exceed 8 MiB total"
            );
            selected_archives += 1;
            println!(
                "ARCHIVE | {} {} | {} | bytes={} | sha256={}",
                source.machine,
                source.kind,
                entry.filename,
                download.bytes.len(),
                hash(&download.bytes)
            );
            downloads.push(download);
        }
        let context = InstallContext {
            title: release.entries[0].title.clone(),
            generation: source.machine,
            kind: source.kind,
            language: (release.language != Language::Unknown).then(|| release.language.to_string()),
            variant: Some(release.label.clone()),
        };
        let prepared = prepare_install(context, &downloads, &cancel).unwrap();
        assert_eq!(
            prepared.media_count(),
            names.len(),
            "Each reviewed ZIP is expected to contain one selected media image"
        );
        let set = install_project(scratch.path(), &prepared, &cancel).unwrap();
        assert!(!set.reused);
        assert_eq!(set.paths.len(), names.len());
        assert!(set.directory.starts_with(scratch.path()));
        assert!(set.manifest.starts_with(&set.directory));
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(&set.manifest).unwrap()).unwrap();
        let sources = manifest["sources"].as_array().unwrap();
        assert_eq!(sources.len(), downloads.len());
        for download in &downloads {
            let record = sources
                .iter()
                .find(|record| record["filename"] == download.filename)
                .unwrap();
            assert_eq!(record["source_url"], download.source_url);
            assert_eq!(record["sha256"], hash(&download.bytes));
            assert_eq!(record["bytes"], download.bytes.len() as u64);
        }
        let records = manifest["media"].as_array().unwrap();
        let mut file_hashes = Vec::new();
        for path in &set.paths {
            let bytes = fs::read(path).unwrap();
            let digest = hash(&bytes);
            let filename = path.file_name().unwrap().to_str().unwrap();
            let record = records
                .iter()
                .find(|record| record["filename"] == filename)
                .unwrap();
            assert_eq!(record["sha256"], digest);
            assert_eq!(record["bytes"], bytes.len() as u64);
            if source.kind == MediaKind::Disk {
                assert!(
                    matches!(bytes.len(), 368_640 | 737_280),
                    "Installed disk must use a supported raw MSX geometry"
                );
            }
            println!(
                "INSTALLED | {} {} | {} | {} | bytes={} | sha256={digest}",
                source.machine,
                source.kind,
                set.title,
                path.display(),
                bytes.len()
            );
            file_hashes.push(digest);
        }
        installed.push((prepared, set, file_hashes));
    }
    assert_eq!(selected_archives, 8);
    // Reuse and discovery have no client or downloaded ZIP bytes available.
    drop(client);
    drop(catalog);
    let scan = scan_installed(scratch.path()).unwrap();
    assert!(scan.warnings.is_empty(), "{:?}", scan.warnings);
    assert_eq!(scan.sets.len(), 6);
    for (prepared, original, file_hashes) in installed {
        let offline = scan
            .sets
            .iter()
            .find(|set| set.directory == original.directory)
            .unwrap();
        assert_eq!(offline.paths, original.paths);
        let reused = install_project(scratch.path(), &prepared, &cancel).unwrap();
        assert!(reused.reused);
        assert_eq!(reused.paths, original.paths);
        for (path, expected) in reused.paths.iter().zip(file_hashes) {
            assert_eq!(hash(&fs::read(path).unwrap()), expected);
        }
    }
    assert_no_archives_or_stages(scratch.path());
    println!(
        "PASS: six releases, eight archives, compressed_bytes={compressed_total}; offline scan/reuse; no ZIP or staging residue"
    );
    // TempWorkspace drops after every client/file handle, also during unwinding.
}
