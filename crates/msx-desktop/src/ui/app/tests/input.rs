use super::*;

#[test]
fn background_execution_releases_input_without_pausing_the_worker() {
    let (_scratch, ctx, mut app) = setup();
    assert!(!app.prefs.pause_on_focus_loss);
    let bios = synthetic_bios(&app);
    assert!(app.select_bios_directory(bios));
    let ready = wait_for_worker(&app, |state| state.running && state.frames >= 1);
    let old_frames = ready.frames;
    app.accept_snapshot(&ctx, ready);
    app.prefs.keyboard_capture = true;
    app.routed_keyboard = true;
    let _ = ctx.run(
        RawInput {
            focused: false,
            ..Default::default()
        },
        |ctx| app.route_input(ctx),
    );
    assert!(!app.prefs.keyboard_capture && !app.routed_keyboard);
    assert!(!app.auto_paused);
    let later = wait_for_worker(&app, |state| state.frames > old_frames);
    assert!(later.running && !later.paused);
    app.prefs.pause_on_focus_loss = true;
    let _ = ctx.run(
        RawInput {
            focused: true,
            ..Default::default()
        },
        |ctx| app.route_input(ctx),
    );
    let _ = ctx.run(
        RawInput {
            focused: false,
            ..Default::default()
        },
        |ctx| app.route_input(ctx),
    );
    let paused = wait_for_worker(&app, |state| state.paused);
    assert!(paused.running && app.auto_paused);
}

#[test]
fn f12_cancels_a_queued_ctrl_boot_before_its_snapshot_is_observed() {
    let (_scratch, ctx, mut app) = setup();
    let bios = synthetic_bios(&app);
    assert!(app.send(Command::SetPaused(true)));
    assert!(app.select_bios_directory(bios.clone()));
    let ready = wait_for_worker(&app, |state| state.running && state.bios_directory == bios);
    app.accept_snapshot(&ctx, ready.clone());
    assert!(!app.snapshot.as_ref().unwrap().boot_control);
    let commands = ready.metrics.commands_processed;
    assert!(app.send(Command::PowerResetWithControl));
    // Do not refresh: the UI still sees boot_control=false while a valid
    // paused restart is queued. Its guest-frame deadline cannot expire.
    let _ = ctx.run(
        RawInput {
            events: vec![Event::Key {
                key: Key::F12,
                physical_key: Some(Key::F12),
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            ..RawInput::default()
        },
        |ctx| app.route_input(ctx),
    );
    let cancelled = wait_for_worker(&app, |state| {
        state.metrics.commands_processed >= commands + 2
    });
    assert!(cancelled.paused && cancelled.running);
    assert_eq!(cancelled.frames, 0);
    assert!(
        !cancelled.boot_control,
        "F12 must cancel even while the UI acknowledgement is stale"
    );
}

#[test]
fn pasted_text_does_not_reassert_control_or_cancel_its_script() {
    let (_scratch, ctx, mut app) = setup();
    app.snapshot = Some(Arc::new(running(&app)));
    app.prefs.keyboard_capture = true;
    app.routed_keyboard = true;
    let _ = ctx.run(
        RawInput {
            modifiers: Modifiers::CTRL,
            events: vec![Event::Paste("PRINT 2+2".into())],
            ..Default::default()
        },
        |ctx| app.route_input(ctx),
    );
    assert!(app.typing_requested);
    assert!(!app.routed_keyboard);
    assert!(
        app.keyboard.release_all().is_empty(),
        "Paste must own a released physical matrix"
    );
    let mut state = running(&app);
    state.typing = true;
    app.accept_snapshot(&ctx, Arc::new(state));
    let commands_before = app.snapshot.as_ref().unwrap().metrics.commands_processed;
    let _ = ctx.run(RawInput::default(), |ctx| app.route_input(ctx));
    assert!(!app.routed_keyboard && !app.typing_requested);
    assert_eq!(
        app.snapshot.as_ref().unwrap().metrics.commands_processed,
        commands_before
    );
}

#[test]
fn release_shortcut_works_while_control_and_shift_are_held() {
    let (_scratch, ctx, mut app) = setup();
    app.snapshot = Some(Arc::new(running(&app)));
    app.prefs.keyboard_capture = true;
    let modifiers = Modifiers {
        ctrl: true,
        shift: true,
        ..Modifiers::NONE
    };
    let _ = ctx.run(
        RawInput {
            modifiers,
            events: vec![Event::Key {
                key: Key::F12,
                physical_key: Some(Key::F12),
                pressed: true,
                repeat: false,
                modifiers,
            }],
            ..Default::default()
        },
        |ctx| app.route_input(ctx),
    );
    assert!(!app.prefs.keyboard_capture);
    assert!(!app.routed_keyboard);
    assert!(app.keyboard.release_all().is_empty());
}

#[test]
fn library_modal_blocks_guest_shortcuts_and_media_drops() {
    let (_scratch, ctx, mut app) = setup();
    app.snapshot = Some(Arc::new(running(&app)));
    app.library.visible = true;
    app.prefs.keyboard_capture = true;
    let _ = ctx.run(
        RawInput {
            focused: true,
            events: vec![Event::Key {
                key: Key::F11,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            dropped_files: vec![egui::DroppedFile {
                path: Some("stay-out.rom".into()),
                ..Default::default()
            }],
            ..Default::default()
        },
        |ctx| app.route_input(ctx),
    );
    assert!(!app.fullscreen && !app.routed_keyboard && app.prefs.recents.is_empty());
}
