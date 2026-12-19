use super::*;
use std::cell::Cell;
mod scratch {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/support/temp_workspace.rs"
    ));
}

const START: u64 = 1_800_000_000;
fn at(seconds: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(seconds)
}
fn catalog(name: &str) -> Catalog {
    let mut entry = CatalogEntry::from_filename(CatalogSource::ALL[3], name).unwrap();
    entry.estimated_bytes = Some(720_000);
    Catalog {
        entries: vec![entry],
    }
}
fn offline() -> Result<Catalog> {
    Err(LibraryError::new(ErrorKind::Network, "offline fixture"))
}
fn load(
    root: &Path,
    mode: CatalogLoadMode,
    seconds: u64,
    fetch: impl FnOnce() -> Result<Catalog>,
) -> Result<CatalogSnapshot> {
    load_catalog(root, mode, at(seconds), &CancellationToken::new(), fetch)
}
fn initial(root: &Path) -> Vec<u8> {
    let value = load(root, CatalogLoadMode::UseCache, START, || {
        Ok(catalog("Example (en)(Disk 1 of 2).zip"))
    })
    .unwrap();
    assert_eq!(value.origin, CatalogOrigin::Network);
    assert_eq!(value.warning, None);
    fs::read(root.join(CATALOG_CACHE_RELATIVE_PATH)).unwrap()
}
fn no_stage(root: &Path) {
    for entry in fs::read_dir(root.join("local/catalogs")).unwrap() {
        assert!(
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".file-hunter-cache-")
        );
    }
}

#[test]
fn cold_launch_fetches_once_and_new_loader_uses_disk_without_network() {
    let root = scratch::TempWorkspace::new("catalog-cache-restart");
    let calls = Cell::new(0);
    let first = load(root.path(), CatalogLoadMode::UseCache, START, || {
        calls.set(calls.get() + 1);
        Ok(catalog("Example (en)(Disk 1 of 2).zip"))
    })
    .unwrap();
    assert_eq!(first.origin, CatalogOrigin::Network);
    let second = load(root.path(), CatalogLoadMode::UseCache, START + 1, || {
        calls.set(calls.get() + 1);
        panic!("fresh persistent cache must not invoke fetch")
    })
    .unwrap();
    assert_eq!(calls.get(), 1);
    assert_eq!(second.origin, CatalogOrigin::Cache);
    assert_eq!(second.catalog, first.catalog);
    assert_eq!(second.fetched_at_unix_secs, START);
    assert!(
        second.catalog.entries[0]
            .download_url()
            .unwrap()
            .starts_with(CatalogSource::ALL[3].directory_url())
    );
    no_stage(root.path());
}

#[test]
fn explicit_refresh_replaces_a_fresh_cache_and_survives_restart() {
    let root = scratch::TempWorkspace::new("catalog-cache-refresh");
    let old = initial(root.path());
    let snapshot = load(root.path(), CatalogLoadMode::Refresh, START + 2, || {
        Ok(catalog("New (ja).zip"))
    })
    .unwrap();
    assert_eq!(snapshot.origin, CatalogOrigin::Network);
    assert_ne!(
        fs::read(root.join(CATALOG_CACHE_RELATIVE_PATH)).unwrap(),
        old
    );
    let restarted = load(root.path(), CatalogLoadMode::UseCache, START + 3, || {
        panic!("already refreshed")
    })
    .unwrap();
    assert_eq!(restarted.catalog, snapshot.catalog);
    assert_eq!(restarted.fetched_at_unix_secs, START + 2);
    no_stage(root.path());
}

#[test]
#[cfg(windows)]
fn existing_uppercase_cache_directories_are_reused_without_another_fetch() {
    let root = scratch::TempWorkspace::new("catalog-cache-uppercase");
    fs::create_dir_all(root.join("LOCAL/CATALOGS")).unwrap();
    let first = load(root.path(), CatalogLoadMode::UseCache, START, || {
        Ok(catalog("Existing directories.zip"))
    })
    .unwrap();
    assert_eq!(first.warning, None);
    let second = load(root.path(), CatalogLoadMode::UseCache, START + 1, || {
        panic!("uppercase directory cache must be reusable")
    })
    .unwrap();
    assert_eq!(second.origin, CatalogOrigin::Cache);
    assert_eq!(second.catalog, first.catalog);
}

