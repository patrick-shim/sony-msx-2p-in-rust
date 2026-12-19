use super::*;

#[test]
fn offline_then_online_refresh_keeps_real_downloads_and_the_selected_language() {
    use msx_media_library::{
        CancellationToken, CatalogLoadMode, CatalogOrigin, DownloadedArchive, ErrorKind,
        InstallContext, LibraryError, install_project, load_catalog, prepare_install,
        verify_installed,
    };
    let (scratch, ctx, mut app) = setup();
    let source = CatalogSource::new(MachineGeneration::Msx2, MediaKind::Rom);
    let initial = Catalog {
        entries: ["Example Game (en).rom", "Example Game (ja).rom"]
            .map(|name| CatalogEntry::from_filename(source, name).unwrap())
            .into(),
    };
    let japanese = initial.groups("", None, None)[0]
        .releases
        .iter()
        .find(|release| release.language == Language::Japanese)
        .unwrap()
        .clone();
    let entry = &japanese.entries[0];
    let cancel = CancellationToken::new();
    let prepared = prepare_install(
        InstallContext {
            generation: source.machine,
            kind: source.kind,
            title: "Example Game".into(),
            language: Some(japanese.language.to_string()),
            variant: Some(japanese.label.clone()),
        },
        &[DownloadedArchive {
            filename: entry.filename.clone(),
            source_url: entry.download_url().unwrap(),
            bytes: vec![0x41; 32768],
        }],
        &cancel,
    )
    .unwrap();
    let installed = install_project(scratch.path(), &prepared, &cancel).unwrap();
    let save = scratch.join("local/saves/fmpac.sram");
    let disk = scratch.join("local/disks/writable.dsk");
    for (path, bytes) in [(&save, vec![0x53; 8192]), (&disk, vec![0x44; 737280])] {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    let preserved: Vec<_> = installed
        .paths
        .iter()
        .chain([&installed.manifest, &save, &disk])
        .map(|path| (path.clone(), fs::read(path).unwrap()))
        .collect();
    let now = std::time::SystemTime::now() - Duration::from_secs(180);
    let initial_snapshot = load_catalog(
        scratch.path(),
        CatalogLoadMode::Refresh,
        now,
        &cancel,
        || Ok(initial.clone()),
    )
    .unwrap();
    let initial_updated_at = initial_snapshot.fetched_at_unix_secs;
    app.library.query = "Example".into();
    app.library.open();
    finish_local_jobs(&mut app);
    assert_eq!(
        app.library.catalog_info.as_ref().unwrap().origin,
        CatalogOrigin::Cache
    );
    assert_eq!(
        app.library.catalog_info.as_ref().unwrap().fetched_at,
        initial_updated_at
    );

    let assert_view = |app: &mut StudioApp, language, downloaded: DownloadState| {
        assert_eq!(app.library.installed.len(), 1);
        assert_eq!(app.library.group_downloads, [1]);
        let group = &app.library.groups[app.library.selected_group.unwrap()];
        let selected = &group.releases[app.library.selected_release];
        assert_eq!(selected.language, language);
        assert_eq!(
            app.library.local_release(selected).is_some(),
            downloaded == DownloadState::Downloaded
        );
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400.0, 900.0),
                )),
                ..Default::default()
            },
            |ctx| app.library_window(ctx),
        );
        let tree = output.platform_output.accesskit_update.unwrap();
        assert!(tree.nodes.iter().any(|(_, node)| {
            node.role() == egui::accesskit::Role::Button
                && node.label().is_some_and(|label| {
                    label.contains("Example Game") && label.contains(downloaded.explanation())
                })
        }));
        let action = if downloaded == DownloadState::Downloaded {
            "Play local"
        } else {
            "Download & Play"
        };
        assert!(
            tree.nodes
                .iter()
                .any(|(_, node)| node.role() == egui::accesskit::Role::Button
                    && node.label() == Some(action))
        );
    };
    assert_view(&mut app, Language::English, DownloadState::OtherVersion);
    app.library.selected_release = app.library.groups[0]
        .releases
        .iter()
        .position(|release| release.language == Language::Japanese)
        .unwrap();
    assert_view(&mut app, Language::Japanese, DownloadState::Downloaded);

    let offline = load_catalog(
        scratch.path(),
        CatalogLoadMode::Refresh,
        now + Duration::from_secs(60),
        &cancel,
        || Err(LibraryError::new(ErrorKind::Network, "Offline fixture")),
    )
    .unwrap();
    assert_eq!(offline.origin, CatalogOrigin::StaleCache);
    assert_eq!(offline.fetched_at_unix_secs, initial_updated_at);
    app.library
        .accept_result(Ok(LibraryOutput::Catalog(offline)));
    assert!(app.library.catalog_info.as_ref().unwrap().retained_current);
    assert_view(&mut app, Language::Japanese, DownloadState::Downloaded);

    let mut updated = initial;
    updated.entries.reverse();
    updated
        .entries
        .push(CatalogEntry::from_filename(source, "A new game (en).rom").unwrap());
    updated
        .entries
        .push(CatalogEntry::from_filename(source, "Example Game (en)(v2).rom").unwrap());
    let refreshed = load_catalog(
        scratch.path(),
        CatalogLoadMode::Refresh,
        now + Duration::from_secs(120),
        &cancel,
        || Ok(updated),
    )
    .unwrap();
    let updated_at = refreshed.fetched_at_unix_secs;
    assert!(updated_at > initial_updated_at);
    assert_eq!(refreshed.origin, CatalogOrigin::Network);
    app.library
        .accept_result(Ok(LibraryOutput::Catalog(refreshed)));
    assert_view(&mut app, Language::Japanese, DownloadState::Downloaded);
    app.library.visible = false;
    app.library.open();
    finish_local_jobs(&mut app);
    let info = app.library.catalog_info.as_ref().unwrap();
    assert_eq!(info.origin, CatalogOrigin::Cache);
    assert_eq!(info.fetched_at, updated_at);
    assert_view(&mut app, Language::Japanese, DownloadState::Downloaded);
    app.library.selected_release = app.library.groups[0]
        .releases
        .iter()
        .position(|release| release.language == Language::English)
        .unwrap();
    assert_view(&mut app, Language::English, DownloadState::OtherVersion);
    verify_installed(scratch.path(), &installed, &cancel).unwrap();
    for (path, bytes) in preserved {
        assert_eq!(
            fs::read(&path).unwrap(),
            bytes,
            "Changed {}",
            path.display()
        );
    }
}
