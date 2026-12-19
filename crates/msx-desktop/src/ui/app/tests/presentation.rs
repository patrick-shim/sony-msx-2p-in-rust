use super::*;

#[test]
fn power_off_drops_old_video_before_the_next_cold_boot() {
    let (_scratch, ctx, mut app) = setup();
    let frame = Arc::new(VideoFrame {
        number: 4,
        width: 2,
        height: 1,
        pixels: Arc::from([255, 0, 0, 0, 0, 255]),
    });
    let mut state = running(&app);
    state.video = Some(frame);
    app.accept_snapshot(&ctx, Arc::new(state.clone()));
    assert!(app.presentation_frame().is_some());
    state.running = false;
    state.powered = false;
    state.video = None;
    app.accept_snapshot(&ctx, Arc::new(state.clone()));
    assert!(app.texture.is_none() && app.texture_frame.is_none() && app.completed_frame.is_none());
    assert!(app.presentation_frame().is_none());
    state.running = true;
    state.powered = true;
    app.accept_snapshot(&ctx, Arc::new(state));
    assert!(
        app.presentation_frame().is_none(),
        "power-on must not flash the old game frame"
    );
}

#[test]
fn powered_off_snapshot_with_stale_running_and_video_cannot_repopulate_caches() {
    let (_scratch, ctx, mut app) = setup();
    let frame = Arc::new(VideoFrame {
        number: 1,
        width: 2,
        height: 1,
        pixels: Arc::from([255, 0, 0, 0, 255, 0]),
    });
    let mut state = running(&app);
    state.video = Some(frame.clone());
    app.accept_snapshot(&ctx, Arc::new(state.clone()));
    app.update_video_texture(
        &ctx,
        &frame,
        crate::ui::video::TextureSampling {
            factors: [1, 1],
            linear: false,
        },
    );
    assert!(app.texture.is_some() && app.completed_frame.is_some());
    state.powered = false;
    // An inconsistent or late snapshot is still physically Off.
    assert!(state.running && state.video.is_some());
    app.accept_snapshot(&ctx, Arc::new(state));
    assert!(app.texture.is_none() && app.texture_frame.is_none() && app.completed_frame.is_none());
    assert!(app.presentation_frame().is_none());
}

#[test]
fn frame_identity_refreshes_a_reset_frame_with_the_same_number() {
    let (_scratch, ctx, mut app) = setup();
    let mut first = running(&app);
    let frame = |pixels: [u8; 6]| {
        Arc::new(VideoFrame {
            number: 1,
            width: 2,
            height: 1,
            pixels: Arc::from(pixels),
        })
    };
    first.video = Some(frame([255, 0, 0, 0, 0, 0]));
    app.accept_snapshot(&ctx, Arc::new(first.clone()));
    assert!(
        app.texture.is_none(),
        "polling retains frames without an eager GPU upload"
    );
    let retained = app.presentation_frame().unwrap();
    let nearest = crate::ui::video::TextureSampling {
        factors: [1, 1],
        linear: false,
    };
    app.update_video_texture(&ctx, &retained, nearest);
    let old_texture = app.texture.as_ref().unwrap().id();
    let old_frame = app.texture_frame.clone().unwrap();
    first.video = Some(frame([0, 255, 0, 0, 0, 0]));
    app.accept_snapshot(&ctx, Arc::new(first));
    assert!(
        Arc::ptr_eq(&old_frame, app.texture_frame.as_ref().unwrap()),
        "only drawing uploads the accepted frame"
    );
    let retained = app.presentation_frame().unwrap();
    app.update_video_texture(&ctx, &retained, nearest);
    assert_eq!(app.texture.as_ref().unwrap().id(), old_texture);
    assert!(!Arc::ptr_eq(
        &old_frame,
        app.texture_frame.as_ref().unwrap()
    ));
    assert_eq!(app.texture_frame.as_ref().unwrap().pixels[1], 255);
}

#[test]
fn presentation_holds_last_complete_frame_while_a_new_raster_is_pending() {
    let (_scratch, ctx, mut app) = setup();
    let mut state = running(&app);
    let frame = Arc::new(msx_session::VideoFrame {
        number: 8,
        width: 2,
        height: 1,
        pixels: Arc::from([1, 2, 3, 4, 5, 6]),
    });
    state.video = Some(frame.clone());
    app.accept_snapshot(&ctx, Arc::new(state.clone()));
    state.video = None;
    app.accept_snapshot(&ctx, Arc::new(state));
    assert!(Arc::ptr_eq(&app.presentation_frame().unwrap(), &frame));
}

