use super::*;

#[test]
fn download_badges_and_exact_selected_variant_are_painted_and_accessible_at_all_sizes() {
    for size in [egui::vec2(900.0, 600.0), egui::vec2(1400.0, 900.0)] {
        for scale in [1.0, 1.5, 2.0] {
            let (scratch, ctx, mut app) = setup();
            ctx.set_pixels_per_point(scale);
            app.library.query = "Example".into();
            app.library.set_review_catalog(catalog());
            let japanese = app.library.groups[0]
                .releases
                .iter()
                .find(|release| release.language == Language::Japanese)
                .unwrap()
                .clone();
            app.library.installed = vec![installed_release(scratch.path(), &japanese)];
            app.library.sort_installed();
            for downloaded in [false, true] {
                app.library.tab = if downloaded {
                    LibraryTab::Installed
                } else {
                    LibraryTab::Browse
                };
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
                let output = (0..4).fold(egui::FullOutput::default(), |_, frame| {
                    ctx.run(
                        egui::RawInput {
                            screen_rect: Some(screen),
                            time: Some(f64::from(frame) * 0.25),
                            ..Default::default()
                        },
                        |ctx| app.library_window(ctx),
                    )
                });
                let expected = if downloaded {
                    "Downloaded"
                } else {
                    "Other version downloaded"
                };
                let text = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::epaint::Shape::Text(text) if text.galley.text() == expected => {
                            Some((shape, text))
                        }
                        _ => None,
                    })
                    .expect("actual download badge must be painted");
                assert!(!text.1.galley.elided);
                assert!(
                    text.0
                        .clip_rect
                        .expand(1.0)
                        .contains_rect(text.1.galley.rect.translate(text.1.pos.to_vec2()))
                );
                let tree = output.platform_output.accesskit_update.unwrap();
                assert!(tree.nodes.iter().any(|(_, node)| {
                    node.role() == egui::accesskit::Role::Button
                        && node.label().is_some_and(|label| {
                            label.contains("Example Game")
                                && label.contains(if downloaded {
                                    "Downloaded:"
                                } else {
                                    "Another version is downloaded"
                                })
                        })
                }));
                if !downloaded {
                    let (clipped, text) = output
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::epaint::Shape::Text(text)
                                if text.galley.text() == "Not downloaded" =>
                            {
                                Some((shape, text))
                            }
                            _ => None,
                        })
                        .expect("selected version badge must actually be painted");
                    assert!(!text.galley.elided);
                    assert!(
                        clipped
                            .clip_rect
                            .contains_rect(text.galley.rect.translate(text.pos.to_vec2())),
                        "selected version glyphs must remain visible above the actions"
                    );
                    assert!(
                        tree.nodes
                            .iter()
                            .any(|(_, node)| node.label() == Some("Not downloaded")
                                || node.value() == Some("Not downloaded")),
                        "selected English variant stays explicitly Not downloaded: {:?}",
                        tree.nodes
                            .iter()
                            .filter_map(|(_, node)| node
                                .label()
                                .or(node.value())
                                .map(|text| (node.role(), text)))
                            .collect::<Vec<_>>()
                    );
                    assert!(
                        !tree
                            .nodes
                            .iter()
                            .any(|(_, node)| node.label() == Some("Play local")),
                        "the Japanese install must not replace English Download action"
                    );
                }
                for (_, node) in &tree.nodes {
                    if matches!(
                        node.role(),
                        egui::accesskit::Role::Button | egui::accesskit::Role::ComboBox
                    ) && let Some(bounds) = node.bounds()
                    {
                        let rect = egui::Rect::from_min_max(
                            egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
                            egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
                        );
                        assert!(
                            screen.expand(2.0).contains_rect(rect),
                            "{} escaped {size:?}/{scale}: {rect:?}",
                            node.label().unwrap_or("control")
                        );
                    }
                }
                assert!(!app.library.jobs.is_busy());
            }
        }
    }
}