#[test]
fn seven_day_boundary_expires_but_not_a_second_earlier() {
    let root = scratch::TempWorkspace::new("catalog-cache-expiry");
    initial(root.path());
    assert_eq!(
        load(
            root.path(),
            CatalogLoadMode::UseCache,
            START + CATALOG_CACHE_TTL.as_secs() - 1,
            || panic!("not expired")
        )
        .unwrap()
        .origin,
        CatalogOrigin::Cache
    );
    let calls = Cell::new(0);
    let value = load(
        root.path(),
        CatalogLoadMode::UseCache,
        START + CATALOG_CACHE_TTL.as_secs(),
        || {
            calls.set(calls.get() + 1);
            Ok(catalog("Refreshed.zip"))
        },
    )
    .unwrap();
    assert_eq!(calls.get(), 1);
    assert_eq!(value.origin, CatalogOrigin::Network);
}

#[test]
fn future_timestamps_and_pre_epoch_clocks_never_make_a_permanent_cache() {
    let root = scratch::TempWorkspace::new("catalog-cache-clock");
    initial(root.path());
    let value = load(root.path(), CatalogLoadMode::UseCache, START - 1, offline).unwrap();
    assert_eq!(value.origin, CatalogOrigin::StaleCache);
    assert_eq!(value.fetched_at_unix_secs, START);
    let value = load_catalog(
        root.path(),
        CatalogLoadMode::UseCache,
        UNIX_EPOCH - Duration::from_secs(1),
        &CancellationToken::new(),
        || Ok(catalog("Clock repaired.zip")),
    )
    .unwrap();
    assert_eq!(value.origin, CatalogOrigin::Network);
    assert_eq!(value.fetched_at_unix_secs, 0);
}

#[test]
fn cold_expired_offline_and_failed_manual_refresh_keep_last_good_file_and_time() {
    for (mode, now) in [
        (
            CatalogLoadMode::UseCache,
            START + CATALOG_CACHE_TTL.as_secs(),
        ),
        (CatalogLoadMode::Refresh, START + 1),
    ] {
        let root = scratch::TempWorkspace::new("catalog-cache-offline");
        let old = initial(root.path());
        let value = load(root.path(), mode, now, offline).unwrap();
        assert_eq!(value.origin, CatalogOrigin::StaleCache);
        assert_eq!(value.fetched_at_unix_secs, START);
        assert!(value.warning.unwrap().contains("offline fixture"));
        assert_eq!(
            fs::read(root.join(CATALOG_CACHE_RELATIVE_PATH)).unwrap(),
            old
        );
        no_stage(root.path());
    }
}

#[test]
fn offline_refresh_then_online_recovery_preserves_installed_multidisk_identity() {
    use crate::{
        DownloadedArchive, InstallContext, Language, install_project, prepare_install,
        scan_installed,
    };

    let root = scratch::TempWorkspace::new("catalog-cache-offline-recovery");
    let source = CatalogSource::ALL[3];
    let token = CancellationToken::new();
    let entries: Vec<_> = (1..=2)
        .map(|disk| {
            CatalogEntry::from_filename(source, &format!("Adventure (en)(Disk {disk} of 2).dsk"))
                .unwrap()
        })
        .collect();
    let archives: Vec<_> = entries
        .iter()
        .map(|entry| DownloadedArchive {
            filename: entry.filename.clone(),
            source_url: entry.download_url().unwrap(),
            bytes: vec![0; 737280],
        })
        .collect();
    let prepared = prepare_install(
        InstallContext {
            generation: source.machine,
            kind: source.kind,
            title: "Adventure".into(),
            language: Some(Language::English.to_string()),
            variant: None,
        },
        &archives,
        &token,
    )
    .unwrap();
    let installed = install_project(root.path(), &prepared, &token).unwrap();
    let manifest = fs::read(&installed.manifest).unwrap();
    let original = Catalog { entries };
    load(root.path(), CatalogLoadMode::UseCache, START, || {
        Ok(original.clone())
    })
    .unwrap();
    let path = root.join(CATALOG_CACHE_RELATIVE_PATH);
    let old = fs::read(&path).unwrap();
    let expired = START + CATALOG_CACHE_TTL.as_secs();
    let fallback = load(root.path(), CatalogLoadMode::UseCache, expired, offline).unwrap();
    assert_eq!(fallback.catalog, original);
    assert_eq!(fallback.origin, CatalogOrigin::StaleCache);
    assert_eq!(fs::read(&path).unwrap(), old);

    let mut updated = original.clone();
    updated.entries.reverse();
    updated
        .entries
        .push(CatalogEntry::from_filename(source, "Adventure (ja)(Disk 1 of 1).dsk").unwrap());
    let refreshed = load(root.path(), CatalogLoadMode::Refresh, expired + 1, || {
        Ok(updated.clone())
    })
    .unwrap();
    assert_eq!(refreshed.origin, CatalogOrigin::Network);
    assert_eq!(refreshed.warning, None);
    assert_eq!(refreshed.fetched_at_unix_secs, expired + 1);
    assert_ne!(fs::read(&path).unwrap(), old);
    let reopened = load(root.path(), CatalogLoadMode::UseCache, expired + 2, || {
        panic!("a recovered fresh cache must reopen offline without fetching")
    })
    .unwrap();
    assert_eq!(reopened.catalog, updated);
    assert_eq!(reopened.origin, CatalogOrigin::Cache);
    let groups = reopened.catalog.groups("Adventure", None, None);
    let english = groups[0].preferred_release().unwrap();
    assert_eq!(english.language, Language::English);
    assert_eq!(english.entries.len(), 2);
    assert_eq!(
        english
            .entries
            .iter()
            .map(|entry| entry.download_url().unwrap())
            .collect::<Vec<_>>(),
        installed.source_urls
    );
    let scan = scan_installed(root.path()).unwrap();
    assert!(scan.warnings.is_empty());
    assert_eq!(scan.sets.len(), 1);
    assert_eq!(scan.sets[0].source_urls, installed.source_urls);
    assert_eq!(fs::read(&installed.manifest).unwrap(), manifest);
    for path in &installed.paths {
        assert_eq!(fs::read(path).unwrap(), vec![0; 737280]);
    }
    no_stage(root.path());
}

