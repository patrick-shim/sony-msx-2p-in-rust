//! Real worker-backed disk queue and host-shortcut regressions. All files are
//! synthetic and owned by scoped OS-temp fixtures; no native window/input.
use super::{
    tests::{TempWorkspace, setup, synthetic_bios, wait_for_worker},
    *,
};
use egui::{Event, Modifiers, RawInput};

#[test]
fn disk_queue_actions_paint_complete_labels_at_minimum_size_and_supported_scales() {
    for scale in [1.0, 1.5, 2.0] {
        let (_scratch, ctx, mut app) = setup();
        ctx.set_pixels_per_point(scale);
        app.open_disk_queue_editor();
        app.disk_queue_editor = Some(vec!["disk-one.dsk".into(), "disk-two.dsk".into()]);
        let output = (0..4).fold(egui::FullOutput::default(), |_, frame| {
            ctx.run(
                RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900.0, 600.0),
                    )),
                    time: Some(f64::from(frame) * 0.25),
                    ..Default::default()
                },
                |ctx| app.disk_queue_dialog(ctx),
            )
        });
        for label in [
            "Up",
            "Down",
            "Remove",
            "Apply order",
            "Cancel",
            "Clear queue",
        ] {
            let texts: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::epaint::Shape::Text(text) if text.galley.text() == label => Some(text),
                    _ => None,
                })
                .collect();
            assert!(
                !texts.is_empty(),
                "{label} must be painted at scale {scale}"
            );
            for text in texts {
                let painted: String = text
                    .galley
                    .rows
                    .iter()
                    .flat_map(|row| row.glyphs.iter().map(|glyph| glyph.chr))
                    .collect();
                assert!(
                    !text.galley.elided,
                    "{label} truncated at scale {scale}: {painted}"
                );
                assert_eq!(painted, label);
            }
        }
    }
}

#[test]
fn disk_shortcut_swaps_only_on_ack_and_holds_host_control_out_of_the_msx() {
    let (_scratch, ctx, mut app, paths) = queued_disks();
    app.prefs.keyboard_capture = true;
    Arc::make_mut(app.snapshot.as_mut().unwrap()).paused = false;
    app.keyboard.handle_event(&Event::Key {
        key: Key::A,
        physical_key: Some(Key::A),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::CTRL,
    });
    let before = app.snapshot.as_ref().unwrap().cycles;
    route_cycle(&ctx, &mut app, Key::PageDown, false);
    assert_eq!(
        app.snapshot.as_ref().unwrap().disk_queue.active_index,
        Some(0),
        "the UI must retain its acknowledged position until refreshed"
    );
    assert!(app.disk_shortcut_held && !app.routed_keyboard);
    assert!(
        app.keyboard.release_all().is_empty(),
        "the shortcut released existing guest switches"
    );
    let _ = ctx.run(
        RawInput {
            modifiers: Modifiers::CTRL,
            ..Default::default()
        },
        |ctx| app.route_input(ctx),
    );
    assert!(
        !app.routed_keyboard,
        "held host Ctrl must not be reasserted after the swap"
    );
    let next = wait_for_worker(&app, |state| state.disk_queue.active_index == Some(1));
    assert_eq!(
        next.cycles, before,
        "disk cycling must not run or reset the paused machine"
    );
    assert_eq!(
        next.disk.as_ref().unwrap().path.file_name(),
        paths[1].file_name()
    );
    app.accept_snapshot(&ctx, next);
    assert!(super::super::disk_queue::caption(app.snapshot.as_deref()).starts_with("[2/3]"));
    route_cycle(&ctx, &mut app, Key::PageUp, false);
    let previous = wait_for_worker(&app, |state| state.disk_queue.active_index == Some(0));
    app.accept_snapshot(&ctx, previous);
    route_cycle(&ctx, &mut app, Key::PageUp, false);
    let wrapped = wait_for_worker(&app, |state| state.disk_queue.active_index == Some(2));
    app.accept_snapshot(&ctx, wrapped);
    assert!(super::super::disk_queue::caption(app.snapshot.as_deref()).starts_with("[3/3]"));
    let _ = ctx.run(RawInput::default(), |ctx| app.route_input(ctx));
    assert!(!app.disk_shortcut_held);
}

