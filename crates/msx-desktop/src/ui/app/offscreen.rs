use super::*;

struct ThreadWake(thread::Thread);
impl Wake for ThreadWake {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
    fn wake_by_ref(self: &Arc<Self>) {
        self.0.unpark();
    }
}

pub(in crate::ui) fn wait<T>(future: impl Future<Output = T>) -> T {
    let waker = Waker::from(Arc::new(ThreadWake(thread::current())));
    let mut context = TaskContext::from_waker(&waker);
    let mut future = pin!(future);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut context) {
            return value;
        }
        assert!(Instant::now() < deadline, "offscreen GPU request timed out");
        thread::park_timeout(Duration::from_millis(10));
    }
}

pub(super) struct Offscreen {
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: Renderer,
    pub(super) adapter: String,
    time: f64,
}
impl Offscreen {
    pub(super) fn new() -> Self {
        let instance = wgpu::Instance::default();
        let adapter = wait(instance.request_adapter(&wgpu::RequestAdapterOptions {
            compatible_surface: None,
            ..Default::default()
        }))
        .expect("an offscreen-capable wgpu adapter is required for this ignored diagnostic");
        let adapter_name = format!("{:?}", adapter.get_info());
        let (device, queue) = wait(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("MSX Studio offscreen review"),
            ..Default::default()
        }))
        .expect("create offscreen wgpu device");
        let renderer = Renderer::new(
            &device,
            wgpu::TextureFormat::Rgba8Unorm,
            RendererOptions::PREDICTABLE,
        );
        Self {
            device,
            queue,
            renderer,
            adapter: adapter_name,
            time: 0.0,
        }
    }

    pub(super) fn capture(
        &mut self,
        ctx: &Context,
        app: &mut StudioApp,
        size: [u32; 2],
    ) -> Vec<u8> {
        let mut output = egui::FullOutput::default();
        let mut free = Vec::new();
        // Fonts/window auto-size/layout settle through the same real draw path.
        for _ in 0..4 {
            self.time += 0.25;
            output = ctx.run(
                RawInput {
                    time: Some(self.time),
                    predicted_dt: 0.25,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(size[0] as f32, size[1] as f32),
                    )),
                    focused: true,
                    ..Default::default()
                },
                |ctx| app.draw(ctx),
            );
            for (id, delta) in &output.textures_delta.set {
                self.renderer
                    .update_texture(&self.device, &self.queue, *id, delta);
            }
            free.extend(output.textures_delta.free.iter().copied());
        }
        let jobs = ctx.tessellate(output.shapes, output.pixels_per_point);
        let screen = ScreenDescriptor {
            size_in_pixels: size,
            pixels_per_point: output.pixels_per_point,
        };
        let extent = wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        };
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("MSX Studio review pixels"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let stride = (size[0] * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("MSX Studio review readback"),
            size: u64::from(stride) * u64::from(size[1]),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let callbacks =
            self.renderer
                .update_buffers(&self.device, &self.queue, &mut encoder, &jobs, &screen);
        {
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                })
                .forget_lifetime();
            self.renderer.render(&mut pass, &jobs, &screen);
        }
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(stride),
                    rows_per_image: Some(size[1]),
                },
            },
            extent,
        );
        self.queue
            .submit(callbacks.into_iter().chain([encoder.finish()]));
        let (sender, receiver) = mpsc::sync_channel(1);
        readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = sender.send(result);
            });
        self.device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: Some(Duration::from_secs(20)),
            })
            .expect("wait for offscreen rendering");
        receiver
            .recv_timeout(Duration::from_secs(1))
            .unwrap()
            .unwrap();
        let bytes = readback.slice(..).get_mapped_range();
        let mut rgb = Vec::with_capacity(size[0] as usize * size[1] as usize * 3);
        for row in bytes.chunks(stride as usize).take(size[1] as usize) {
            for pixel in row[..size[0] as usize * 4].as_chunks::<4>().0 {
                rgb.extend_from_slice(&pixel[..3]);
            }
        }
        drop(bytes);
        readback.unmap();
        for id in free {
            self.renderer.free_texture(&id);
        }
        assert!(
            rgb.as_chunks::<3>()
                .0
                .windows(2)
                .any(|pixels| pixels[0] != pixels[1]),
            "render must not be a uniform empty image"
        );
        rgb
    }
}