#[test]
fn empty_or_corrupt_files_are_rebuilt_and_empty_fetch_never_replaces_good_data() {
    for broken in [b"".as_slice(), b"{truncated".as_slice()] {
        let root = scratch::TempWorkspace::new("catalog-cache-corrupt");
        initial(root.path());
        fs::write(root.join(CATALOG_CACHE_RELATIVE_PATH), broken).unwrap();
        let calls = Cell::new(0);
        let value = load(root.path(), CatalogLoadMode::UseCache, START + 1, || {
            calls.set(calls.get() + 1);
            Ok(catalog("Rebuilt.zip"))
        })
        .unwrap();
        assert_eq!(calls.get(), 1);
        assert_eq!(value.warning, None);
        assert_eq!(value.origin, CatalogOrigin::Network);
        let rebuilt = fs::read(root.join(CATALOG_CACHE_RELATIVE_PATH)).unwrap();
        let value = load(root.path(), CatalogLoadMode::Refresh, START + 2, || {
            Ok(Catalog::default())
        })
        .unwrap();
        assert_eq!(value.origin, CatalogOrigin::StaleCache);
        assert_eq!(
            fs::read(root.join(CATALOG_CACHE_RELATIVE_PATH)).unwrap(),
            rebuilt
        );
    }
}

#[test]
fn cache_only_records_filenames_sources_and_sizes_and_rebuilds_metadata() {
    let root = scratch::TempWorkspace::new("catalog-cache-metadata");
    let mut forged = catalog("Game (en)(Disk 1 of 2).zip");
    forged.entries[0].title = "Untrusted title".into();
    forged.entries[0].language = crate::Language::Japanese;
    forged.entries[0].variant = "Untrusted variant".into();
    let fetched = load(root.path(), CatalogLoadMode::UseCache, START, || Ok(forged)).unwrap();
    assert_eq!(
        fetched.catalog.entries[0].language,
        crate::Language::English
    );
    let text = fs::read_to_string(root.join(CATALOG_CACHE_RELATIVE_PATH)).unwrap();
    assert!(!text.contains("Untrusted"));
    assert!(!text.contains("https://"));
    assert!(!text.contains("language"));
    assert!(text.contains("msx2-disk"));
    let restored = load(root.path(), CatalogLoadMode::UseCache, START, || {
        panic!("fresh")
    })
    .unwrap();
    assert_eq!(restored.catalog, fetched.catalog);
}