#[test]
fn disk_cycle_failure_retains_the_acknowledged_label_and_shows_the_worker_error() {
    let (_scratch, ctx, mut app, paths) = queued_disks();
    std::fs::remove_file(&paths[1]).unwrap();
    route_cycle(&ctx, &mut app, Key::PageDown, false);
    let failed = wait_for_worker(&app, |state| state.error.is_some());
    assert_eq!(failed.disk_queue.active_index, Some(0));
    app.accept_snapshot(&ctx, failed);
    assert!(app.notice.is_some());
    assert!(super::super::disk_queue::caption(app.snapshot.as_deref()).starts_with("[1/3]"));
}

#[test]
fn disk_shortcuts_ignore_repeats_modals_and_host_text_fields() {
    let (_scratch, ctx, mut app, _) = queued_disks();
    let baseline = app.snapshot.as_ref().unwrap().metrics.commands_processed;
    // Establish the initial host press while a modal blocks shortcuts.
    // egui derives repeat from its held-key state, rather than trusting a
    // standalone synthetic event's repeat flag.
    app.confirmation = Some(Confirmation::EjectDisk);
    let _ = ctx.run(cycle_input(Key::PageDown, false), |ctx| {
        app.route_input(ctx)
    });
    app.confirmation = None;
    route_cycle(&ctx, &mut app, Key::PageDown, true);
    assert_eq!(
        app.session
            .as_ref()
            .unwrap()
            .snapshot()
            .metrics
            .commands_processed,
        baseline
    );
    app.disk_shortcut_held = false;
    app.confirmation = Some(Confirmation::EjectDisk);
    route_cycle(&ctx, &mut app, Key::PageDown, false);
    assert!(!app.disk_shortcut_held);
    app.confirmation = None;
    app.open_disk_queue_editor();
    route_cycle(&ctx, &mut app, Key::PageUp, false);
    assert!(!app.disk_shortcut_held);
    app.disk_queue_editor = None;
    let mut host_text = String::new();
    let _ = ctx.run(cycle_input(Key::PageDown, false), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.text_edit_singleline(&mut host_text).request_focus();
        });
        app.route_input(ctx);
    });
    assert!(!app.disk_shortcut_held);
    let current = app.session.as_ref().unwrap().snapshot();
    assert_eq!(current.disk_queue.active_index, Some(0));
    assert_eq!(current.metrics.commands_processed, baseline);
}

fn queued_disks() -> (TempWorkspace, Context, StudioApp, [PathBuf; 3]) {
    let (scratch, ctx, mut app) = setup();
    let bios = synthetic_bios(&app);
    assert!(app.send(Command::SetPaused(true)));
    assert!(app.select_bios_directory(bios));
    wait_for_worker(&app, |state| state.running && state.paused);
    let paths = std::array::from_fn(|index| scratch.join(format!("queue-{index}.dsk")));
    for path in &paths {
        std::fs::write(path, vec![0; 737280]).unwrap();
    }
    assert!(app.replace_disk_queue(paths.to_vec()));
    let ready = wait_for_worker(&app, |state| {
        state.disk_queue.entries.len() == 3 && state.disk_queue.active_index == Some(0)
    });
    app.accept_snapshot(&ctx, ready);
    (scratch, ctx, app, paths)
}

