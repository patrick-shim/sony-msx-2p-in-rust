use super::*;

#[test]
fn painted_video_uses_the_full_frame_uv_and_one_extent_for_each_dot_density() {
    for dpi in [1.0, 1.25, 1.5, 2.0] {
        let (_scratch, ctx, mut app) = headless(true);
        ctx.set_pixels_per_point(dpi);
        app.prefs.integer_scale = true;
        for (height, woven) in [(192, 384), (212, 424)] {
            let mut first = None;
            for native in [[256, height], [512, height], [256, woven], [512, woven]] {
                let state = Arc::make_mut(app.snapshot.as_mut().unwrap());
                state.video = Some(Arc::new(VideoFrame {
                    number: 7,
                    width: native[0],
                    height: native[1],
                    pixels: vec![170; native[0] * native[1] * 3].into(),
                }));
                let output = (0..2).fold(egui::FullOutput::default(), |_, _| {
                    ctx.run(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(1600.0, 1000.0),
                            )),
                            ..Default::default()
                        },
                        |ctx| app.draw(ctx),
                    )
                });
                let texture = app.texture.as_ref().unwrap().id();
                let meshes: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::epaint::Shape::Mesh(mesh) if mesh.texture_id == texture => Some(mesh),
                        _ => None,
                    })
                    .collect();
                assert_eq!(meshes.len(), 1, "one video image should be painted");
                let vertices = &meshes[0].vertices;
                assert_eq!(vertices.len(), 4);
                for uv in [
                    egui::pos2(0.0, 0.0),
                    egui::pos2(1.0, 0.0),
                    egui::pos2(0.0, 1.0),
                    egui::pos2(1.0, 1.0),
                ] {
                    assert!(
                        vertices.iter().any(|vertex| vertex.uv == uv),
                        "{native:?}: missing frame edge {uv:?}"
                    );
                }
                let bounds = egui::Rect::from_min_max(
                    egui::pos2(
                        vertices
                            .iter()
                            .map(|v| v.pos.x)
                            .fold(f32::INFINITY, f32::min),
                        vertices
                            .iter()
                            .map(|v| v.pos.y)
                            .fold(f32::INFINITY, f32::min),
                    ),
                    egui::pos2(
                        vertices
                            .iter()
                            .map(|v| v.pos.x)
                            .fold(f32::NEG_INFINITY, f32::max),
                        vertices
                            .iter()
                            .map(|v| v.pos.y)
                            .fold(f32::NEG_INFINITY, f32::max),
                    ),
                );
                assert!(
                    first.is_none_or(|old| old == bounds),
                    "{native:?} at{dpi}DPI changed painted geometry: {bounds:?} vs{first:?}"
                );
                first = Some(bounds);
                for edge in [bounds.left(), bounds.right(), bounds.top(), bounds.bottom()] {
                    assert!((edge * dpi - (edge * dpi).round()).abs() < 0.001);
                }
                let plan = crate::ui::video::texture_sampling(bounds.size() * dpi, native);
                assert_eq!(app.texture_linear, plan.linear);
                assert_eq!(
                    app.texture.as_ref().unwrap().size(),
                    [native[0] * plan.factors[0], native[1] * plan.factors[1]]
                );
            }
        }
    }
}