#[test]
fn all_six_sources_and_multidisk_language_preferences_round_trip() {
    let root = scratch::TempWorkspace::new("catalog-cache-six-sources");
    let mut expected = Catalog::default();
    for source in CatalogSource::ALL {
        let filenames = if source.kind == crate::MediaKind::Disk {
            vec![
                "Example (ja)(Disk 1 of 2).zip",
                "Example (ja)(Disk 2 of 2).zip",
                "Example (en)(Disk 2 of 2).zip",
                "Example (en)(Disk 1 of 2).zip",
            ]
        } else {
            vec!["Example (ja).zip", "Example (en).zip"]
        };
        for name in filenames {
            expected
                .entries
                .push(CatalogEntry::from_filename(source, name).unwrap());
        }
    }
    let groups = expected.groups("", None, None);
    assert_eq!(groups.len(), 6);
    assert!(
        groups
            .iter()
            .all(|group| group.preferred_release().unwrap().language == crate::Language::English)
    );
    load(root.path(), CatalogLoadMode::UseCache, START, || {
        Ok(expected.clone())
    })
    .unwrap();
    let cached = load(root.path(), CatalogLoadMode::UseCache, START + 1, || {
        panic!("all sources already cached")
    })
    .unwrap();
    assert_eq!(cached.catalog, expected);
    assert_eq!(cached.catalog.groups("", None, None), groups);
    for source in CatalogSource::ALL {
        assert!(
            cached
                .catalog
                .entries
                .iter()
                .any(|entry| entry.source == source)
        );
    }
}

#[test]
fn malformed_version_sources_duplicates_filename_and_unknown_fields_cannot_be_used_offline() {
    let root = scratch::TempWorkspace::new("catalog-cache-validation");
    let original: serde_json::Value = serde_json::from_slice(&initial(root.path())).unwrap();
    for mutation in 0..8 {
        let mut value = original.clone();
        match mutation {
            0 => value["schema_version"] = 999.into(),
            1 => value["sources"][5] = "msx-rom".into(),
            2 => value["entries"][0]["source"] = "foreign-host".into(),
            3 => value["entries"][0]["filename"] = "../outside.zip".into(),
            4 => value["entries"][0]["filename"] = format!("{}.zip", "x".repeat(1024)).into(),
            5 => value["entries"][0]["source_url"] = "https://example.invalid/file.zip".into(),
            6 => {
                let duplicate = value["entries"][0].clone();
                value["entries"].as_array_mut().unwrap().push(duplicate);
            }
            _ => value["entries"] = serde_json::json!([]),
        }
        let bytes = serde_json::to_vec(&value).unwrap();
        fs::write(root.join(CATALOG_CACHE_RELATIVE_PATH), &bytes).unwrap();
        assert_eq!(
            load(root.path(), CatalogLoadMode::UseCache, START, offline)
                .unwrap_err()
                .kind,
            ErrorKind::Network
        );
        assert_eq!(
            fs::read(root.join(CATALOG_CACHE_RELATIVE_PATH)).unwrap(),
            bytes
        );
    }
}

