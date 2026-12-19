use super::*;

#[test]
fn cache_refresh_preserves_an_explicit_language_selection_and_failure_keeps_the_list() {
    use msx_media_library::{CatalogOrigin, CatalogSnapshot, ErrorKind, LibraryError};
    let (_scratch, _ctx, mut app) = setup();
    app.library.query = "Example".into();
    app.library.set_review_catalog(catalog());
    let japanese = app.library.groups[0]
        .releases
        .iter()
        .position(|release| release.language == Language::Japanese)
        .unwrap();
    app.library.selected_release = japanese;
    app.library.catalog_info.as_mut().unwrap().fetched_at = 50;
    app.library
        .accept_result(Ok(LibraryOutput::Catalog(CatalogSnapshot {
            catalog: catalog(),
            fetched_at_unix_secs: 100,
            origin: CatalogOrigin::Cache,
            warning: None,
        })));
    assert_eq!(
        app.library.groups[0].releases[app.library.selected_release].language,
        Language::Japanese
    );
    assert_eq!(app.library.catalog_info.as_ref().unwrap().fetched_at, 100);
    let retained = Arc::clone(app.library.catalog.as_ref().unwrap());
    app.library
        .accept_result(Ok(LibraryOutput::Catalog(CatalogSnapshot {
            catalog: Catalog {
                entries: Vec::new(),
            },
            fetched_at_unix_secs: 50,
            origin: CatalogOrigin::StaleCache,
            warning: Some("Offline: saved listing is older".into()),
        })));
    assert!(Arc::ptr_eq(
        &retained,
        app.library.catalog.as_ref().unwrap()
    ));
    assert_eq!(app.library.catalog_info.as_ref().unwrap().fetched_at, 100);
    assert!(app.library.catalog_info.as_ref().unwrap().retained_current);
    assert_eq!(
        app.library.groups[0].releases[app.library.selected_release].language,
        Language::Japanese
    );
    app.library.accept_result(Err(LibraryError::new(
        ErrorKind::Network,
        "Offline refresh fixture",
    )));
    assert!(Arc::ptr_eq(
        &retained,
        app.library.catalog.as_ref().unwrap()
    ));
    assert_eq!(app.library.groups.len(), 1);
    assert_eq!(app.library.selected_release, japanese);
    assert!(
        app.library
            .error
            .as_deref()
            .unwrap()
            .contains("Offline refresh fixture")
    );
    assert!(!app.library.scan_then_catalog && !app.library.jobs.is_busy());
}

#[test]
fn cold_start_accepts_a_saved_catalog_when_the_network_is_unavailable() {
    let (_scratch, _ctx, mut app) = setup();
    app.library.accept_result(Ok(LibraryOutput::Catalog(
        msx_media_library::CatalogSnapshot {
            catalog: catalog(),
            fetched_at_unix_secs: 100,
            origin: msx_media_library::CatalogOrigin::StaleCache,
            warning: Some("Offline cached fixture".into()),
        },
    )));
    assert_eq!(app.library.groups.len(), 2);
    assert_eq!(app.library.catalog_info.as_ref().unwrap().fetched_at, 100);
    assert!(!app.library.catalog_info.as_ref().unwrap().retained_current);
}

#[test]
fn older_disk_cache_cannot_replace_a_newer_uncached_network_catalog_but_network_can_move_back_in_time()
 {
    use msx_media_library::{CatalogOrigin, CatalogSnapshot};
    let (_scratch, _ctx, mut app) = setup();
    app.library
        .accept_result(Ok(LibraryOutput::Catalog(CatalogSnapshot {
            catalog: catalog(),
            fetched_at_unix_secs: 200,
            origin: CatalogOrigin::Network,
            warning: Some("The catalog loaded but could not be cached".into()),
        })));
    let group = app
        .library
        .groups
        .iter()
        .position(|group| group.title == "Example Game")
        .unwrap();
    app.library.selected_group = Some(group);
    app.library.selected_release = app.library.groups[group]
        .releases
        .iter()
        .position(|release| release.language == Language::Japanese)
        .unwrap();
    let retained = Arc::clone(app.library.catalog.as_ref().unwrap());
    app.library
        .accept_result(Ok(LibraryOutput::Catalog(CatalogSnapshot {
            catalog: Catalog {
                entries: Vec::new(),
            },
            fetched_at_unix_secs: 100,
            origin: CatalogOrigin::Cache,
            warning: None,
        })));
    assert!(Arc::ptr_eq(
        &retained,
        app.library.catalog.as_ref().unwrap()
    ));
    let info = app.library.catalog_info.as_ref().unwrap();
    assert_eq!(info.origin, CatalogOrigin::Network);
    assert_eq!(info.fetched_at, 200);
    assert!(
        info.warning
            .as_deref()
            .unwrap()
            .contains("could not be cached")
    );
    assert_eq!(
        app.library.groups[app.library.selected_group.unwrap()].releases
            [app.library.selected_release]
            .language,
        Language::Japanese
    );
    app.library
        .accept_result(Ok(LibraryOutput::Catalog(CatalogSnapshot {
            catalog: Catalog {
                entries: Vec::new(),
            },
            fetched_at_unix_secs: 50,
            origin: CatalogOrigin::Network,
            warning: None,
        })));
    assert!(app.library.groups.is_empty());
    assert_eq!(app.library.catalog_info.as_ref().unwrap().fetched_at, 50);
}

