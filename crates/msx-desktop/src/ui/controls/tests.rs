use super::*;
use egui::{Context, Event, Modifiers, Pos2, RawInput, Rect};
use std::{path::PathBuf, sync::Arc};
mod scratch {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/support/temp_workspace.rs"
    ));
}
use scratch::TempWorkspace;

fn fixture() -> (TempWorkspace, Context, StudioApp) {
    let scratch = TempWorkspace::new("tools-presentation");
    let ctx = Context::default();
    ctx.enable_accesskit();
    crate::backend::fonts::install(&ctx);
    let mut app = StudioApp::with_output(
        &ctx,
        scratch.path().to_path_buf(),
        None,
        Err("Audio unavailable in a headless presentation test".into()),
        false,
    );
    ctx.style_mut(|style| style.animation_time = 0.0);
    let mut state = (*app.session.as_ref().unwrap().snapshot()).clone();
    state.running = true;
    state.powered = true;
    state.paused = false;
    state.bios_directory = PathBuf::from(format!("D:/{}BIOS", "長いフォルダー名/".repeat(25)));
    app.snapshot = Some(Arc::new(state));
    app.tools_open = true;
    app.command_text = "PRINT 1".into();
    (scratch, ctx, app)
}

#[test]
fn tools_stay_in_viewport_with_long_paths_at_minimum_ultrawide_and_fractional_dpi() {
    for size in [egui::vec2(900.0, 600.0), egui::vec2(3440.0, 1440.0)] {
        for dpi in [1.0, 1.5, 2.0] {
            let (_scratch, ctx, mut app) = fixture();
            app.notice = Some(format!(
                "Cannot open {}",
                "D:/very-long-file-name/".repeat(35)
            ));
            app.prefs.recents = vec![PathBuf::from(format!(
                "D:/{}.dsk",
                "very-long-media-name".repeat(50)
            ))];
            for tab in [
                ToolTab::Input,
                ToolTab::PictureSound,
                ToolTab::Session,
                ToolTab::Diagnostics,
                ToolTab::Activity,
                ToolTab::Updates,
            ] {
                app.tools_tab = tab;
                let screen = Rect::from_min_size(Pos2::ZERO, size);
                let mut rect = Rect::NOTHING;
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
                    ctx.run(input, |ctx| rect = app.tools_window(ctx).unwrap())
                });
                assert!((ctx.pixels_per_point() - dpi).abs() < 0.01);
                assert!(
                    screen.contains_rect(rect),
                    "Tools escaped {size:?} at {dpi}x: {rect:?}"
                );
                let cards: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::epaint::Shape::Rect(background)
                            if background.fill == theme::CARD
                                && background.corner_radius
                                    == egui::CornerRadius::same(theme::CARD_RADIUS) =>
                        {
                            Some(background.rect)
                        }
                        _ => None,
                    })
                    .collect();
                assert!(
                    !cards.is_empty(),
                    "tools should paint actual section backgrounds"
                );
                for card in &cards {
                    assert!(
                        card.width() >= rect.width() - 42.0,
                        "short section shrank inside the tool pane: {card:?} / {rect:?}"
                    );
                    assert!(
                        (card.width() - cards[0].width()).abs() <= 0.5,
                        "section card widths do not align"
                    );
                }
                for shape in &output.shapes {
                    if let egui::epaint::Shape::Text(text) = &shape.shape {
                        let bounds = text.visual_bounding_rect();
                        // Vertical clipping is expected inside a scroll area.
                        // Visible lines must never need horizontal scrolling.
                        if bounds.intersects(shape.clip_rect) {
                            assert!(
                                bounds.left() >= shape.clip_rect.left() - 1.0
                                    && bounds.right() <= shape.clip_rect.right() + 1.0,
                                "horizontal clipping at {size:?}/{dpi}: {:?} {bounds:?} / {:?}",
                                text.galley.text(),
                                shape.clip_rect
                            );
                        }
                    }
                }
            }
        }
    }
}

fn paint_input(ctx: &Context, app: &mut StudioApp, events: Vec<Event>) -> egui::FullOutput {
    ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 1200.0))),
            events,
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| app.input_panel(ui));
        },
    )
}