#[test]
fn queue_editor_reorders_a_draft_then_applies_without_changing_the_mounted_disk() {
    let (_scratch, ctx, mut app, _) = queued_disks();
    ctx.enable_accesskit();
    let mounted = app
        .snapshot
        .as_ref()
        .unwrap()
        .disk
        .as_ref()
        .unwrap()
        .path
        .clone();
    app.open_disk_queue_editor();
    let output = (0..3).fold(egui::FullOutput::default(), |_, _| {
        paint_editor(&ctx, &mut app, Vec::new())
    });
    let down = button_centers(&output, "Down")[0];
    click_editor(&ctx, &mut app, down);
    assert_eq!(app.disk_queue_editor.as_ref().unwrap()[1], mounted);
    assert_eq!(
        app.snapshot.as_ref().unwrap().disk_queue.active_index,
        Some(0)
    );
    let output = (0..3).fold(egui::FullOutput::default(), |_, _| {
        paint_editor(&ctx, &mut app, Vec::new())
    });
    let apply = button_centers(&output, "Apply order")[0];
    let receipt_before_apply = app
        .session
        .as_ref()
        .unwrap()
        .snapshot()
        .command_results
        .last()
        .map(|receipt| receipt.id);
    click_editor(&ctx, &mut app, apply);
    assert!(app.disk_queue_editor.is_some());
    assert!(app.dialog_operation_pending());
    assert_eq!(
        app.snapshot.as_ref().unwrap().disk_queue.active_index,
        Some(0),
        "editing a draft is not a worker acknowledgement"
    );
    // The worker publishes the changed queue before publishing its tracked
    // receipt. This fixture submits only this one tracked action: wait for its
    // new receipt as well as the resulting order, just as the dialog does.
    let accepted = wait_for_worker(&app, |state| {
        state.disk_queue.active_index == Some(1)
            && state
                .command_results
                .last()
                .is_some_and(|receipt| Some(receipt.id) != receipt_before_apply)
    });
    assert!(
        accepted.command_results.last().unwrap().result.is_ok(),
        "queue edit must be acknowledged successfully"
    );
    assert_eq!(accepted.disk.as_ref().unwrap().path, mounted);
    assert_eq!(accepted.cycles, 0);
    app.accept_snapshot(&ctx, accepted);
    assert!(app.disk_queue_editor.is_none());
    assert!(!app.dialog_operation_pending());
    assert!(super::super::disk_queue::caption(app.snapshot.as_deref()).starts_with("[2/3]"));
}

fn paint_editor(ctx: &Context, app: &mut StudioApp, events: Vec<Event>) -> egui::FullOutput {
    ctx.run(
        RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 600.0),
            )),
            events,
            ..Default::default()
        },
        |ctx| app.draw(ctx),
    )
}

fn button_centers(output: &egui::FullOutput, label: &str) -> Vec<egui::Pos2> {
    let mut positions: Vec<_> = output
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .filter_map(|(_, node)| {
            (node.role() == egui::accesskit::Role::Button && node.label() == Some(label))
                .then(|| node.bounds())
                .flatten()
        })
        .map(|rect| {
            egui::pos2(
                ((rect.x0 + rect.x1) / 2.0) as f32,
                ((rect.y0 + rect.y1) / 2.0) as f32,
            )
        })
        .collect();
    positions.sort_by(|a, b| a.y.total_cmp(&b.y));
    positions
}

fn click_editor(ctx: &Context, app: &mut StudioApp, position: egui::Pos2) {
    for pressed in [true, false] {
        paint_editor(
            ctx,
            app,
            vec![
                Event::PointerMoved(position),
                Event::PointerButton {
                    pos: position,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
    }
}

fn cycle_input(key: Key, repeat: bool) -> RawInput {
    RawInput {
        modifiers: Modifiers::CTRL,
        events: vec![Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat,
            modifiers: Modifiers::CTRL,
        }],
        ..Default::default()
    }
}

fn route_cycle(ctx: &Context, app: &mut StudioApp, key: Key, repeat: bool) {
    let _ = ctx.run(cycle_input(key, repeat), |ctx| app.route_input(ctx));
    let mut released = cycle_input(key, false);
    if let Event::Key { pressed, .. } = &mut released.events[0] {
        *pressed = false;
    }
    let _ = ctx.run(released, |ctx| app.route_input(ctx));
}
