//! User-facing media batches, input ownership and pending-close regressions.
use super::{
    tests::{TempWorkspace, setup, synthetic_bios, wait_for_worker},
    *,
};
use egui::{DroppedFile, Event, RawInput};

fn machine(paused: bool) -> (TempWorkspace, Context, StudioApp) {
    let (scratch, ctx, mut app) = setup();
    app.send(Command::SetPaused(paused));
    let bios = synthetic_bios(&app);
    assert!(app.select_bios_directory(bios));
    let next = wait_for_worker(&app, |s| s.running && s.paused == paused);
    app.accept_snapshot(&ctx, next);
    (scratch, ctx, app)
}

fn dropped(paths: &[PathBuf]) -> Vec<DroppedFile> {
    paths
        .iter()
        .map(|path| DroppedFile {
            path: Some(path.clone()),
            ..Default::default()
        })
        .collect()
}

#[test]
fn dropping_multiple_disks_builds_one_ordered_queue_without_restarting() {
    let (_scratch, ctx, mut app) = machine(true);
    let paths: Vec<_> = ["c.DSK", "a.dsk", "b.dsk"]
        .iter()
        .map(|name| app.workspace.join(name))
        .collect();
    for path in &paths {
        std::fs::write(path, vec![0; 737280]).unwrap();
    }
    let before = app.snapshot.as_ref().unwrap().clone();
    app.prefs.keyboard_capture = true;
    let _ = ctx.run(
        RawInput {
            focused: true,
            dropped_files: dropped(&paths),
            ..Default::default()
        },
        |ctx| app.route_input(ctx),
    );
    assert!(!app.prefs.keyboard_capture);
    let next = wait_for_worker(&app, |s| s.disk_queue.entries.len() == 3);
    assert_eq!(next.cycles, before.cycles);
    assert_eq!(next.frames, before.frames);
    assert!(next.running && next.paused);
    assert_eq!(next.disk_queue.active_index, Some(0));
    for (entry, path) in next.disk_queue.entries.iter().zip(&paths) {
        assert_eq!(entry.path.file_name(), path.file_name());
        assert!(!entry.writable);
        assert_eq!(std::fs::read(path).unwrap(), vec![0; 737280]);
    }
    assert_eq!(
        next.disk.as_ref().unwrap().path.file_name(),
        paths[0].file_name()
    );
}

#[test]
fn a_mixed_or_unsupported_drop_never_partially_changes_the_running_media() {
    let (_scratch, ctx, mut app) = machine(true);
    let disk = app.workspace.join("kept.dsk");
    std::fs::write(&disk, vec![0; 737280]).unwrap();
    app.open_disk(disk.clone());
    let mounted = wait_for_worker(&app, |s| s.disk.is_some());
    app.accept_snapshot(&ctx, mounted.clone());
    let baseline = mounted.metrics.commands_processed;
    for paths in [
        vec![disk.clone(), app.workspace.join("not-a-disk.txt")],
        vec![disk.clone(), app.workspace.join("also-a-cartridge.rom")],
    ] {
        let _ = ctx.run(
            RawInput {
                focused: true,
                dropped_files: dropped(&paths),
                ..Default::default()
            },
            |ctx| app.route_input(ctx),
        );
        assert!(app.notice.is_some());
        let unchanged = app.session.as_ref().unwrap().snapshot();
        assert_eq!(unchanged.metrics.commands_processed, baseline);
        assert_eq!(
            unchanged.disk.as_ref().unwrap().path,
            mounted.disk.as_ref().unwrap().path
        );
        assert!(unchanged.disk_queue.entries.is_empty());
        assert_eq!(unchanged.cycles, mounted.cycles);
    }
}

#[test]
fn host_text_and_paste_typing_release_a_held_physical_gamepad() {
    let (_scratch, ctx, mut app) = machine(false);
    let held = JoystickState {
        left: true,
        trigger_a: true,
        ..Default::default()
    };
    app.gamepads
        .set_test_states([held, JoystickState::default()]);
    app.prefs.keyboard_capture = true;
    let _ = ctx.run(RawInput::default(), |ctx| app.route_input(ctx));
    assert_eq!(app.sent_pads[0], held);

    let mut text = String::new();
    let _ = ctx.run(RawInput::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.text_edit_singleline(&mut text).request_focus();
        });
        app.route_input(ctx);
    });
    assert!(ctx.wants_keyboard_input());
    assert_eq!(app.sent_pads, [JoystickState::default(); 2]);
    ctx.memory_mut(|memory| {
        if let Some(id) = memory.focused() {
            memory.surrender_focus(id);
        }
    });
    let _ = ctx.run(RawInput::default(), |ctx| app.route_input(ctx));
    assert_eq!(app.sent_pads[0], held);
    let _ = ctx.run(
        RawInput {
            events: vec![Event::Paste("PRINT 1".into())],
            ..Default::default()
        },
        |ctx| app.route_input(ctx),
    );
    assert!(app.typing_requested);
    assert_eq!(
        app.sent_pads,
        [JoystickState::default(); 2],
        "paste owns input immediately"
    );
}

#[test]
fn closing_during_an_accepted_dialog_action_keeps_the_dialog_until_acknowledged() {
    let (_scratch, ctx, mut app) = setup();
    let disk = app.workspace.join("queued.dsk");
    std::fs::write(&disk, vec![0; 737280]).unwrap();
    app.open_disk_queue_editor();
    app.disk_queue_editor = Some(vec![disk]);
    assert!(app.apply_disk_queue_editor());
    assert!(app.dialog_operation_pending());
    app.begin_close();
    assert!(!app.closing && !app.allow_close);
    assert!(app.disk_queue_editor.is_some());
    assert!(app.notice.as_ref().unwrap().contains("finish"));
    let accepted = wait_for_worker(&app, |s| !s.command_results.is_empty());
    assert_eq!(accepted.shutdown_attempt, 0);
    app.accept_snapshot(&ctx, accepted);
    assert!(!app.dialog_operation_pending());
    app.begin_close();
    let closed = wait_for_worker(&app, |s| s.shutdown_complete);
    app.accept_snapshot(&ctx, closed);
    assert!(app.allow_close);
}