#[test]
fn entry_array_is_bounded_while_deserializing() {
    let member = r#"{"source":"msx-rom","filename":"Game.zip","estimated_bytes":null}"#;
    let entries = format!(
        "[{}]",
        std::iter::repeat_n(member, MAX_ENTRIES + 1)
            .collect::<Vec<_>>()
            .join(",")
    );
    #[derive(Deserialize)]
    struct Bounded {
        #[serde(deserialize_with = "bounded_entries")]
        _entries: Vec<CachedEntry>,
    }
    let text = format!(r#"{{"_entries":{entries}}}"#);
    assert!(
        serde_json::from_str::<Bounded>(&text)
            .err()
            .unwrap()
            .to_string()
            .contains("entry count")
    );
}

#[test]
fn oversized_file_is_not_read_or_replaced_and_network_result_has_warning() {
    let root = scratch::TempWorkspace::new("catalog-cache-size");
    initial(root.path());
    let file = OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(root.join(CATALOG_CACHE_RELATIVE_PATH))
        .unwrap();
    file.set_len(MAX_CACHE_BYTES as u64 + 1).unwrap();
    let value = load(root.path(), CatalogLoadMode::UseCache, START, || {
        Ok(catalog("Network.zip"))
    })
    .unwrap();
    assert_eq!(value.origin, CatalogOrigin::Network);
    assert!(value.warning.unwrap().contains("could not be cached"));
    assert_eq!(file.metadata().unwrap().len(), MAX_CACHE_BYTES as u64 + 1);
    no_stage(root.path());
}

#[test]
fn occupied_destination_does_not_discard_a_successful_network_catalog() {
    let root = scratch::TempWorkspace::new("catalog-cache-write-error");
    fs::create_dir_all(root.join(CATALOG_CACHE_RELATIVE_PATH)).unwrap();
    let value = load(root.path(), CatalogLoadMode::UseCache, START, || {
        Ok(catalog("Network.zip"))
    })
    .unwrap();
    assert_eq!(value.catalog.entries[0].filename, "Network.zip");
    assert_eq!(value.origin, CatalogOrigin::Network);
    assert!(value.warning.is_some());
    assert!(root.join(CATALOG_CACHE_RELATIVE_PATH).is_dir());
    no_stage(root.path());
}

#[test]
fn cancellation_before_or_after_fetch_does_not_fall_back_or_overwrite() {
    let root = scratch::TempWorkspace::new("catalog-cache-cancel");
    let old = initial(root.path());
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    assert!(
        load_catalog(
            root.path(),
            CatalogLoadMode::UseCache,
            at(START),
            &cancelled,
            || panic!("cancelled first")
        )
        .unwrap_err()
        .is_cancelled()
    );
    let cancelled = CancellationToken::new();
    assert!(
        load_catalog(
            root.path(),
            CatalogLoadMode::Refresh,
            at(START),
            &cancelled,
            || {
                cancelled.cancel();
                Ok(catalog("Cancelled.zip"))
            }
        )
        .unwrap_err()
        .is_cancelled()
    );
    assert!(
        load(root.path(), CatalogLoadMode::Refresh, START, || Err(
            LibraryError::new(ErrorKind::Cancelled, "fetch cancelled")
        ))
        .unwrap_err()
        .is_cancelled()
    );
    assert_eq!(
        fs::read(root.join(CATALOG_CACHE_RELATIVE_PATH)).unwrap(),
        old
    );
    no_stage(root.path());
}

#[test]
fn write_sync_and_precommit_cancel_failures_clean_staging_and_allow_retry() {
    for failure in 0..3 {
        let root = scratch::TempWorkspace::new("catalog-cache-stage-failure");
        let old = initial(root.path());
        let location = CacheLocation::new(root.path()).unwrap();
        let cancelled = CancellationToken::new();
        let result = location.save(b"new complete data", Some(&old), &cancelled, |phase| {
            match (failure, phase) {
                (0, SavePhase::Written) => return Err(path_error("injected write failure")),
                (1, SavePhase::Synchronized) => return Err(path_error("injected sync failure")),
                (2, SavePhase::Synchronized) => cancelled.cancel(),
                _ => {}
            }
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(
            fs::read(root.join(CATALOG_CACHE_RELATIVE_PATH)).unwrap(),
            old
        );
        no_stage(root.path());
        assert_eq!(
            load(root.path(), CatalogLoadMode::Refresh, START + 1, || Ok(
                catalog("Retry.zip")
            ))
            .unwrap()
            .warning,
            None
        );
        no_stage(root.path());
    }
}

#[test]
fn a_concurrent_refresh_is_not_overwritten_by_an_older_fetch() {
    let root = scratch::TempWorkspace::new("catalog-cache-conflict");
    initial(root.path());
    let other = encode(
        &CacheRecord::from_catalog(
            &catalog("Other refresh.zip"),
            START + 10,
            &CancellationToken::new(),
        )
        .unwrap(),
    )
    .unwrap();
    let value = load(root.path(), CatalogLoadMode::Refresh, START + 1, || {
        fs::write(root.join(CATALOG_CACHE_RELATIVE_PATH), &other).unwrap();
        Ok(catalog("Our fetch.zip"))
    })
    .unwrap();
    assert_eq!(value.origin, CatalogOrigin::Network);
    assert!(value.warning.unwrap().contains("changed during refresh"));
    assert_eq!(
        fs::read(root.join(CATALOG_CACHE_RELATIVE_PATH)).unwrap(),
        other
    );
    assert_eq!(
        load(
            root.path(),
            CatalogLoadMode::UseCache,
            START + 11,
            || panic!("concurrent cache is fresh")
        )
        .unwrap()
        .catalog
        .entries[0]
            .filename,
        "Other refresh.zip"
    );
    no_stage(root.path());
}

#[test]
fn a_changed_stage_cannot_be_published_or_removed_as_our_file() {
    let root = scratch::TempWorkspace::new("catalog-cache-stage-identity");
    let old = initial(root.path());
    let location = CacheLocation::new(root.path()).unwrap();
    let foreign = b"foreign replacement retained";
    let mut changed = None;
    let result = location.save(
        b"our cache",
        Some(&old),
        &CancellationToken::new(),
        |phase| {
            if matches!(phase, SavePhase::Synchronized) {
                let path = fs::read_dir(&location.parent)
                    .unwrap()
                    .map(|entry| entry.unwrap().path())
                    .find(|path| {
                        path.file_name()
                            .unwrap()
                            .to_string_lossy()
                            .starts_with(".file-hunter-cache-")
                    })
                    .unwrap();
                fs::write(&path, foreign).unwrap();
                changed = Some(path);
            }
            Ok(())
        },
    );
    assert!(result.unwrap_err().message.contains("stage changed"));
    assert_eq!(
        fs::read(root.join(CATALOG_CACHE_RELATIVE_PATH)).unwrap(),
        old
    );
    let changed = changed.unwrap();
    assert_eq!(fs::read(&changed).unwrap(), foreign);
    fs::remove_file(changed).unwrap();
    no_stage(root.path());
}

#[test]
fn replacing_a_hard_linked_cache_does_not_modify_the_other_file() {
    let root = scratch::TempWorkspace::new("catalog-cache-hardlink");
    let old = initial(root.path());
    let foreign = root.join("preserved-user-data.json");
    fs::hard_link(root.join(CATALOG_CACHE_RELATIVE_PATH), &foreign).unwrap();
    assert_eq!(
        load(root.path(), CatalogLoadMode::Refresh, START + 1, || Ok(
            catalog("Fresh.zip")
        ))
        .unwrap()
        .warning,
        None
    );
    assert_eq!(fs::read(foreign).unwrap(), old);
}

#[test]
fn reference_named_root_is_rejected_before_fetch_or_directory_creation() {
    let root = scratch::TempWorkspace::new("catalog-cache-protected");
    let reference = root.join("sony-msx-hbf1xv-codex");
    fs::create_dir(&reference).unwrap();
    assert!(
        load(&reference, CatalogLoadMode::UseCache, START, || panic!(
            "protected root"
        ))
        .is_err()
    );
    assert_eq!(fs::read_dir(reference).unwrap().count(), 0);
}

fn directory_link(link: &Path, target: &Path) {
    #[cfg(windows)]
    {
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(
            status.status.success(),
            "{}",
            String::from_utf8_lossy(&status.stderr)
        );
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    assert_eq!(
        link.canonicalize().unwrap(),
        target.canonicalize().unwrap(),
        "fixture must be a reachable link to the intended target"
    );
}
fn remove_directory_link(link: &Path) {
    #[cfg(windows)]
    fs::remove_dir(link).unwrap();
    #[cfg(unix)]
    fs::remove_file(link).unwrap();
}

#[test]
fn linked_child_cannot_create_directories_inside_a_protected_subtree() {
    let root = scratch::TempWorkspace::new("catalog-cache-linked-child");
    let reference = root.join("sony-msx-hbf1xv-codex");
    fs::create_dir(&reference).unwrap();
    let link = root.join("local");
    directory_link(&link, &reference);
    let result = load(root.path(), CatalogLoadMode::UseCache, START, || {
        Ok(catalog("Network.zip"))
    });
    remove_directory_link(&link);
    let value = result.unwrap();
    assert_eq!(value.origin, CatalogOrigin::Network);
    assert!(value.warning.unwrap().contains("junction"));
    assert_eq!(fs::read_dir(reference).unwrap().count(), 0);
}

#[test]
fn a_parent_retargeted_during_fetch_preserves_both_old_cache_and_foreign_files() {
    let root = scratch::TempWorkspace::new("catalog-cache-retarget");
    let old = initial(root.path());
    let foreign = root.join("foreign");
    fs::create_dir(&foreign).unwrap();
    let local = root.join("local");
    let retained = root.join("retained-local");
    let value = load(root.path(), CatalogLoadMode::Refresh, START + 1, || {
        fs::rename(&local, &retained).unwrap();
        directory_link(&local, &foreign);
        Ok(catalog("Network.zip"))
    });
    remove_directory_link(&local);
    fs::rename(&retained, &local).unwrap();
    assert!(value.unwrap().warning.is_some());
    assert_eq!(
        fs::read(root.join(CATALOG_CACHE_RELATIVE_PATH)).unwrap(),
        old
    );
    assert_eq!(fs::read_dir(foreign).unwrap().count(), 0);
    no_stage(root.path());
}
