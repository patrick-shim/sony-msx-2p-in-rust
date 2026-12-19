//! Mapper-choice drafts and exact receipts; authored OS-temp fixtures only.
use super::*;
use msx_session::{CommandId, CommandResult, PendingCartridgeChoice};
use sony_msx::devices::cartridge::detection::detect_rom;
use std::{
    fs,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

mod scratch {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/support/temp_workspace.rs"
    ));
}

fn setup() -> (scratch::TempWorkspace, Context, StudioApp) {
    let scratch = scratch::TempWorkspace::new("rom-choice-ui");
    let ctx = Context::default();
    ctx.enable_accesskit();
    crate::backend::fonts::install(&ctx);
    let app = StudioApp::with_output(
        &ctx,
        scratch.path().to_owned(),
        None,
        Err("Test audio disabled".into()),
        false,
    );
    ctx.style_mut(|style| style.animation_time = 0.0);
    (scratch, ctx, app)
}

fn choice_state(app: &StudioApp) -> Snapshot {
    let mut state = (*app.session.as_ref().unwrap().snapshot()).clone();
    let report = detect_rom(&vec![0xff; 131072]);
    assert!(report.suggested.is_none());
    assert_eq!(report.candidates[0], MapperKind::Generic8k);
    state.pending_cartridge_choice = Some(PendingCartridgeChoice {
        slot: 1,
        path: PathBuf::from("uncertain.rom"),
        report,
    });
    state
}

fn publish(app: &mut StudioApp, state: Snapshot) {
    app.observe_rom_choice(&state);
    app.snapshot = Some(Arc::new(state));
}

fn wait(app: &StudioApp, condition: impl Fn(&Snapshot) -> bool) -> Snapshot {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let state = app.session.as_ref().unwrap().snapshot();
        if condition(&state) {
            return (*state).clone();
        }
        assert!(
            Instant::now() < deadline,
            "worker did not publish expected choice receipt: {:?}",
            state.error
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn low_confidence_candidate_order_never_becomes_a_default_profile() {
    let (_scratch, _ctx, mut app) = setup();
    let mut state = choice_state(&app);
    publish(&mut app, state.clone());
    assert_eq!(app.choice_profile, None);
    assert!(!app.submit_rom_choice(false));
    app.choice_profile = Some(MapperKind::Normal);
    assert!(
        !app.submit_rom_choice(false),
        "a profile outside the size-valid candidates must not submit"
    );
    state.pending_cartridge_choice.as_mut().unwrap().path = "suggested.rom".into();
    state
        .pending_cartridge_choice
        .as_mut()
        .unwrap()
        .report
        .suggested = Some(MapperKind::Ascii8);
    publish(&mut app, state.clone());
    assert_eq!(app.choice_profile, Some(MapperKind::Ascii8));
    state.pending_cartridge_choice.as_mut().unwrap().path = "invalid-suggestion.rom".into();
    state
        .pending_cartridge_choice
        .as_mut()
        .unwrap()
        .report
        .suggested = Some(MapperKind::Normal);
    publish(&mut app, state);
    assert_eq!(
        app.choice_profile, None,
        "an inconsistent suggestion cannot bypass candidate validation"
    );
}

#[test]
fn chooser_ignores_unrelated_receipts_and_retains_the_failed_draft() {
    let (_scratch, _ctx, mut app) = setup();
    let mut state = choice_state(&app);
    publish(&mut app, state.clone());
    app.choice_profile = Some(MapperKind::Ascii8);
    assert!(app.choice_transaction.submitted(Ok(CommandId(500))));
    assert!(app.dialog_operation_pending());
    assert!(!app.submit_rom_choice(false));
    assert!(
        !app.submit_rom_choice(true),
        "accepted load cannot be cancelled optimistically"
    );
    state.command_results.push(CommandResult {
        id: CommandId(501),
        result: Err("Unrelated failure".into()),
    });
    publish(&mut app, state.clone());
    assert!(app.choice_transaction.pending());
    state.command_results.push(CommandResult {
        id: CommandId(500),
        result: Err("ROM changed while opening; retry after repair".into()),
    });
    publish(&mut app, state.clone());
    assert!(!app.choice_transaction.pending());
    assert_eq!(app.choice_profile, Some(MapperKind::Ascii8));
    assert!(
        app.choice_transaction
            .error()
            .unwrap()
            .contains("ROM changed")
    );
    assert!(
        app.snapshot
            .as_ref()
            .unwrap()
            .pending_cartridge_choice
            .is_some()
    );
    assert!(app.choice_transaction.submitted(Ok(CommandId(502))));
    state.pending_cartridge_choice = None;
    state.command_results.push(CommandResult {
        id: CommandId(502),
        result: Ok(()),
    });
    publish(&mut app, state);
    assert!(!app.choice_transaction.pending());
    assert!(app.choice_transaction.error().is_none());
}

#[test]
fn long_choice_evidence_scrolls_without_hiding_the_mapper_or_actions() {
    for size in [egui::vec2(900.0, 600.0), egui::vec2(1280.0, 820.0)] {
        for scale in [1.0, 1.5, 2.0] {
            for phase in ["unknown", "failed", "pending"] {
                let (_scratch, ctx, mut app) = setup();
                ctx.set_pixels_per_point(scale);
                let mut state = choice_state(&app);
                let choice = state.pending_cartridge_choice.as_mut().unwrap();
                choice.path = PathBuf::from(format!(
                    "D:/ゲーム/roms/{}/long-choice.rom",
                    "long-library-title/".repeat(20)
                ));
                choice.report.evidence = (0..30)
                    .map(|n| {
                        format!(
                            "Finding {n}: {}",
                            "bounded evidence and bank-register uncertainty ".repeat(6)
                        )
                    })
                    .collect();
                publish(&mut app, state);
                if phase == "failed" {
                    app.choice_profile = Some(MapperKind::Ascii8);
                    app.choice_transaction.submitted(Err(
                        "Load failed; the original cartridge stays mounted. ".repeat(12),
                    ));
                } else if phase == "pending" {
                    app.choice_profile = Some(MapperKind::Ascii8);
                    app.choice_transaction.submitted(Ok(CommandId(900)));
                }
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
                let output = (0..4).fold(egui::FullOutput::default(), |_, frame| {
                    ctx.run(
                        egui::RawInput {
                            screen_rect: Some(screen),
                            time: Some(f64::from(frame) * 0.25),
                            ..Default::default()
                        },
                        |ctx| app.rom_choice(ctx),
                    )
                });
                let tree = output.platform_output.accesskit_update.unwrap();
                for label in ["Load with this profile", "Cancel"] {
                    let node = tree
                        .nodes
                        .iter()
                        .find_map(|(_, node)| {
                            (node.role() == egui::accesskit::Role::Button
                                && node.label() == Some(label))
                            .then_some(node)
                        })
                        .unwrap();
                    let bounds = node.bounds().unwrap();
                    let rect = egui::Rect::from_min_max(
                        egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
                        egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
                    );
                    assert!(
                        screen.contains_rect(rect),
                        "{label} outside {size:?}/{scale}/{phase}: {rect:?}"
                    );
                    assert_eq!(
                        !node.is_disabled(),
                        phase == "failed" || label == "Cancel" && phase == "unknown"
                    );
                    let painted = output
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::epaint::Shape::Text(text) if text.galley.text() == label => {
                                Some((shape, text))
                            }
                            _ => None,
                        })
                        .unwrap();
                    assert!(!painted.1.galley.elided);
                    assert!(
                        painted.0.clip_rect.expand(1.0).contains_rect(
                            painted.1.galley.rect.translate(painted.1.pos.to_vec2())
                        )
                    );
                }
                assert!(
                    tree.nodes
                        .iter()
                        .any(|(_, node)| node.role() == egui::accesskit::Role::ComboBox)
                );
                if phase == "unknown" {
                    assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::epaint::Shape::Text(text) if text.galley.text() == "Choose mapper…")));
                }
                if phase == "failed" {
                    assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::epaint::Shape::Text(text) if text.galley.text().starts_with("Load failed;"))));
                }
            }
        }
    }
}

