//! Real GPU readback. Color bars and the outermost samples catch clipping,
//! axis reversal, edge wrapping, stale filter uniforms and missing callbacks.
use super::*;

#[test]
#[ignore = "requires a graphics adapter with an 8192 pixel surface"]
fn fullscreen_readback_at_1080p_4k_and_8k() {
    let (_scratch, ctx, mut app) = super::super::tests::setup();
    let mut gpu = Offscreen::new();
    println!("Readback adapter: {}", gpu.adapter);
    app.fullscreen = true;
    app.gpu_format = Some(wgpu::TextureFormat::Rgba8Unorm);
    app.prefs.scanlines = false;
    app.prefs.integer_scale = false;
    app.notice = None;
    let mut state = (**app.snapshot.as_ref().unwrap()).clone();
    state.powered = true;
    state.running = true;
    state.paused = true;
    for (number, [w, h]) in [[1920, 1080], [3840, 2160], [7680, 4320]]
        .into_iter()
        .enumerate()
    {
        let (width, height) = [(256, 192), (512, 212), (512, 424)][number];
        let mut pixels = vec![0; width * height * 3];
        for (i, pixel) in pixels.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let (x, y) = (i % width, i / width);
            let color = if y == 0 {
                [255, 0, 0]
            } else if y == height - 1 {
                [0, 255, 0]
            } else if x == 0 {
                [0, 0, 255]
            } else if x == width - 1 {
                [255, 255, 0]
            } else if x < width / 2 {
                [32; 3]
            } else {
                [220; 3]
            };
            pixel.copy_from_slice(&color);
        }
        state.video = Some(Arc::new(msx_session::VideoFrame {
            number: number as u64,
            width,
            height,
            pixels: pixels.into(),
        }));
        app.snapshot = Some(Arc::new(state.clone()));
        let left = (w - h * 4 / 3) / 2;
        let mut midpoint = Vec::new();
        for smooth in [false, true] {
            app.prefs.smooth_scaling = smooth;
            let rgb = gpu.capture(&ctx, &mut app, [w, h]);
            let pixel = |x, y| {
                let offset = ((y * w + x) * 3) as usize;
                &rgb[offset..offset + 3]
            };
            assert_eq!(pixel(w / 2, 0), [255, 0, 0]);
            assert_eq!(pixel(w / 2, h - 1), [0, 255, 0]);
            assert_eq!(pixel(left, h / 2), [0, 0, 255]);
            assert_eq!(pixel(w - left - 1, h / 2), [255, 255, 0]);
            assert_eq!(pixel(left - 1, h / 2), [0, 0, 0]);
            assert_eq!(pixel(w - left, h / 2), [0, 0, 0]);
            assert_eq!(pixel(w / 2 - 64, h / 2), [32; 3]);
            assert_eq!(pixel(w / 2 + 64, h / 2), [220; 3]);
            midpoint.push(pixel(w / 2 - 1, h / 2)[0]);
            assert!(app.texture.is_none(), "GPU must bypass CPU pre-expansion");
        }
        assert_eq!(midpoint[0], 32);
        assert!(
            (33..=125).contains(&midpoint[1]),
            "smooth edge: {midpoint:?}"
        );
        println!("{w} x {h} · both filters, all four edges intact");
    }
}

#[test]
#[ignore = "requires a graphics adapter"]
fn fullscreen_readback_preserves_columns_while_reducing_woven_rows() {
    let (_scratch, ctx, mut app) = super::super::tests::setup();
    let mut gpu = Offscreen::new();
    app.fullscreen = true;
    app.gpu_format = Some(wgpu::TextureFormat::Rgba8Unorm);
    app.prefs.scanlines = false;
    app.prefs.integer_scale = false;
    app.prefs.smooth_scaling = false;
    let mut state = (**app.snapshot.as_ref().unwrap()).clone();
    state.powered = true;
    state.running = true;
    state.paused = true;
    state.video = Some(Arc::new(msx_session::VideoFrame {
        number: 1,
        width: 256,
        height: 424,
        pixels: [0, 0, 0, 255, 255, 255].repeat(128 * 424).into(),
    }));
    app.snapshot = Some(Arc::new(state));
    // The 4:3 viewport is 512 by 384, twice as wide but shorter than the source.
    let rgb = gpu.capture(&ctx, &mut app, [640, 384]);
    let start = (192 * 640 + 64) * 3;
    for (x, pixel) in rgb[start..start + 512 * 3]
        .as_chunks::<3>()
        .0
        .iter()
        .enumerate()
    {
        let expected = if x % 4 < 2 { 0 } else { 255 };
        assert_eq!(*pixel, [expected; 3], "column {x}");
    }
}
