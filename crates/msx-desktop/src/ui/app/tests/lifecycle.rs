use super::*;

#[test]
fn floppy_preference_follows_the_worker_acknowledgement() {
    let (_scratch, ctx, mut app) = setup();
    assert!(!app.floppy_turbo());
    app.set_floppy_turbo(true);
    assert!(
        !app.prefs.fdd_turbo,
        "pending selection must not be persisted"
    );
    let state = wait_for_worker(&app, |state| state.fdd_mode == FddMode::Turbo);
    app.accept_snapshot(&ctx, state);
    assert!(app.floppy_turbo() && app.prefs.fdd_turbo);
    assert!(app.save_preferences());
    let (_, saved) = PreferencesStore::open(&app.workspace).unwrap();
    assert!(saved.fdd_turbo);
}

#[test]
fn ui_scratch_is_removed_after_unwinding_with_a_live_worker_and_written_settings() {
    let mut directory = None;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let (scratch, _ctx, mut app) = setup();
        directory = Some(scratch.path().to_path_buf());
        let bios = synthetic_bios(&app);
        assert!(app.send(Command::SetPaused(true)));
        assert!(app.select_bios_directory(bios));
        wait_for_worker(&app, |state| state.running && state.paused);
        assert!(app.save_preferences());
        assert!(
            scratch
                .join("local/settings/desktop-preferences.txt")
                .is_file()
        );
        panic!("exercise fixture cleanup during test unwinding");
    }));
    assert!(result.is_err());
    assert!(
        !directory.unwrap().exists(),
        "test workspace survived unwinding"
    );
}

#[test]
fn failed_bios_picker_selection_preserves_the_persisted_startup_directory() {
    let (_scratch, ctx, mut app) = setup();
    let previous = app.prefs.bios_dir.clone();
    assert!(app.save_preferences());
    assert!(app.select_bios_directory(app.workspace.join("missing-bios-folder")));
    assert_eq!(
        app.prefs.bios_dir, previous,
        "a pending choice is not an acknowledged BIOS"
    );
    let failed = wait_for_worker(&app, |state| state.bios_error.is_some());
    app.accept_snapshot(&ctx, failed);
    assert_eq!(app.prefs.bios_dir, previous);
    assert!(app.save_preferences());
    let (_, reopened) = PreferencesStore::open(&app.workspace).unwrap();
    assert_eq!(
        reopened.bios_dir, previous,
        "a rejected folder must not break the next launch"
    );
}

#[test]
fn bios_picker_directory_is_persisted_only_after_a_successful_worker_boot() {
    let (_scratch, ctx, mut app) = setup();
    let previous = app.prefs.bios_dir.clone();
    let selected = synthetic_bios(&app);
    assert!(app.send(Command::SetPaused(true)));
    assert!(app.select_bios_directory(selected.clone()));
    assert_eq!(app.prefs.bios_dir, previous);
    let acknowledged = wait_for_worker(&app, |state| {
        state.running && state.bios_directory == selected
    });
    assert!(acknowledged.bios_error.is_none());
    app.accept_snapshot(&ctx, acknowledged);
    assert_eq!(app.prefs.bios_dir, selected);
    assert!(app.save_preferences());
    let (_, reopened) = PreferencesStore::open(&app.workspace).unwrap();
    assert_eq!(reopened.bios_dir, selected);
}

#[test]
fn close_waits_for_its_shutdown_attempt_instead_of_a_stale_error() {
    let (_scratch, ctx, mut app) = setup();
    let mut state = running(&app);
    state.error = Some("Earlier disk load failed".into());
    state.revision = 500;
    state.shutdown_attempt = 3;
    state.shutdown_error = Some("Previous close failed".into());
    app.closing = true;
    app.close_sent_at = 3;
    app.accept_snapshot(&ctx, Arc::new(state.clone()));
    assert!(!app.close_failed && !app.allow_close);
    state.shutdown_attempt = 4;
    state.shutdown_error = Some("New save conflict".into());
    app.accept_snapshot(&ctx, Arc::new(state));
    assert!(app.close_failed && !app.allow_close);
}

