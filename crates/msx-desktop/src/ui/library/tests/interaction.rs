//! Route pointer presses through egui so we test the actual controls.
use super::*;
use egui::{Event, FullOutput, Modifiers, PointerButton, Pos2, RawInput, Rect, pos2, vec2};

fn paint(ctx: &Context, app: &mut StudioApp, events: Vec<Event>) -> FullOutput {
    ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0))),
            events,
            ..Default::default()
        },
        |ctx| app.library_window(ctx),
    )
}

fn location(ctx: &Context, app: &mut StudioApp, label: &str) -> Pos2 {
    for _ in 0..3 {
        paint(ctx, app, Vec::new());
    }
    let tree = paint(ctx, app, Vec::new())
        .platform_output
        .accesskit_update
        .unwrap();
    let rect = tree
        .nodes
        .iter()
        .find_map(|(_, node)| {
            (node.label() == Some(label))
                .then(|| node.bounds())
                .flatten()
        })
        .unwrap_or_else(|| panic!("Control missing from accessibility tree: {label}"));
    pos2(
        ((rect.x0 + rect.x1) * 0.5) as f32,
        ((rect.y0 + rect.y1) * 0.5) as f32,
    )
}

fn click(ctx: &Context, app: &mut StudioApp, label: &str) {
    let pos = location(ctx, app, label);
    for pressed in [true, false] {
        paint(ctx, app, press(pos, pressed));
    }
}

fn press(pos: Pos2, pressed: bool) -> Vec<Event> {
    vec![
        Event::PointerMoved(pos),
        Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: Modifiers::NONE,
        },
    ]
}

#[test]
fn image_controls_rotate_a_disk_set_but_choose_only_one_rom_and_keep_the_original_order() {
    for (kind, ext) in [(MediaKind::Disk, "dsk"), (MediaKind::Rom, "rom")] {
        let (scratch, ctx, mut app) = setup();
        let paths = ["A", "B", "C"].map(|id| scratch.join(format!("{id}.{ext}")));
        app.library
            .set_review_installed(vec![set(scratch.path(), kind, paths.to_vec())]);
        click(&ctx, &mut app, &format!("B.{ext}"));
        assert_eq!(app.library.selected_image, 1);
        let pos = location(&ctx, &mut app, "Play");
        let mut selection = None;
        for pressed in [true, false] {
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0))),
                    events: press(pos, pressed),
                    ..Default::default()
                },
                |ctx| {
                    if let Some(set) = app.library.show(ctx) {
                        selection = Some(set);
                    }
                },
            );
        }
        let chosen = selection.unwrap();
        let expected = if kind == MediaKind::Disk {
            vec![paths[1].clone(), paths[2].clone(), paths[0].clone()]
        } else {
            vec![paths[1].clone()]
        };
        assert_eq!(chosen.paths, expected);
        assert_eq!(app.library.installed[0].paths, paths);
        assert!(!app.library.is_busy());
    }
}

#[test]
fn choosing_an_existing_translation_switches_to_local_play_without_a_job() {
    let (scratch, ctx, mut app) = setup();
    app.library.query = "Example".into();
    app.library.set_review_catalog(catalog());
    let japanese = app.library.groups[0]
        .releases
        .iter()
        .find(|release| release.language == Language::Japanese)
        .unwrap();
    let local = installed_release(scratch.path(), japanese);
    app.library.set_review_downloads(vec![local]);
    let download = location(&ctx, &mut app, "Download & Play");
    click(&ctx, &mut app, "Use downloaded version · Japanese");
    let index = app.library.selected_release;
    assert_eq!(
        app.library.groups[0].releases[index].language,
        Language::Japanese
    );
    let play = location(&ctx, &mut app, "Play local");
    assert!(
        (download.y - play.y).abs() < 1.0,
        "Action row must stay pinned"
    );
    assert!(!app.library.is_busy());
}

#[test]
fn clearing_search_and_switching_to_downloads_does_not_fetch_anything() {
    let (_scratch, ctx, mut app) = setup();
    app.library.query = "Example".into();
    app.library.set_review_catalog(catalog());
    assert_eq!(app.library.groups.len(), 1);
    click(&ctx, &mut app, "Clear search");
    assert!(app.library.query.is_empty());
    assert_eq!(app.library.groups.len(), 2);
    click(&ctx, &mut app, "Downloads  0");
    assert!(app.library.tab == LibraryTab::Installed);
    click(&ctx, &mut app, "Close library");
    assert!(!app.library.visible);
    assert!(!app.library.is_busy());
}

#[test]
fn download_titles_require_an_indexed_path_even_when_a_personal_file_has_the_same_name() {
    let (scratch, _ctx, mut app) = setup();
    let managed = scratch.join("managed/game.rom");
    let personal = scratch.join("personal/game.rom");
    assert_eq!(app.library.downloaded_title(&managed), None);
    let set = set(scratch.path(), MediaKind::Rom, vec![managed.clone()]);
    app.library.set_review_downloads(vec![set]);
    assert_eq!(
        app.library.downloaded_title(&managed),
        Some("Authored test game")
    );
    assert_eq!(app.library.downloaded_title(&personal), None);
    app.library.set_review_downloads(Vec::new());
    assert_eq!(app.library.downloaded_title(&managed), None);
}
