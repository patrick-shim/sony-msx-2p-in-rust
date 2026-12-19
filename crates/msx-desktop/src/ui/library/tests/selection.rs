use super::*;

#[test]
fn english_is_the_default_release_and_search_keeps_the_other_versions() {
    let (_scratch, _ctx, mut app) = setup();
    app.library.query = "Example".into();
    app.library.set_review_catalog(catalog());
    let group = &app.library.groups[app.library.selected_group.unwrap()];
    assert_eq!(group.releases.len(), 2);
    assert_eq!(
        group.releases[app.library.selected_release].language,
        Language::English
    );
    app.library.query = "ja".into();
    app.library.rebuild_groups();
    assert_eq!(app.library.groups.len(), 1);
    assert_eq!(
        app.library.groups[0].releases.len(),
        2,
        "search must not remove variants of a matched game"
    );
}

#[test]
fn switching_to_a_multi_rom_install_clears_search_and_its_cached_browse_results() {
    let (scratch, _ctx, mut app) = setup();
    app.library.query = "Example".into();
    app.library.set_review_catalog(catalog());
    assert_eq!(app.library.groups.len(), 1);
    let installed = set(
        scratch.path(),
        MediaKind::Rom,
        vec![scratch.join("first.rom"), scratch.join("second.rom")],
    );
    app.library.play_cached(installed);
    assert!(app.library.query.is_empty());
    assert!(app.library.tab == LibraryTab::Installed);
    assert_eq!(
        app.library.groups.len(),
        2,
        "returning to Browse must show the unfiltered catalog matching the empty search field"
    );
    assert!(
        app.library
            .groups
            .iter()
            .any(|group| group.title == "Another Game")
    );
    assert!(!app.library.jobs.is_busy());
}

#[test]
fn numbered_disk_release_defaults_to_a_complete_japanese_set_when_english_is_incomplete() {
    let (_scratch, _ctx, mut app) = setup();
    let source = CatalogSource::new(MachineGeneration::Msx2, MediaKind::Disk);
    app.library.set_review_catalog(Catalog {
        entries: [
            "Adventure (1988)(Studio)(en)(Disk 1 of 2).zip",
            "Adventure (1988)(Studio)(ja)(Disk 1 of 2).zip",
            "Adventure (1988)(Studio)(ja)(Disk 2 of 2).zip",
        ]
        .map(|name| CatalogEntry::from_filename(source, name).unwrap())
        .into(),
    });
    let group = &app.library.groups[app.library.selected_group.unwrap()];
    let release = &group.releases[app.library.selected_release];
    assert!(release.complete);
    assert_eq!(release.language, Language::Japanese);
    assert_eq!(release.entries.len(), 2);
}

#[test]
fn installed_versions_prefer_english_and_a_matching_source_reuses_the_local_release() {
    let (scratch, _ctx, mut app) = setup();
    app.library.query = "Example".into();
    app.library.set_review_catalog(catalog());
    let group = &app.library.groups[0];
    let release = group.preferred_release().unwrap().clone();
    let mut english = set(
        scratch.path(),
        MediaKind::Rom,
        vec![scratch.join("english.rom")],
    );
    english.directory = scratch.join("english-release");
    english.source_urls = release
        .entries
        .iter()
        .map(|entry| entry.download_url().unwrap())
        .collect();
    let mut japanese = english.clone();
    japanese.language = Some("Japanese".into());
    japanese.directory = scratch.join("japanese-release");
    japanese.source_urls = vec!["https://download.file-hunter.com/Games/MSX2/ROM/other.zip".into()];
    app.library.installed = vec![japanese, english.clone()];
    app.library.sort_installed();
    assert_eq!(
        app.library.installed[0].language.as_deref(),
        Some("English")
    );
    assert_eq!(
        app.library.local_release(&release).unwrap().directory,
        english.directory
    );
    assert!(
        !app.library.jobs.is_busy(),
        "finding a cached release must not start HTTP"
    );
}

#[test]
fn downloaded_status_is_exact_to_variant_generation_kind_and_complete_url_vector() {
    let (scratch, _ctx, mut app) = setup();
    app.library.query = "Example".into();
    app.library.set_review_catalog(catalog());
    let group = &app.library.groups[0];
    let english = group.preferred_release().unwrap().clone();
    let japanese = group
        .releases
        .iter()
        .find(|release| release.language == Language::Japanese)
        .unwrap()
        .clone();
    let local = installed_release(scratch.path(), &japanese);
    app.library.installed = vec![local.clone()];
    app.library.sort_installed();
    assert!(app.library.local_release(&english).is_none());
    assert!(app.library.local_release(&japanese).is_some());
    assert_eq!(app.library.group_downloads, [1]);
    assert_eq!(
        app.library.groups[0].releases[app.library.selected_release].language,
        Language::English
    );
    for mismatch in [0, 1, 2] {
        let mut wrong = local.clone();
        match mismatch {
            0 => wrong.kind = MediaKind::Disk,
            1 => wrong.generation = MachineGeneration::Msx2Plus,
            _ => wrong.source_urls.push(wrong.source_urls[0].clone()),
        }
        app.library.installed = vec![wrong];
        app.library.sort_installed();
        assert!(app.library.local_release(&japanese).is_none());
        assert_eq!(app.library.group_downloads, [0]);
    }
    app.library.query.clear();
    let source = CatalogSource::new(MachineGeneration::Msx2, MediaKind::Disk);
    app.library.set_review_catalog(Catalog {
        entries: (1..=3)
            .map(|disk| {
                CatalogEntry::from_filename(
                    source,
                    &format!("Adventure (en)(Disk {disk} of 3).zip"),
                )
                .unwrap()
            })
            .collect(),
    });
    let release = app.library.groups[0].preferred_release().unwrap().clone();
    let mut incomplete = installed_release(scratch.path(), &release);
    incomplete.source_urls.pop();
    app.library.installed = vec![incomplete];
    app.library.sort_installed();
    assert!(app.library.local_release(&release).is_none());
}