#[test]
fn paused_video_rebuilds_for_resize_and_filter_change_without_advancing_core() {
    let (_scratch, ctx, mut app) = setup();
    let frame = Arc::new(msx_session::VideoFrame {
        number: 4,
        width: 2,
        height: 1,
        pixels: Arc::from([255, 0, 0, 0, 0, 255]),
    });
    app.update_video_texture(
        &ctx,
        &frame,
        crate::ui::video::TextureSampling {
            factors: [2, 2],
            linear: true,
        },
    );
    let texture_id = app.texture.as_ref().unwrap().id();
    assert_eq!(app.texture.as_ref().unwrap().size(), [4, 2]);
    app.update_video_texture(
        &ctx,
        &frame,
        crate::ui::video::TextureSampling {
            factors: [4, 3],
            linear: true,
        },
    );
    assert_eq!(app.texture.as_ref().unwrap().id(), texture_id);
    assert_eq!(app.texture.as_ref().unwrap().size(), [8, 3]);
    app.prefs.integer_scale = true;
    app.update_video_texture(
        &ctx,
        &frame,
        crate::ui::video::TextureSampling {
            factors: [1, 1],
            linear: false,
        },
    );
    assert!(!app.texture_linear);
    assert_eq!(app.texture.as_ref().unwrap().size(), [2, 1]);
    assert_eq!(app.snapshot.as_ref().unwrap().cycles, 0);
}

#[test]
fn paused_high_resolution_frame_changes_sampling_without_polling_uploads_or_losing_edges() {
    use crate::ui::video::{TextureSampling, texture_sampling};
    let (_scratch, ctx, mut app) = setup();
    app.prefs.integer_scale = true;
    let mut rgb = vec![0; 512 * 192 * 3];
    rgb[..3].copy_from_slice(&[255, 0, 0]);
    let end = rgb.len();
    rgb[end - 3..].copy_from_slice(&[0, 255, 0]);
    let frame = Arc::new(VideoFrame {
        number: 12,
        width: 512,
        height: 192,
        pixels: Arc::from(rgb),
    });
    let mut state = running(&app);
    state.video = Some(frame.clone());
    state.paused = true;
    let cycles = state.cycles;
    app.accept_snapshot(&ctx, Arc::new(state.clone()));
    assert!(app.texture.is_none());
    let fractional = texture_sampling(egui::vec2(768.0, 576.0), [512, 192]);
    assert_eq!(
        fractional,
        TextureSampling {
            factors: [2, 3],
            linear: true
        }
    );
    app.update_video_texture(&ctx, &frame, fractional);
    let texture = app.texture.as_ref().unwrap().id();
    assert!(app.texture_linear);
    assert_eq!(app.texture.as_ref().unwrap().size(), [1024, 576]);
    state.video = None;
    app.accept_snapshot(&ctx, Arc::new(state));
    assert!(Arc::ptr_eq(&app.presentation_frame().unwrap(), &frame));
    app.update_video_texture(
        &ctx,
        &frame,
        texture_sampling(egui::vec2(1024.0, 384.0), [512, 192]),
    );
    assert_eq!(app.texture.as_ref().unwrap().id(), texture);
    assert!(!app.texture_linear);
    assert_eq!(app.texture.as_ref().unwrap().size(), [512, 192]);
    assert_eq!(app.presentation_frame().unwrap().pixels[0], 255);
    assert_eq!(app.presentation_frame().unwrap().pixels[end - 2], 255);
    assert_eq!(app.snapshot.as_ref().unwrap().cycles, cycles);
}

#[test]
fn software_fallback_redraws_a_paused_frame_when_the_filter_changes() {
    let (_scratch, ctx, mut app) = setup();
    app.renderer_name = "CPU scaling".into();
    let frame = Arc::new(VideoFrame {
        number: 1,
        width: 2,
        height: 1,
        pixels: Arc::from([0, 0, 0, 255, 255, 255]),
    });
    let draw = |app: &mut StudioApp, smooth| {
        app.prefs.smooth_scaling = smooth;
        let output = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                app.paint_video(
                    ui,
                    egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(48., 24.)),
                    &frame,
                );
            });
        });
        let texture = app.texture.as_ref().unwrap().id();
        output
            .textures_delta
            .set
            .iter()
            .any(|(id, _)| *id == texture)
    };
    assert!(draw(&mut app, false));
    assert!(!draw(&mut app, false));
    assert!(draw(&mut app, true));
    assert_eq!(app.cpu_output, Some(([48, 24], true)));
}