#[test]
fn failed_manual_load_keeps_the_profile_and_retry_loads_only_after_acknowledgement() {
    let (scratch, _ctx, mut app) = setup();
    let bios = scratch.join("local/bios");
    fs::create_dir_all(&bios).unwrap();
    for (name, length) in [
        ("f1xvbios.rom", 32768),
        ("f1xvext.rom", 16384),
        ("f1xvdisk.rom", 16384),
        ("f1xvkdr.rom", 32768),
        ("f1xvkfn.rom", 262144),
        ("f1xvfirm.rom", 1048576),
        ("f1xvmus.rom", 16384),
    ] {
        fs::write(bios.join(name), vec![0; length]).unwrap();
    }
    assert!(app.send(Command::Boot));
    wait(&app, |state| state.running);
    let path = scratch.join("authored-ambiguous.rom");
    let bytes = vec![0xff; 131072];
    fs::write(&path, &bytes).unwrap();
    assert!(app.send(Command::PlayCartridgeAuto { path: path.clone() }));
    let state = wait(&app, |state| state.pending_cartridge_choice.is_some());
    publish(&mut app, state);
    assert_eq!(app.choice_profile, None);
    app.choice_profile = Some(MapperKind::Ascii8);
    fs::remove_file(&path).unwrap(); // Guard-owned authored fixture, never user media.
    assert!(app.submit_rom_choice(false));
    let failed = wait(&app, |state| {
        state
            .command_results
            .last()
            .is_some_and(|result| result.result.is_err())
    });
    assert!(failed.cartridges[0].is_none());
    publish(&mut app, failed);
    assert_eq!(app.choice_profile, Some(MapperKind::Ascii8));
    assert!(app.choice_transaction.error().is_some());
    fs::write(&path, &bytes).unwrap();
    assert!(app.submit_rom_choice(false));
    let accepted = wait(&app, |state| {
        state.pending_cartridge_choice.is_none() && state.cartridges[0].is_some()
    });
    assert!(accepted.running && !accepted.paused);
    assert_eq!(
        accepted.cartridges[0].as_ref().unwrap().kind,
        MapperKind::Ascii8
    );
    publish(&mut app, accepted);
    assert!(!app.choice_transaction.pending());
    assert!(app.choice_transaction.error().is_none());
    assert_eq!(fs::read(path).unwrap(), bytes);
}
