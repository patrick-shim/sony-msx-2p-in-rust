use super::*;

#[test]
fn workbench_paints_at_minimum_and_default_sizes_without_native_devices() {
    for populated in [false, true] {
        let (_scratch, ctx, mut app) = setup();
        ctx.enable_accesskit();
        if populated {
            let mut state = running(&app);
            for (index, kind) in [MapperKind::KonamiSccExtended, MapperKind::Ascii8Sram32]
                .into_iter()
                .enumerate()
            {
                state.cartridges[index] = Some(msx_session::CartridgeSnapshot {
                    path: PathBuf::from("A long cartridge filename that must fit the bay.rom"),
                    kind,
                    dirty: false,
                    save_path: None,
                    detection: None,
                });
                app.mapper[index] = Some(kind);
            }
            state.paused = true;
            app.snapshot = Some(Arc::new(state));
            app.prefs.keyboard_capture = true;
            app.prefs.mute = true;
            app.prefs.volume = 1.0;
        }
        for size in [
            egui::vec2(900.0, 600.0),
            egui::vec2(960.0, 680.0),
            egui::vec2(1280.0, 820.0),
            egui::vec2(1440.0, 920.0),
        ] {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            // egui settles font and panel measurements across initial passes.
            let output = (0..3).fold(egui::FullOutput::default(), |_, _| {
                ctx.run(
                    RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |ctx| app.draw(ctx),
                )
            });
            let texts: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|clipped| {
                    if let egui::epaint::Shape::Text(text) = &clipped.shape {
                        Some((
                            text.galley.text(),
                            text.visual_bounding_rect(),
                            clipped.clip_rect,
                        ))
                    } else {
                        None
                    }
                })
                .collect();
            for (index, (label, bounds, clip)) in texts.iter().enumerate() {
                assert!(
                    screen.expand(1.0).contains_rect(*bounds),
                    "{size:?}: {label:?} outside window: {bounds:?}"
                );
                assert!(
                    clip.expand(1.0).contains_rect(*bounds),
                    "{size:?}: {label:?} clipped: {bounds:?} / {clip:?}"
                );
                for (other, other_bounds, _) in &texts[index + 1..] {
                    assert!(
                        !bounds.intersects(*other_bounds),
                        "{size:?}: overlapping {label:?} {bounds:?} and {other:?} {other_bounds:?}"
                    );
                }
            }
            for required in [
                "Tools",
                "Restart",
                "Open disk",
                "Open ROM",
                "PWR",
                "CAPS",
                "KEYS",
            ] {
                assert!(
                    texts.iter().any(|(text, _, _)| *text == required),
                    "{size:?}: missing {required}"
                );
            }
            let controls: Vec<_> = output
                .platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .filter_map(|(_, node)| {
                    if matches!(
                        node.role(),
                        egui::accesskit::Role::Button | egui::accesskit::Role::ComboBox
                    ) {
                        node.bounds().map(|rect| {
                            (
                                node.label().unwrap_or(""),
                                egui::Rect::from_min_max(
                                    egui::pos2(rect.x0 as f32, rect.y0 as f32),
                                    egui::pos2(rect.x1 as f32, rect.y1 as f32),
                                ),
                            )
                        })
                    } else {
                        None
                    }
                })
                .collect();
            for (index, (label, bounds)) in controls.iter().enumerate() {
                assert!(
                    screen.contains_rect(*bounds),
                    "{size:?}: {label} control outside screen: {bounds:?}"
                );
                for (other, other_bounds) in &controls[index + 1..] {
                    assert!(
                        !bounds.intersects(*other_bounds),
                        "{size:?}: controls {label:?} {bounds:?} and {other:?} {other_bounds:?} overlap"
                    );
                }
            }
            assert!(
                controls.iter().any(|(label, _)| *label == "Save"),
                "Icon buttons must retain their names"
            );
            for (action, count, first_bay) in [("Eject", 3, 0), ("Open ROM", 2, 1)] {
                let mut buttons: Vec<_> = controls
                    .iter()
                    .filter(|(label, _)| *label == action)
                    .collect();
                buttons.sort_by(|a, b| {
                    a.1.left()
                        .total_cmp(&b.1.left())
                        .then(a.1.top().total_cmp(&b.1.top()))
                });
                assert_eq!(buttons.len(), count);
                for (index, (_, bounds)) in buttons.into_iter().enumerate() {
                    let bay = first_bay + index;
                    if crate::ui::workbench::use_rail(size) {
                        assert!(
                            bounds.left() >= size.x - 316.
                                && bounds.top() > 58. + (bay as f32 * 140.)
                        );
                        continue;
                    }
                    assert!(
                        bounds.left() >= size.x * bay as f32 / 3.0
                            && bounds.right() <= size.x * (bay + 1) as f32 / 3.0,
                        "{size:?}: {action} escaped media bay {bay}: {bounds:?}"
                    );
                }
            }
            assert!(
                controls.len() >= 15,
                "real workbench controls must be represented"
            );
            assert!(!ctx.wants_keyboard_input());
        }
    }
}
