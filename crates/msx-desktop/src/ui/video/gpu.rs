//! A single native-resolution texture and one draw in egui's render pass.
//! The renderer owns the cache, so a replacement GPU/device starts clean.
use eframe::egui_wgpu::{Callback, CallbackResources, CallbackTrait, ScreenDescriptor};
use msx_session::VideoFrame;
use std::sync::{Arc, Weak};

pub(in crate::ui) fn paint(
    painter: &egui::Painter,
    display: egui::Rect,
    frame: Arc<VideoFrame>,
    format: wgpu::TextureFormat,
    smooth: bool,
) {
    if !display.is_positive() || !display.is_finite() || !super::valid_rgb(&frame) {
        return;
    }
    painter.add(Callback::new_paint_callback(
        display,
        VideoPass {
            frame,
            format,
            smooth,
        },
    ));
}

mod hd;
pub(in crate::ui) use hd::{HdRequest, paint as paint_hd};

#[cfg(test)]
mod tests;

struct VideoPass {
    frame: Arc<VideoFrame>,
    format: wgpu::TextureFormat,
    smooth: bool,
}

impl CallbackTrait for VideoPass {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _: &ScreenDescriptor,
        _: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if resources
            .get::<Scaler>()
            .is_none_or(|s| s.format != self.format)
        {
            resources.insert(Scaler::new(device, self.format));
        }
        let scaler = resources
            .get_mut::<Scaler>()
            .expect("installed video pipeline");
        scaler.prepare(device, queue, &self.frame, self.smooth);
        Vec::new()
    }

    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        let Some(scaler) = resources.get::<Scaler>() else {
            return;
        };
        let Some(source) = &scaler.source else { return };
        // egui already set the exact physical viewport and clip rectangle.
        pass.set_pipeline(&scaler.pipeline);
        pass.set_bind_group(0, &source.group, &[]);
        pass.draw(0..3, 0..1);
    }
}

struct Scaler {
    format: wgpu::TextureFormat,
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    options: wgpu::Buffer,
    smooth: Option<bool>,
    source: Option<Source>,
    staging: Vec<u8>,
}

impl Scaler {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let label = Some("MSX video scaler");
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label,
            source: wgpu::ShaderSource::Wgsl(include_str!("gpu/scaler.wgsl").into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label,
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vertex"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fragment"),
                compilation_options: Default::default(),
                targets: &[Some(format.into())],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let options = device.create_buffer(&wgpu::BufferDescriptor {
            label,
            size: 8,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            format,
            pipeline,
            sampler,
            options,
            smooth: None,
            source: None,
            staging: Vec::new(),
        }
    }

    fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &Arc<VideoFrame>,
        smooth: bool,
    ) {
        self.set_options(queue, smooth);
        let size = wgpu::Extent3d {
            width: frame.width as u32,
            height: frame.height as u32,
            depth_or_array_layers: 1,
        };
        if self
            .source
            .as_ref()
            .is_none_or(|s| s.texture.size() != size)
        {
            self.source = Some(Source::new(device, self, size));
        }
        let source = self.source.as_mut().expect("allocated native texture");
        let identity = Arc::downgrade(frame);
        if source.uploaded.ptr_eq(&identity) {
            return;
        }
        // RGB8 has no native wgpu texture format. Expand channels once, never pixels.
        self.staging.resize(frame.width * frame.height * 4, 255);
        let input = frame.pixels.as_chunks::<3>().0;
        let output = self.staging.as_chunks_mut::<4>().0;
        for (rgb, rgba) in input.iter().zip(output) {
            rgba[..3].copy_from_slice(rgb);
        }
        queue.write_texture(
            source.texture.as_image_copy(),
            &self.staging,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size.width * 4),
                rows_per_image: Some(size.height),
            },
            size,
        );
        source.uploaded = identity;
    }
}

impl Scaler {
    fn set_options(&mut self, queue: &wgpu::Queue, smooth: bool) {
        if self.smooth != Some(smooth) {
            let mut modes = [0; 8];
            modes[..4].copy_from_slice(&u32::from(smooth).to_le_bytes());
            modes[4..].copy_from_slice(&u32::from(self.format.is_srgb()).to_le_bytes());
            queue.write_buffer(&self.options, 0, &modes);
            self.smooth = Some(smooth);
        }
    }
    /// Bind any RGBA texture view as the scaler's source image.
    fn bind(&self, device: &wgpu::Device, view: &wgpu::TextureView) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("MSX video scaler source"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.options.as_entire_binding(),
                },
            ],
        })
    }
}

struct Source {
    texture: wgpu::Texture,
    group: wgpu::BindGroup,
    uploaded: Weak<VideoFrame>,
}

impl Source {
    fn new(device: &wgpu::Device, scaler: &Scaler, size: wgpu::Extent3d) -> Self {
        let label = Some("MSX native video");
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let group = scaler.bind(device, &view);
        Self {
            texture,
            group,
            uploaded: Weak::new(),
        }
    }
}