#[test]
fn sound_rows_have_wide_aligned_rails_and_equal_value_columns() {
    let (_scratch, ctx, mut app) = fixture();
    app.tools_tab = ToolTab::PictureSound;
    let screen = Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 600.0));
    let output = (0..3).fold(egui::FullOutput::default(), |_, _| {
        ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                app.tools_window(ctx);
            },
        )
    });
    let mut rails: Vec<_> = output
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .filter_map(|(_, node)| {
            (node.role() == egui::accesskit::Role::Slider)
                .then(|| node.bounds())
                .flatten()
        })
        .collect();
    rails.sort_by(|a, b| a.y0.total_cmp(&b.y0));
    assert_eq!(rails.len(), 2);
    assert!(
        rails.iter().all(|rail| rail.width() > 220.0),
        "sound rails should use the available card width: {rails:?}"
    );
    assert!((rails[0].x0 - rails[1].x0).abs() < 0.1 && (rails[0].x1 - rails[1].x1).abs() < 0.1);
    let text = |label: &str| {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::epaint::Shape::Text(text) if text.galley.text() == label => {
                    Some(text.visual_bounding_rect())
                }
                _ => None,
            })
            .unwrap()
    };
    assert!((text("70%").center().x - text("18.0 dB").center().x).abs() < 1.0);
    assert!(
        (text("Volume").left() - text("Playback boost").left()).abs() <= 1.5,
        "caption columns must align, allowing normal glyph side bearings"
    );
}

#[test]
fn overflowing_tools_paint_a_solid_scroll_track_without_pointer_hover() {
    let (_scratch, ctx, mut app) = fixture();
    app.tools_tab = ToolTab::Input;
    let screen = Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 600.0));
    let mut window = Rect::NOTHING;
    let output = (0..3).fold(egui::FullOutput::default(), |_, _| {
        ctx.run(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                window = app.tools_window(ctx).unwrap();
            },
        )
    });
    assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
        egui::epaint::Shape::Rect(track) if track.rect.width() <= 7.0 && track.rect.height() > 100.0
            && track.fill.a() != 0 && track.rect.right() <= window.right() && track.rect.right() > window.right() - 24.0)),
        "overflow must have a visible scroll cue without hovering");
}

#[test]
fn guest_tools_disable_unavailable_or_duplicate_sends_without_locking_the_text_editor() {
    for (running, paused, typing, requested) in [
        (false, false, false, false),
        (true, true, false, false),
        (true, false, true, false),
        (true, false, false, true),
        (true, false, false, false),
    ] {
        let (_scratch, ctx, mut app) = fixture();
        let state = Arc::make_mut(app.snapshot.as_mut().unwrap());
        state.running = running;
        state.paused = paused;
        state.typing = typing;
        app.typing_requested = requested;
        let output = (0..3).fold(egui::FullOutput::default(), |_, _| {
            paint_input(&ctx, &mut app, Vec::new())
        });
        let caption = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::epaint::Shape::Text(text) if text.galley.text() == "Type a BASIC command" => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap();
        for pressed in [true, false] {
            paint_input(
                &ctx,
                &mut app,
                vec![
                    Event::PointerMoved(caption),
                    Event::PointerButton {
                        pos: caption,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
        let output = (0..3).fold(egui::FullOutput::default(), |_, _| {
            paint_input(&ctx, &mut app, Vec::new())
        });
        let tree = output.platform_output.accesskit_update.as_ref().unwrap();
        let enabled = running && !paused && !typing && !requested;
        for label in ["CAPS", "GRAPH", "KANA", "Type into MSX + Return"] {
            let node = tree
                .nodes
                .iter()
                .find(|(_, node)| node.label() == Some(label))
                .unwrap()
                .1
                .clone();
            assert_eq!(!node.is_disabled(), enabled, "wrong state for {label}");
        }
        assert!(
            tree.nodes.iter().any(|(_, node)| node.role()
                == egui::accesskit::Role::MultilineTextInput
                && !node.is_disabled()),
            "command text must remain editable"
        );
    }
}
