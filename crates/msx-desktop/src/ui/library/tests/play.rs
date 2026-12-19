use super::*;

#[test]
fn library_disk_play_boots_one_acknowledged_queue_and_keeps_the_extracted_files() {
    let (scratch, _ctx, mut app) = setup();
    synthetic_bios(scratch.path());
    app.send(Command::Boot);
    let until = Instant::now() + Duration::from_secs(3);
    while !app.session.as_ref().unwrap().snapshot().running {
        assert!(
            Instant::now() < until,
            "authored machine should boot before playing media"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    app.send(Command::PowerOff);
    while app.session.as_ref().unwrap().snapshot().powered {
        assert!(Instant::now() < until, "power off should be acknowledged");
        std::thread::sleep(Duration::from_millis(1));
    }
    let paths: Vec<_> = ["disk-1.dsk", "disk-2.dsk"]
        .map(|name| scratch.join(name))
        .into();
    for path in &paths {
        fs::write(path, vec![0; 737280]).unwrap();
    }
    let installed = set(scratch.path(), MediaKind::Disk, paths.clone());
    app.library.visible = true;
    app.library.installed.push(installed.clone());
    app.play_library_set(installed);
    assert!(app.library.launch_pending() && app.library.visible);
    let next = receipt(&mut app);
    assert!(
        next.command_results.last().unwrap().result.is_ok(),
        "{:?}",
        next.error
    );
    assert!(next.running && !next.paused);
    assert_eq!(next.disk_queue.active_index, Some(0));
    assert_eq!(next.disk_queue.entries.len(), 2);
    assert!(next.disk.as_ref().unwrap().write_protected);
    app.snapshot = Some(next);
    app.poll_library();
    assert!(!app.library.launch_pending() && !app.library.visible);
    for path in paths {
        assert_eq!(fs::read(path).unwrap(), vec![0; 737280]);
    }
}

#[test]
fn failed_library_load_keeps_installed_files_and_an_actionable_retry_view() {
    let (scratch, _ctx, mut app) = setup();
    let path = scratch.join("disk.dsk");
    fs::write(&path, vec![0; 737280]).unwrap();
    let installed = set(scratch.path(), MediaKind::Disk, vec![path.clone()]);
    app.library.installed.push(installed.clone());
    app.play_library_set(installed);
    let next = receipt(&mut app);
    assert!(
        next.command_results.last().unwrap().result.is_err(),
        "missing BIOS must fail honestly"
    );
    app.snapshot = Some(next);
    app.poll_library();
    assert!(app.library.visible && app.library.error.is_some());
    assert!(!app.library.launch_pending());
    assert_eq!(app.library.installed.len(), 1);
    assert_eq!(fs::read(path).unwrap(), vec![0; 737280]);
}

#[test]
fn play_acknowledgement_ignores_unrelated_errors_and_retains_a_failed_selection() {
    let (_scratch, _ctx, mut app) = setup();
    let mut state = (*app.session.as_ref().unwrap().snapshot()).clone();
    app.library.visible = true;
    app.library.begin_play(Ok(CommandId(42)));
    state.error = Some("unrelated error".into());
    app.library.observe_play(Some(&state), false);
    assert!(app.library.launch_pending());
    state.command_results.push(msx_session::CommandResult {
        id: CommandId(42),
        result: Err("Drive busy; resume and retry".into()),
    });
    app.library.observe_play(Some(&state), false);
    assert!(!app.library.launch_pending() && app.library.visible);
    assert!(app.library.error.as_ref().unwrap().contains("Drive busy"));
}

#[test]
fn cancelling_local_verification_never_schedules_a_guest_load() {
    use msx_media_library::{
        CancellationToken, DownloadedArchive, InstallContext, install_project, prepare_install,
    };
    let (scratch, _ctx, mut app) = setup();
    let source = CatalogSource::new(MachineGeneration::Msx2, MediaKind::Disk);
    let name = "Authored disk (en).dsk";
    let token = CancellationToken::new();
    let prepared = prepare_install(
        InstallContext {
            generation: source.machine,
            kind: source.kind,
            title: "Authored disk".into(),
            language: Some("English".into()),
            variant: None,
        },
        &[DownloadedArchive {
            filename: name.into(),
            source_url: source.download_url(name).unwrap(),
            bytes: vec![0; 737280],
        }],
        &token,
    )
    .unwrap();
    let installed = install_project(scratch.path(), &prepared, &token).unwrap();
    let path = installed.paths[0].clone();
    let before = app
        .session
        .as_ref()
        .unwrap()
        .snapshot()
        .metrics
        .commands_processed;
    app.library.verify_for_play(installed);
    app.library.cancel();
    let deadline = Instant::now() + Duration::from_secs(4);
    while app.library.is_busy() {
        app.poll_library();
        assert!(
            Instant::now() < deadline,
            "cancelled verification must finish"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    let snapshot = app.session.as_ref().unwrap().snapshot();
    assert_eq!(snapshot.metrics.commands_processed, before);
    assert!(!snapshot.running);
    assert_eq!(fs::read(path).unwrap(), vec![0; 737280]);
}
