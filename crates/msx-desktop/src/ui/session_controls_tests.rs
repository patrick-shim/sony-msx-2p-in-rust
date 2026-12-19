use super::*;
use egui::{Context, Pos2, RawInput, Rect};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
mod scratch {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/support/temp_workspace.rs"
    ));
}
use scratch::TempWorkspace;

fn fixture() -> (TempWorkspace, Context, StudioApp) {
    let guard = TempWorkspace::new("session-tools-ui");
    let ctx = Context::default();
    ctx.enable_accesskit();
    crate::backend::fonts::install(&ctx);
    let mut app = StudioApp::with_output(
        &ctx,
        guard.path().to_owned(),
        None,
        Err("Headless".into()),
        false,
    );
    app.snapshot = Some(app.session.as_ref().unwrap().snapshot());
    (guard, ctx, app)
}

#[test]
fn a_failed_tracked_load_retains_slot_releases_input_and_prevents_duplicate_actions() {
    let (_guard, _ctx, mut app) = fixture();
    app.session_tools.slot = 7;
    app.prefs.keyboard_capture = true;
    app.auto_paused = true;
    assert!(app.submit_session_operation(Command::QuickLoad { slot: 7 }, "Quick load"));
    assert!(!app.prefs.keyboard_capture);
    assert!(!app.auto_paused);
    assert!(app.dialog_operation_pending());
    assert!(!app.submit_session_operation(Command::QuickLoad { slot: 2 }, "Quick load"));
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let state = app.session.as_ref().unwrap().snapshot();
        if !state.command_results.is_empty() {
            app.observe_dialog_transactions(&state);
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(!app.session_tools.pending());
    assert!(app.session_tools.transaction.error().is_some());
    assert!(app.notice.is_some());
    assert_eq!(app.session_tools.slot, 7);
    assert!(!app.prefs.keyboard_capture);
}

fn receipt(app: &mut StudioApp, id: u64, result: Result<(), String>) {
    let mut snapshot = (**app.snapshot.as_ref().unwrap()).clone();
    app.session_tools.operation = Some("Quick save");
    assert!(
        app.session_tools
            .transaction
            .submitted(Ok(msx_session::CommandId(id)))
    );
    snapshot.command_results = vec![msx_session::CommandResult {
        id: msx_session::CommandId(id),
        result,
    }];
    snapshot.status = "State saved successfully".into();
    snapshot.last_state_path = Some(app.workspace.join("local/states/slot-0.msxstate"));
    app.observe_dialog_transactions(&snapshot);
    app.snapshot = Some(Arc::new(snapshot));
}

#[test]
fn successful_state_receipts_keep_err_dark_and_state_information_visible() {
    for powered in [false, true] {
        let (_guard, ctx, mut app) = fixture();
        let snapshot = Arc::make_mut(app.snapshot.as_mut().unwrap());
        snapshot.powered = powered;
        snapshot.running = powered;
        app.tools_open = true;
        app.tools_tab = super::super::controls::ToolTab::Session;
        receipt(&mut app, 41, Ok(()));
        assert!(app.notice.is_none());
        let mut output = egui::FullOutput::default();
        for _ in 0..3 {
            output = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 600.0))),
                    ..Default::default()
                },
                |ctx| app.draw(ctx),
            );
        }
        let labels: Vec<_> = output
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .filter_map(|(_, node)| node.value())
            .collect();
        assert!(labels.contains(&"ERR: off"), "{labels:?}");
        assert!(!labels.contains(&"ERR: blinking"));
        assert!(output.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::epaint::Shape::Text(text)
                if text.galley.text().contains("Last state: slot-0.msxstate"))
        }));
        assert_eq!(
            app.snapshot.as_ref().unwrap().status,
            "State saved successfully"
        );
    }
}

#[test]
fn successful_retry_clears_only_its_own_previous_error_notice() {
    let (_guard, _ctx, mut app) = fixture();
    receipt(&mut app, 51, Err("State destination unavailable".into()));
    assert_eq!(
        app.notice.as_deref(),
        Some("Quick save: State destination unavailable")
    );
    assert!(app.session_tools.transaction.error().is_some());
    receipt(&mut app, 52, Ok(()));
    assert!(app.notice.is_none());
    assert!(app.session_tools.transaction.error().is_none());

    receipt(&mut app, 53, Err("Retryable state failure".into()));
    app.notice = Some("Audio output disconnected".into());
    receipt(&mut app, 54, Ok(()));
    assert_eq!(app.notice.as_deref(), Some("Audio output disconnected"));
    assert!(app.session_tools.transaction.error().is_none());
}

#[test]
fn state_and_tape_cards_paint_aligned_bounded_actions_at_minimum_and_high_dpi() {
    for size in [egui::vec2(900.0, 600.0), egui::vec2(3440.0, 1440.0)] {
        for dpi in [1.0, 1.5, 2.0] {
            let (_guard, ctx, mut app) = fixture();
            let mut snapshot = (*app.session.as_ref().unwrap().snapshot()).clone();
            snapshot.powered = true;
            snapshot.running = true;
            snapshot.paused = true;
            snapshot.cassette = Some(msx_session::TapeSnapshot {
                path: Some(app.workspace.join("A long cassette filename.cas")),
                position_cycles: 50,
                duration_cycles: 100,
                motor_on: true,
                recording: false,
                recorded_edges: 24,
                dropped: 0,
            });
            app.snapshot = Some(Arc::new(snapshot));
            app.tools_open = true;
            app.tools_tab = super::super::controls::ToolTab::Session;
            ctx.style_mut(|style| style.animation_time = 0.0);
            let screen = Rect::from_min_size(Pos2::ZERO, size);
            let mut window = Rect::NOTHING;
            let output = (0..3).fold(egui::FullOutput::default(), |_, _| {
                let mut input = RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .native_pixels_per_point = Some(dpi);
                ctx.run(input, |ctx| window = app.tools_window(ctx).unwrap())
            });
            assert!(screen.contains_rect(window));
            let controls: Vec<_> = output
                .platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .filter_map(|(_, node)| {
                    node.bounds()
                        .filter(|_| node.role() == egui::accesskit::Role::Button)
                })
                .collect();
            assert!(controls.len() >= 5);
            for rect in controls {
                // AccessKit bounds are in egui points, independently of native DPI.
                assert!(
                    rect.x0 >= window.left() as f64 - 1.0 && rect.x1 <= window.right() as f64 + 1.0,
                    "action escaped the card/window at {size:?}/{dpi}: {rect:?}"
                );
            }
        }
    }
}

#[test]
fn opening_tools_and_session_operations_never_capture_the_keyboard_implicitly() {
    let (_guard, _ctx, mut app) = fixture();
    app.prefs.keyboard_capture = true;
    app.open_tools(super::super::controls::ToolTab::Session);
    assert!(!app.prefs.keyboard_capture);
    assert_eq!(app.session_tools.cassette_baud, 1200);
    assert_eq!(app.session_tools.slot, 0);
}
