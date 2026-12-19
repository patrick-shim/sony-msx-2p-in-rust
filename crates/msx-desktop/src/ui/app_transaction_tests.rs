//! Dialog transactions against the real worker, plus deterministic receipt and
//! enqueue-rejection cases. Fixtures are guarded OS-temp files; no native UI.
use super::{
    super::dialogs::DialogTransaction,
    tests::{setup, wait_for_worker},
    *,
};
use egui::{Event, Modifiers, RawInput};
use msx_session::{CommandId, CommandResult, SendError};

fn paint_dialogs(ctx: &Context, app: &mut StudioApp, events: Vec<Event>) {
    let _ = ctx.run(
        RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 600.0),
            )),
            events,
            ..Default::default()
        },
        |ctx| {
            app.confirmations(ctx);
            app.disk_queue_dialog(ctx);
            app.route_input(ctx);
        },
    );
}

fn escape(ctx: &Context, app: &mut StudioApp) {
    for pressed in [true, false] {
        paint_dialogs(
            ctx,
            app,
            vec![Event::Key {
                key: Key::Escape,
                physical_key: Some(Key::Escape),
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
    }
}

fn join_stopped_worker(app: &mut StudioApp) {
    let until = Instant::now() + Duration::from_secs(3);
    while !app.session.as_ref().unwrap().is_finished() {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(app.session.as_mut().unwrap().join_finished().unwrap());
}

#[test]
fn queue_failure_keeps_the_exact_draft_and_retry_closes_only_after_successful_ack() {
    let (_scratch, ctx, mut app) = setup();
    let first = app.workspace.join("first.dsk");
    let second = app.workspace.join("second.dsk");
    let bytes = vec![0; 737280];
    std::fs::write(&first, &bytes).unwrap();
    std::fs::write(&second, &bytes).unwrap();
    app.open_disk_queue_editor();
    let draft = vec![second.clone(), first.clone()];
    app.disk_queue_editor = Some(draft.clone());
    std::fs::remove_file(&second).unwrap();

    assert!(app.apply_disk_queue_editor());
    assert!(app.dialog_operation_pending());
    assert_eq!(app.disk_queue_editor.as_ref(), Some(&draft));
    assert!(!app.apply_disk_queue_editor(), "do not submit twice");
    let failed = wait_for_worker(&app, |s| {
        s.command_results.last().is_some_and(|r| r.result.is_err())
    });
    assert!(failed.disk_queue.entries.is_empty());
    app.accept_snapshot(&ctx, failed);
    assert!(!app.dialog_operation_pending());
    assert_eq!(app.disk_queue_editor.as_ref(), Some(&draft));
    assert!(app.disk_queue_transaction.error().is_some());

    // A retry has a distinct receipt even when its draft is unchanged.
    std::fs::write(&second, &bytes).unwrap();
    assert!(app.apply_disk_queue_editor());
    assert_eq!(app.disk_queue_editor.as_ref(), Some(&draft));
    let accepted = wait_for_worker(&app, |s| {
        s.command_results.len() == 2 && s.command_results[1].result.is_ok()
    });
    assert_eq!(accepted.disk_queue.entries.len(), 2);
    assert_eq!(
        accepted.disk_queue.entries[0].path.file_name(),
        second.file_name()
    );
    app.accept_snapshot(&ctx, accepted);
    assert!(app.disk_queue_editor.is_none());
    assert!(!app.dialog_operation_pending());
}

#[test]
fn queue_exact_receipt_wins_over_unrelated_snapshot_changes_and_global_error() {
    let (_scratch, ctx, mut app) = setup();
    app.open_disk_queue_editor();
    let draft = vec![app.workspace.join("kept.dsk")];
    app.disk_queue_editor = Some(draft.clone());
    assert!(app.disk_queue_transaction.submitted(Ok(CommandId(1000))));
    let mut state = (**app.snapshot.as_ref().unwrap()).clone();
    state.revision += 100;
    state.metrics.commands_processed += 100;
    state.error = None;
    state.command_results = vec![CommandResult {
        id: CommandId(1001),
        result: Ok(()),
    }];
    app.accept_snapshot(&ctx, Arc::new(state.clone()));
    assert!(app.dialog_operation_pending());
    assert_eq!(app.disk_queue_editor.as_ref(), Some(&draft));
    state.command_results.push(CommandResult {
        id: CommandId(1000),
        result: Err("A save or candidate validation failed".into()),
    });
    app.accept_snapshot(&ctx, Arc::new(state));
    assert!(!app.dialog_operation_pending());
    assert_eq!(app.disk_queue_editor.as_ref(), Some(&draft));
    assert!(app.disk_queue_transaction.error().is_some());
    assert!(app.notice.is_some());
}

#[test]
fn confirmation_worker_failure_preserves_action_and_rejects_duplicate_submissions() {
    let (_scratch, ctx, mut app) = setup();
    app.confirmation = Some(Confirmation::EjectDisk);
    assert!(app.submit_confirmation(false));
    assert!(matches!(app.confirmation, Some(Confirmation::EjectDisk)));
    assert!(!app.submit_confirmation(true));
    app.cancel_confirmation();
    assert!(
        app.confirmation.is_some(),
        "accepted command is not cancellable"
    );
    // A later untracked command is also a FIFO barrier. It clears the shared
    // error, but must not erase the first operation's exact failed receipt.
    assert!(app.send(Command::SetTrace(true)));
    let failed = wait_for_worker(&app, |s| s.trace_enabled);
    assert_eq!(failed.command_results.len(), 1);
    assert!(failed.command_results[0].result.is_err());
    assert!(failed.error.is_none());
    app.accept_snapshot(&ctx, failed);
    assert!(!app.dialog_operation_pending());
    assert!(matches!(app.confirmation, Some(Confirmation::EjectDisk)));
    assert!(app.confirmation_transaction.error().is_some());
    app.cancel_confirmation();
    assert!(app.confirmation.is_none());
}

#[test]
fn confirmation_closes_for_its_successful_receipt_even_with_an_unrelated_global_error() {
    let (_scratch, ctx, mut app) = setup();
    app.confirmation = Some(Confirmation::PowerOff);
    assert!(app.confirmation_transaction.submitted(Ok(CommandId(20))));
    let mut state = (**app.snapshot.as_ref().unwrap()).clone();
    state.error = Some("A later, unrelated operation failed".into());
    state.command_results = vec![CommandResult {
        id: CommandId(20),
        result: Ok(()),
    }];
    app.accept_snapshot(&ctx, Arc::new(state));
    assert!(app.confirmation.is_none());
    assert!(!app.dialog_operation_pending());
}

#[test]
fn stopped_worker_enqueue_failure_preserves_both_confirmation_and_queue_draft() {
    let (_scratch, _ctx, mut app) = setup();
    assert!(app.send(Command::Shutdown { discard: true }));
    wait_for_worker(&app, |s| s.shutdown_complete);
    join_stopped_worker(&mut app);
    app.confirmation = Some(Confirmation::Reset);
    assert!(!app.submit_confirmation(false));
    assert!(matches!(app.confirmation, Some(Confirmation::Reset)));
    assert!(app.confirmation_transaction.error().is_some());
    app.cancel_confirmation();

    app.open_disk_queue_editor();
    let draft = vec![app.workspace.join("unsent.dsk")];
    app.disk_queue_editor = Some(draft.clone());
    assert!(!app.apply_disk_queue_editor());
    assert_eq!(app.disk_queue_editor.as_ref(), Some(&draft));
    assert!(app.disk_queue_transaction.error().is_some());
    assert!(!app.dialog_operation_pending());
}

#[test]
fn full_queue_rejection_does_not_enter_pending_or_erase_the_retry_error() {
    let mut transaction = DialogTransaction::default();
    assert!(!transaction.submitted(Err(SendError::Full.to_string())));
    assert!(!transaction.pending());
    assert!(transaction.error().is_some());
    assert!(transaction.submitted(Ok(CommandId(1))));
    assert!(transaction.pending());
    assert!(transaction.error().is_none());
    assert!(!transaction.submitted(Ok(CommandId(2))));
}

#[test]
fn terminal_worker_receipt_is_read_from_latest_snapshot_before_declaring_failure() {
    let (_scratch, ctx, mut app) = setup();
    let stale = app.snapshot.as_ref().unwrap().clone();
    let id = app
        .session
        .as_ref()
        .unwrap()
        .send_tracked(Command::Shutdown { discard: true })
        .unwrap();
    app.confirmation = Some(Confirmation::PowerOff);
    assert!(app.confirmation_transaction.submitted(Ok(id)));
    wait_for_worker(&app, |s| s.shutdown_complete);
    join_stopped_worker(&mut app);
    assert!(stale.command_results.is_empty());
    app.accept_snapshot(&ctx, stale);
    assert!(app.confirmation.is_none());
    assert!(!app.dialog_operation_pending());
    assert!(app.confirmation_transaction.error().is_none());
}

#[test]
fn terminal_worker_without_receipt_preserves_draft_but_allows_cancel_and_close() {
    let (_scratch, ctx, mut app) = setup();
    let stale = app.snapshot.as_ref().unwrap().clone();
    app.open_disk_queue_editor();
    let draft = vec![app.workspace.join("kept-after-stop.dsk")];
    app.disk_queue_editor = Some(draft.clone());
    assert!(app.disk_queue_transaction.submitted(Ok(CommandId(9000))));
    assert!(app.send(Command::Shutdown { discard: true }));
    wait_for_worker(&app, |s| s.shutdown_complete);
    join_stopped_worker(&mut app);
    app.accept_snapshot(&ctx, stale);
    assert!(!app.dialog_operation_pending());
    assert_eq!(app.disk_queue_editor.as_ref(), Some(&draft));
    assert!(app.disk_queue_transaction.error().is_some());
    app.cancel_disk_queue_editor();
    assert!(app.disk_queue_editor.is_none());
    app.begin_close();
    assert!(app.closing && app.allow_close);
}

#[test]
fn escape_cancels_idle_dialogs_without_restoring_guest_keyboard_capture() {
    let (_scratch, ctx, mut app) = setup();
    app.prefs.keyboard_capture = true;
    app.confirmation = Some(Confirmation::Reset);
    for _ in 0..3 {
        paint_dialogs(&ctx, &mut app, Vec::new());
    }
    escape(&ctx, &mut app);
    assert!(app.confirmation.is_none());
    assert!(!app.prefs.keyboard_capture);
    app.open_disk_queue_editor();
    for _ in 0..3 {
        paint_dialogs(&ctx, &mut app, Vec::new());
    }
    escape(&ctx, &mut app);
    assert!(app.disk_queue_editor.is_none());
    assert!(!app.prefs.keyboard_capture);
}

#[test]
fn escape_cannot_hide_an_accepted_operation_or_submit_a_second_one() {
    let (_scratch, ctx, mut app) = setup();
    app.open_disk_queue_editor();
    assert!(app.disk_queue_transaction.submitted(Ok(CommandId(999))));
    for _ in 0..3 {
        paint_dialogs(&ctx, &mut app, Vec::new());
    }
    escape(&ctx, &mut app);
    app.cancel_disk_queue_editor();
    assert!(app.disk_queue_editor.is_some());
    assert!(!app.apply_disk_queue_editor());
    assert!(app.dialog_operation_pending());
    // End the synthetic pending state before the fixture's real worker closes.
    app.disk_queue_transaction = DialogTransaction::default();
    app.cancel_disk_queue_editor();
}

#[test]
fn invalid_discard_action_is_rejected_without_panicking_or_losing_the_dialog() {
    let (_scratch, _ctx, mut app) = setup();
    for action in [
        Confirmation::Reset,
        Confirmation::ResetWithControl,
        Confirmation::PowerOff,
    ] {
        app.confirmation = Some(action);
        assert!(!app.submit_confirmation(true));
        assert!(app.confirmation.is_some());
        assert!(!app.dialog_operation_pending());
    }
}
