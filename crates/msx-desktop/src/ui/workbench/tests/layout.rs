use super::*;

#[test]
fn full_console_controls_fit_and_align_at_minimum_and_ultrawide_sizes() {
    for populated in [false, true] {
        let (_scratch, ctx, mut app) = headless(populated);
        if populated {
            let state = Arc::make_mut(app.snapshot.as_mut().unwrap());
            let mounted = state.disk.as_ref().unwrap().path.clone();
            state.disk_queue.entries = (0..msx_session::MAX_DISK_QUEUE)
                .map(|index| msx_session::DiskQueueEntry {
                    path: if index + 1 == msx_session::MAX_DISK_QUEUE {
                        mounted.clone()
                    } else {
                        PathBuf::from(format!("queued-{index}.dsk"))
                    },
                    writable: false,
                })
                .collect();
            state.disk_queue.active_index = Some(msx_session::MAX_DISK_QUEUE - 1);
        }
        for size in [
            egui::vec2(900., 600.),
            egui::vec2(960., 1190.),
            egui::vec2(1280., 820.),
            egui::vec2(3440., 1440.),
        ] {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            let output = (0..3).fold(egui::FullOutput::default(), |_, _| {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |ctx| app.draw(ctx),
                )
            });
            let controls = controls(&output);
            let power = matching(&controls, &["Power"])[0];
            let transport = matching(&controls, &["Pause", "Resume"])[0];
            let restart = matching(&controls, &["Restart"])[0];
            let library = matching(&controls, &["Library"])[0];
            let band_width = (size.x - 30.0).min(theme::CONSOLE_WIDTH);
            assert!((power.left() - (size.x - band_width) / 2.0).abs() < 0.1);
            assert!((library.right() - (size.x + band_width) / 2.0).abs() < 0.1);
            assert!(
                ((transport.left() + restart.right()) / 2.0 - size.x / 2.0).abs() < 0.1,
                "execution transport should balance the center of the console"
            );
            assert_eq!(
                matching(&controls, &["100%"]).len(),
                1,
                "maximum volume has a visible control"
            );
            for shape in &output.shapes {
                if let egui::epaint::Shape::Text(text) = &shape.shape
                    && text.galley.text() == "100%"
                {
                    assert!(
                        !text.galley.elided,
                        "100% volume must not be ellipsized at {size:?}"
                    );
                    let painted: String = text
                        .galley
                        .rows
                        .iter()
                        .flat_map(|row| row.glyphs.iter().map(|glyph| glyph.chr))
                        .collect();
                    assert_eq!(painted, "100%", "check actual painted percentage glyphs");
                }
            }
            assert!(
                controls.len() >= 23,
                "actual console controls must be accessible"
            );
            for (index, (label, rect)) in controls.iter().enumerate() {
                assert!(
                    screen.contains_rect(*rect),
                    "{size:?}: {label:?} outside screen: {rect:?}"
                );
                for (other, other_rect) in &controls[index + 1..] {
                    assert!(
                        !rect.intersects(*other_rect),
                        "{size:?}: {label:?} {rect:?} overlaps {other:?} {other_rect:?}"
                    );
                }
            }
            let opens = matching(&controls, &["Open disk", "Open ROM"]);
            let ejects = matching(&controls, &["Eject"]);
            assert_eq!(opens.len(), 3);
            assert_eq!(ejects.len(), 3);
            let row_y = opens[0].top();
            let selectors = matching(&controls, &["Disk options", ""]);
            assert_eq!(selectors.len(), 3);
            for (selector, open) in selectors.iter().zip(&opens) {
                assert!((selector.width() - 110.0).abs() < 0.1);
                assert!((selector.height() - 28.0).abs() < 0.1);
                assert!((selector.top() - open.top()).abs() < 0.1);
            }
            for (open, eject) in opens.iter().zip(&ejects) {
                assert!((open.width() - 84.0).abs() < 0.1);
                assert!((eject.width() - 54.0).abs() < 0.1);
                assert!((open.height() - 28.0).abs() < 0.1);
                assert!((eject.height() - 28.0).abs() < 0.1);
                if use_rail(size) {
                    assert!(open.left() > size.x - gutter(size) - RAIL_WIDTH);
                } else {
                    assert!((open.top() - row_y).abs() < 0.1);
                }
                assert!((eject.top() - open.top()).abs() < 0.1);
                assert!((eject.left() - open.right() - 6.0).abs() < 0.1);
            }
            assert!(
                ((opens[1].left() - opens[0].left()) - (opens[2].left() - opens[1].left())).abs()
                    < 0.1,
                "media bays must have equal spacing"
            );
            for label in [
                "Power", "Native", "Turbo", "Tools", "Restart", "Save", "Capture",
            ] {
                assert_eq!(matching(&controls, &[label]).len(), 1, "missing {label}");
            }
            if size.x > theme::CONSOLE_WIDTH {
                let first = matching(&controls, &["Disk options"])[0];
                assert!(
                    first.left() >= size.x - gutter(size) - RAIL_WIDTH
                        && (first.left() - selectors[2].left()).abs() < 0.1,
                    "rail must align all actions: {first:?}"
                );
                assert!(gutter(size) > 0. && ejects[2].right() < size.x - gutter(size));
            }
            let texts: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| {
                    if let egui::epaint::Shape::Text(text) = &shape.shape {
                        Some((
                            text.galley.text(),
                            text.visual_bounding_rect(),
                            shape.clip_rect,
                        ))
                    } else {
                        None
                    }
                })
                .collect();
            for (index, (label, rect, clip)) in texts.iter().enumerate() {
                assert!(
                    screen.expand(1.0).contains_rect(*rect),
                    "{size:?}: text {label:?} outside screen"
                );
                assert!(
                    clip.expand(1.0).contains_rect(*rect),
                    "{size:?}: clipped text {label:?}: {rect:?} / {clip:?}"
                );
                for (other, other_rect, _) in &texts[index + 1..] {
                    assert!(
                        !rect.intersects(*other_rect),
                        "{size:?}: text {label:?} overlaps {other:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn painted_short_captions_and_mapper_legends_anchor_to_each_bay_left_edge() {
    let (_scratch, ctx, mut app) = headless(true);
    let state = Arc::make_mut(app.snapshot.as_mut().unwrap());
    state.disk.as_mut().unwrap().path = PathBuf::from("Disk.dsk");
    state.cartridges[0].as_mut().unwrap().path = PathBuf::from("Cart1.rom");
    state.cartridges[1].as_mut().unwrap().path = PathBuf::from("Cart2.rom");
    for size in [
        egui::vec2(900.0, 600.0),
        egui::vec2(1280.0, 820.0),
        egui::vec2(3440.0, 1440.0),
    ] {
        let output = (0..3).fold(egui::FullOutput::default(), |_, _| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    ..Default::default()
                },
                |ctx| app.draw(ctx),
            )
        });
        let controls = controls(&output);
        let selectors = matching(&controls, &["Disk options", ""]);
        assert_eq!(selectors.len(), 3);
        let text: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::epaint::Shape::Text(text) => {
                    Some((text.galley.text(), text.visual_bounding_rect()))
                }
                _ => None,
            })
            .collect();
        for (caption, selector) in ["Disk.dsk", "Cart1.rom", "Cart2.rom"]
            .into_iter()
            .zip(&selectors)
        {
            let glyph = text.iter().find(|(label, _)| *label == caption).unwrap().1;
            assert!(
                (glyph.left() - selector.left()).abs() <= 1.5,
                "{size:?}: actual glyphs for {caption} centered/drifted: {glyph:?}; bay starts at {}",
                selector.left()
            );
        }
        for (profile, selector) in [MapperKind::KonamiSccExtended, MapperKind::Ascii8Sram32]
            .into_iter()
            .zip(&selectors[1..])
        {
            let glyph = text
                .iter()
                .find(|(label, bounds)| {
                    *label == profile.name()
                        && bounds.top() > selector.bottom() + 10.0
                        && bounds.top() < selector.bottom() + 72.0
                        && bounds.left() >= selector.left() - 2.
                        && bounds.left() < selector.right()
                })
                .unwrap_or_else(|| panic!("missing {} in {selector:?} at {size:?}", profile.name()))
                .1;
            assert!(
                (glyph.left() - selector.left()).abs() <= 1.5,
                "{size:?}: actual mapper legend glyphs drifted: {glyph:?}; bay starts at {}",
                selector.left()
            );
        }
        assert!(text.iter().any(|(label, _)| *label == "HB-F1XV · MSX2+"));
    }
}
