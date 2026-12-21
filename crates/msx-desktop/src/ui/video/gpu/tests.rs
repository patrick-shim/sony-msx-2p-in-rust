use super::*;
use crate::ui::app::offscreen_review::wait;

#[test]
#[ignore = "requires a real wgpu adapter"]
fn scaler_compiles_and_reuses_native_storage() {
    let instance = wgpu::Instance::default();
    let adapter = wait(instance.request_adapter(&Default::default())).expect("GPU adapter");
    let (device, queue) = wait(adapter.request_device(&Default::default())).expect("GPU device");
    let mut scaler = Scaler::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let frame = Arc::new(VideoFrame {
        number: 0,
        width: 2,
        height: 1,
        pixels: vec![0, 64, 255, 128, 192, 255].into(),
    });
    scaler.prepare(&device, &queue, &frame, false);
    assert_eq!(scaler.staging, [0, 64, 255, 255, 128, 192, 255, 255]);
    let texture = scaler.source.as_ref().unwrap().texture.clone();
    scaler.staging[0] = 1;
    scaler.prepare(&device, &queue, &frame, true);
    assert_eq!(
        scaler.staging[0], 1,
        "paused frame should not be uploaded twice"
    );
    let next = Arc::new(VideoFrame {
        pixels: vec![5; 6].into(),
        ..(*frame).clone()
    });
    scaler.prepare(&device, &queue, &next, true);
    assert_eq!(scaler.staging[0], 5);
    assert_eq!(scaler.source.as_ref().unwrap().texture, texture);
    let resized = Arc::new(VideoFrame {
        width: 3,
        pixels: vec![10; 9].into(),
        ..(*frame).clone()
    });
    scaler.prepare(&device, &queue, &resized, true);
    assert_ne!(scaler.source.as_ref().unwrap().texture, texture);
}

/// Both V9988 shaders parse and validate without a GPU adapter.
#[test]
fn v9988_shaders_validate() {
    use wgpu::naga::{front::wgsl, valid};
    for (name, source) in [
        ("hd.wgsl", include_str!("hd.wgsl")),
        ("hd_light.wgsl", include_str!("hd_light.wgsl")),
        ("scaler.wgsl", include_str!("scaler.wgsl")),
    ] {
        let module = wgsl::parse_str(source)
            .unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(source)));
        valid::Validator::new(valid::ValidationFlags::all(), valid::Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
    }
}