#[test]
fn focus_loss_releases_capture_and_modal_rejects_dropped_media() {
    let (_scratch, ctx, mut app) = setup();
    app.snapshot = Some(Arc::new(running(&app)));
    app.prefs.keyboard_capture = true;
    let _ = ctx.run(
        RawInput {
            focused: false,
            ..Default::default()
        },
        |ctx| app.route_input(ctx),
    );
    assert!(!app.prefs.keyboard_capture);
    app.confirmation = Some(Confirmation::Reset);
    let _ = ctx.run(
        RawInput {
            dropped_files: vec![egui::DroppedFile {
                path: Some(PathBuf::from("must-not-load.dsk")),
                ..Default::default()
            }],
            ..Default::default()
        },
        |ctx| app.route_input(ctx),
    );
    assert!(app.prefs.recents.is_empty());
}

#[test]
fn settings_conflict_does_not_silently_close_after_machine_shutdown() {
    let (_scratch, ctx, mut app) = setup();
    let settings_path = app.store.as_ref().unwrap().path().to_path_buf();
    std::fs::create_dir_all(settings_path.parent().unwrap()).unwrap();
    std::fs::write(&settings_path, b"Another session owns these settings").unwrap();
    let mut state = running(&app);
    state.shutdown_complete = true;
    app.closing = true;
    app.accept_snapshot(&ctx, Arc::new(state));
    assert!(app.settings_error.is_some() && !app.allow_close);
    assert_eq!(
        std::fs::read(&settings_path).unwrap(),
        b"Another session owns these settings"
    );
    std::fs::remove_file(&settings_path).unwrap();
    assert!(app.save_preferences());
    assert!(app.settings_error.is_none());
}

#[test]
fn recovery_clears_stale_worker_error_but_preserves_unrelated_host_notice() {
    let (_scratch, ctx, mut app) = setup();
    let mut state = running(&app);
    state.error = Some("Invalid ROM size".into());
    app.accept_snapshot(&ctx, Arc::new(state.clone()));
    assert_eq!(app.notice.as_deref(), Some("Invalid ROM size"));
    state.error = None;
    app.accept_snapshot(&ctx, Arc::new(state.clone()));
    assert!(app.notice.is_none());
    state.error = Some("Disk save failed".into());
    app.accept_snapshot(&ctx, Arc::new(state.clone()));
    app.notice = Some("Host audio device failed".into());
    state.error = None;
    app.accept_snapshot(&ctx, Arc::new(state));
    assert_eq!(app.notice.as_deref(), Some("Host audio device failed"));
}

#[test]
fn auto_detection_is_default_and_an_uncertain_choice_blocks_other_media() {
    use sony_msx::devices::cartridge::detection::detect_rom;
    let (_scratch, ctx, mut app) = setup();
    assert_eq!(app.mapper, [None; 2]);
    let mut state = running(&app);
    state.pending_cartridge_choice = Some(msx_session::PendingCartridgeChoice {
        slot: 2,
        path: PathBuf::from("uncertain.rom"),
        report: detect_rom(&vec![0xff; 131072]),
    });
    app.accept_snapshot(&ctx, Arc::new(state));
    let output = ctx.run(
        RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1440.0, 920.0),
            )),
            dropped_files: vec![egui::DroppedFile {
                path: Some(PathBuf::from("another.rom")),
                ..Default::default()
            }],
            ..Default::default()
        },
        |ctx| {
            app.draw(ctx);
            app.route_input(ctx);
        },
    );
    assert!(!output.shapes.is_empty());
    assert!(app.prefs.recents.is_empty());
    assert!(
        app.snapshot
            .as_ref()
            .unwrap()
            .pending_cartridge_choice
            .is_some()
    );
}