#[test]
fn every_browse_open_checks_saved_fresh_catalog_even_when_memory_list_already_exists() {
    use msx_media_library::{CancellationToken, CatalogLoadMode, CatalogOrigin, load_catalog};
    let (scratch, _ctx, mut app) = setup();
    let now = std::time::SystemTime::now();
    let save = |value: Catalog, fetched_at| {
        load_catalog(
            scratch.path(),
            CatalogLoadMode::Refresh,
            fetched_at,
            &CancellationToken::new(),
            || Ok(value),
        )
        .unwrap()
    };
    let first = save(catalog(), now - Duration::from_secs(120));
    app.library.set_review_catalog(Catalog {
        entries: Vec::new(),
    });
    // The in-memory list must precede the saved list. The helper's real-time
    // timestamp could otherwise cross a second after save(), making the
    // production guard correctly retain a newer empty in-memory fixture.
    app.library.catalog_info.as_mut().unwrap().fetched_at = first.fetched_at_unix_secs - 60;
    for expected in ["Example Game", "New saved catalog"] {
        let expected_at = if expected == "New saved catalog" {
            let source = CatalogSource::new(MachineGeneration::Msx, MediaKind::Rom);
            save(
                Catalog {
                    entries: vec![
                        CatalogEntry::from_filename(source, "New saved catalog (en).zip").unwrap(),
                    ],
                },
                now - Duration::from_secs(60),
            )
            .fetched_at_unix_secs
        } else {
            first.fetched_at_unix_secs
        };
        assert!(app.library.catalog_info.as_ref().unwrap().fetched_at < expected_at);
        app.library.visible = false;
        app.library.open();
        assert!(app.library.scan_then_catalog);
        assert_eq!(app.library.jobs.kind(), Some(JobKind::Scan));
        finish_local_jobs(&mut app);
        assert_eq!(
            app.library.catalog_info.as_ref().unwrap().origin,
            CatalogOrigin::Cache
        );
        assert_eq!(
            app.library.catalog_info.as_ref().unwrap().fetched_at,
            expected_at
        );
        assert!(
            app.library
                .groups
                .iter()
                .any(|group| group.title == expected)
        );
        assert!(!app.library.scan_then_catalog);
        if expected == "Example Game" {
            let group = app
                .library
                .groups
                .iter()
                .position(|group| group.title == expected)
                .unwrap();
            app.library.selected_group = Some(group);
            app.library.selected_release = app.library.groups[group]
                .releases
                .iter()
                .position(|release| release.language == Language::Japanese)
                .unwrap();
            app.library.open();
            finish_local_jobs(&mut app);
            let group = &app.library.groups[app.library.selected_group.unwrap()];
            assert_eq!(
                group.releases[app.library.selected_release].language,
                Language::Japanese,
                "fresh-cache reopen keeps the explicitly selected version"
            );
        }
    }
}

#[test]
fn downloaded_open_and_cancellation_never_defer_a_missing_catalog_request() {
    let (_scratch, _ctx, mut app) = setup();
    app.library.tab = LibraryTab::Installed;
    app.library.scan_then_catalog = true;
    app.library.open();
    assert!(!app.library.scan_then_catalog);
    assert_eq!(app.library.jobs.kind(), Some(JobKind::Scan));
    finish_local_jobs(&mut app);
    assert!(app.library.catalog.is_none() && app.library.catalog_info.is_none());
    app.library.tab = LibraryTab::Browse;
    app.library.open();
    assert!(app.library.scan_then_catalog);
    app.library.cancel();
    finish_local_jobs(&mut app);
    for _ in 0..5 {
        app.poll_library();
    }
    assert!(app.library.catalog.is_none());
    assert!(!app.library.scan_then_catalog && !app.library.jobs.is_busy());
}
