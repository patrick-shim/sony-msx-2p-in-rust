use super::*;

#[test]
fn library_controls_stay_inside_the_viewport_with_long_release_names_and_errors() {
    for size in [
        egui::vec2(900.0, 600.0),
        egui::vec2(1400.0, 900.0),
        egui::vec2(3440.0, 1440.0),
    ] {
        for dpi in [1.0, 1.5, 2.0] {
            let (_scratch, ctx, mut app) = setup();
            app.library.set_review_catalog(catalog());
            app.library.query = "Example".into();
            app.library.rebuild_groups();
            app.library.error =
                Some("An archive could not be installed: ".to_owned() + &"long-path/".repeat(70));
            let group = &mut app.library.groups[app.library.selected_group.unwrap()];
            group.releases[0].label = "An exceptionally long precise release label ".repeat(15);
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            let mut input = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(dpi);
            let output = (0..4).fold(egui::FullOutput::default(), |_, _| {
                ctx.run(input.clone(), |ctx| app.library_window(ctx))
            });
            let tree = output.platform_output.accesskit_update.unwrap();
            let mut actions = 0;
            for (_, node) in &tree.nodes {
                if !matches!(
                    node.role(),
                    egui::accesskit::Role::Button
                        | egui::accesskit::Role::ComboBox
                        | egui::accesskit::Role::TextInput
                ) {
                    continue;
                }
                if let Some(rect) = node.bounds() {
                    let logical = egui::Rect::from_min_max(
                        egui::pos2(rect.x0 as f32, rect.y0 as f32),
                        egui::pos2(rect.x1 as f32, rect.y1 as f32),
                    );
                    assert!(
                        screen.expand(2.0).contains_rect(logical),
                        "{} escaped {size:?} at {dpi}: {logical:?}",
                        node.label().unwrap_or("control")
                    );
                    actions += 1;
                }
            }
            assert!(actions >= 8, "actual picker controls should be rendered");
            assert!(
                !app.library.jobs.is_busy(),
                "rendering a fixture must not initiate network work"
            );
        }
    }
}

#[test]
fn same_title_rom_and_disk_rows_paint_their_complete_subtitles_at_both_window_sizes() {
    for size in [egui::vec2(900.0, 600.0), egui::vec2(1400.0, 900.0)] {
        for scale in [1.0, 1.5, 2.0] {
            for installed in [false, true] {
                let (scratch, ctx, mut app) = setup();
                ctx.set_pixels_per_point(scale);
                let subtitles = if installed {
                    let mut rom = set(
                        scratch.path(),
                        MediaKind::Rom,
                        vec![scratch.join("same.rom")],
                    );
                    rom.title = "Same title".into();
                    rom.directory = scratch.join("rom-release");
                    let mut disk = set(
                        scratch.path(),
                        MediaKind::Disk,
                        (1..=3)
                            .map(|n| scratch.join(format!("same-{n}.dsk")))
                            .collect(),
                    );
                    disk.title = "Same title".into();
                    disk.directory = scratch.join("disk-release");
                    disk.language = Some("Japanese".into());
                    app.library.set_review_installed(vec![rom, disk]);
                    [
                        "MSX2 · ROM · English · 1 image",
                        "MSX2 · DSK · Japanese · 3 images",
                    ]
                } else {
                    let mut entries = vec![
                        CatalogEntry::from_filename(
                            CatalogSource::new(MachineGeneration::Msx2, MediaKind::Rom),
                            "Same title (1988)(Studio)(en).zip",
                        )
                        .unwrap(),
                    ];
                    for disk in 1..=3 {
                        entries.push(
                            CatalogEntry::from_filename(
                                CatalogSource::new(MachineGeneration::Msx2, MediaKind::Disk),
                                &format!("Same title (1988)(Studio)(ja)(Disk {disk} of 3).zip"),
                            )
                            .unwrap(),
                        );
                    }
                    app.library.set_review_catalog(Catalog { entries });
                    [
                        "MSX2 · ROM · English · 1 archive · 1 version",
                        "MSX2 · DSK · Japanese · 3 archives · 1 version",
                    ]
                };
                let output = (0..4).fold(egui::FullOutput::default(), |_, frame| {
                    ctx.run(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                            time: Some(f64::from(frame) * 0.25),
                            ..Default::default()
                        },
                        |ctx| app.library_window(ctx),
                    )
                });
                for subtitle in subtitles {
                    let (clipped, text) = output.shapes.iter().find_map(|clipped| {
                        match &clipped.shape {
                            egui::epaint::Shape::Text(text) if text.galley.text() == subtitle => Some((clipped, text)),
                            _ => None,
                        }
                    }).unwrap_or_else(|| panic!("Subtitle was not painted at {size:?}/{scale}, installed={installed}: {subtitle}"));
                    let painted: String = text
                        .galley
                        .rows
                        .iter()
                        .flat_map(|row| row.glyphs.iter().map(|glyph| glyph.chr))
                        .collect();
                    assert_eq!(painted, subtitle);
                    assert!(!text.galley.elided);
                    assert_eq!(text.galley.rows.len(), 1);
                    assert_eq!(text.galley.job.sections[0].format.font_id.size, 12.0);
                    assert!(
                        clipped
                            .clip_rect
                            .expand(1.0)
                            .contains_rect(text.galley.rect.translate(text.pos.to_vec2())),
                        "Actual subtitle glyph layout escaped its row clip"
                    );
                }
                let row_titles: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|clipped| match &clipped.shape {
                        egui::epaint::Shape::Text(text)
                            if text.galley.text() == "Same title" && text.pos.x < 450.0 =>
                        {
                            Some(text)
                        }
                        _ => None,
                    })
                    .collect();
                assert_eq!(row_titles.len(), 2);
                assert!(row_titles.iter().all(|text| !text.galley.elided
                    && text.galley.job.sections[0].format.font_id.size == 14.0));
                let tree = output.platform_output.accesskit_update.unwrap();
                for subtitle in subtitles {
                    assert!(
                        tree.nodes.iter().any(|(_, node)| node.role()
                            == egui::accesskit::Role::Button
                            && node
                                .label()
                                .is_some_and(|label| label.contains("Same title")
                                    && label.contains(subtitle))),
                        "Accessibility must retain both row lines"
                    );
                }
                assert!(!app.library.jobs.is_busy());
            }
        }
    }
}
