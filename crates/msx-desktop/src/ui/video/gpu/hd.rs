//! V9988 HD presentation on the GPU. The worker supplies the native frame and
//! its per-line capture; this pass composes HD tiles and sprites at pack
//! scale, optionally lights the result in 2.5D, and hands the image to the
//! ordinary video scaler. Machine state is never touched from here.
use super::Scaler;
use eframe::egui_wgpu::{Callback, CallbackResources, CallbackTrait, ScreenDescriptor};
use msx_v9988::{
    EnhancedFrame,
    pack::{Pack, SheetKind},
};
use std::sync::Arc;

/// Largest output canvas edge requested from the GPU, before device limits.
const MAX_CANVAS: u32 = 16384;
const NONE: u32 = u32::MAX;

pub(in crate::ui) struct HdRequest {
    pub capture: Arc<EnhancedFrame>,
    pub pack: Arc<Pack>,
    pub light: bool,
}

pub(in crate::ui) fn paint(
    painter: &egui::Painter,
    display: egui::Rect,
    request: HdRequest,
    format: wgpu::TextureFormat,
    smooth: bool,
) {
    if !display.is_positive() || !display.is_finite() || request.capture.lines.is_empty() {
        return;
    }
    painter.add(Callback::new_paint_callback(
        display,
        HdPass {
            request,
            format,
            smooth,
        },
    ));
}

struct HdPass {
    request: HdRequest,
    format: wgpu::TextureFormat,
    smooth: bool,
}

impl CallbackTrait for HdPass {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _: &ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if resources
            .get::<HdRenderer>()
            .is_none_or(|r| r.scaler.format != self.format)
        {
            resources.insert(HdRenderer::new(device, self.format));
        }
        let renderer = resources
            .get_mut::<HdRenderer>()
            .expect("installed HD renderer");
        renderer.prepare(device, queue, encoder, &self.request, self.smooth);
        Vec::new()
    }

    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        let Some(renderer) = resources.get::<HdRenderer>() else {
            return;
        };
        let Some(group) = &renderer.present else {
            return;
        };
        pass.set_pipeline(&renderer.scaler.pipeline);
        pass.set_bind_group(0, group, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct GpuLine {
    width: u32,
    tile_first: u32,
    tile_count: u32,
    sprite_first: u32,
    sprite_count: u32,
    shift: i32,
    sprite_scale: u32,
    flags: u32,
    backdrop: [f32; 4],
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct GpuTile {
    x: i32,
    row: u32,
    slot: u32,
    pad: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct GpuSprite {
    x: i32,
    row: u32,
    row_sub: u32,
    size: u32,
    magnified: u32,
    slot: u32,
    owner: u32,
    pad: u32,
}

fn words<T: Copy>(items: &[T], out: &mut Vec<u8>, encode: impl Fn(&T, &mut Vec<u8>)) {
    out.clear();
    for item in items {
        encode(item, out);
    }
}
fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}
fn push_f32(out: &mut Vec<u8>, value: f32) {
    out.extend_from_slice(&value.to_le_bytes());
}

/// One pack's images on the GPU: color and material atlases per kind.
struct Atlas {
    pack: std::sync::Weak<Pack>,
    /// Pack slot id -> index inside its kind's atlas.
    index: Vec<u32>,
    tile: AtlasKind,
    sprite: AtlasKind,
    has_material: bool,
}
struct AtlasKind {
    edge: u32,
    columns: u32,
    per_page: u32,
    color: wgpu::TextureView,
    material: wgpu::TextureView,
}

fn atlas_kind(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    pack: &Pack,
    kind: SheetKind,
    with_material: bool,
) -> Result<AtlasKind, String> {
    let limits = device.limits();
    let edge = kind.cell() * pack.scale();
    let page = limits.max_texture_dimension_2d.min(4096);
    if edge > page {
        return Err(format!(
            "{edge}-pixel cells exceed the GPU's {page}-pixel textures"
        ));
    }
    let columns = page / edge;
    let per_page = columns * columns;
    let slots: Vec<_> = pack.slots.iter().filter(|s| s.kind == kind).collect();
    let count = slots.len() as u32;
    // A single page shrinks to its cells; more spill into full square pages.
    let (columns_used, rows, pages) = if count <= per_page {
        let used = count.clamp(1, columns);
        (used, count.div_ceil(used).max(1), 1)
    } else {
        (columns, columns, count.div_ceil(per_page))
    };
    if pages > limits.max_texture_array_layers {
        return Err(format!(
            "{count} images need {pages} atlas pages; the GPU allows {}",
            limits.max_texture_array_layers
        ));
    }
    let size = wgpu::Extent3d {
        width: columns_used * edge,
        height: rows * edge,
        depth_or_array_layers: pages,
    };
    let make = |label| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        })
    };
    let color = make("V9988 atlas");
    let material = if with_material {
        make("V9988 material atlas")
    } else {
        make_dummy(device)
    };
    let per_page = columns_used * rows;
    for (index, slot) in slots.iter().enumerate() {
        let index = index as u32;
        let (layer, cell) = (index / per_page, index % per_page);
        let origin = wgpu::Origin3d {
            x: cell % columns_used * edge,
            y: cell / columns_used * edge,
            z: layer,
        };
        let extent = wgpu::Extent3d {
            width: edge,
            height: edge,
            depth_or_array_layers: 1,
        };
        let layout = wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(edge * 4),
            rows_per_image: Some(edge),
        };
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &color,
                mip_level: 0,
                origin,
                aspect: wgpu::TextureAspect::All,
            },
            slot.color.pixels.as_flattened(),
            layout,
            extent,
        );
        if with_material {
            let texels: Vec<u8> = (0..(edge * edge) as usize)
                .flat_map(|i| {
                    let height = slot.height.as_ref().map_or(0, |h| h[i]);
                    let e = slot.emissive.as_ref().map_or([0; 4], |e| e.pixels[i]);
                    [height, e[0], e[1], e[2]]
                })
                .collect();
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &material,
                    mip_level: 0,
                    origin,
                    aspect: wgpu::TextureAspect::All,
                },
                &texels,
                layout,
                extent,
            );
        }
    }
    let array = wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    };
    Ok(AtlasKind {
        edge,
        columns: columns_used,
        per_page,
        color: color.create_view(&array),
        material: material.create_view(&array),
    })
}

fn make_dummy(device: &wgpu::Device) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("V9988 empty material"),
        size: wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

impl Atlas {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, pack: &Arc<Pack>) -> Result<Self, String> {
        let has_material = pack
            .slots
            .iter()
            .any(|s| s.height.is_some() || s.emissive.is_some());
        let mut counters = [0u32; 2];
        let index = pack
            .slots
            .iter()
            .map(|slot| {
                let counter = &mut counters[usize::from(slot.kind == SheetKind::Sprite)];
                *counter += 1;
                *counter - 1
            })
            .collect();
        Ok(Self {
            pack: Arc::downgrade(pack),
            index,
            tile: atlas_kind(device, queue, pack, SheetKind::Tile, has_material)?,
            sprite: atlas_kind(device, queue, pack, SheetKind::Sprite, has_material)?,
            has_material,
        })
    }
}

/// Per-frame GPU storage, grown on demand and reused.
struct FrameTargets {
    size: wgpu::Extent3d,
    color: wgpu::Texture,
    material: wgpu::Texture,
    lit: wgpu::Texture,
}

pub(in crate::ui) struct HdRenderer {
    scaler: Scaler,
    compose: wgpu::RenderPipeline,
    light: wgpu::RenderPipeline,
    params: wgpu::Buffer,
    lines: Option<wgpu::Buffer>,
    tiles: Option<wgpu::Buffer>,
    sprites: Option<wgpu::Buffer>,
    native: Option<(wgpu::Texture, wgpu::Texture, wgpu::Texture)>,
    atlas: Option<Atlas>,
    targets: Option<FrameTargets>,
    present: Option<wgpu::BindGroup>,
    pub(in crate::ui) error: Option<String>,
    staging: Vec<u8>,
}

fn pipeline(
    device: &wgpu::Device,
    source: &'static str,
    entry: &'static str,
    targets: &[Option<wgpu::ColorTargetState>],
) -> wgpu::RenderPipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(entry),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(entry),
        layout: None,
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vertex"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            targets,
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview: None,
        cache: None,
    })
}

fn storage(
    device: &wgpu::Device,
    slot: &mut Option<wgpu::Buffer>,
    queue: &wgpu::Queue,
    bytes: &[u8],
) {
    let size = (bytes.len() as u64).max(64).next_power_of_two();
    if slot.as_ref().is_none_or(|b| b.size() < size) {
        *slot = Some(device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("V9988 frame data"),
            size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }));
    }
    if !bytes.is_empty() {
        queue.write_buffer(slot.as_ref().expect("allocated"), 0, bytes);
    }
}

impl HdRenderer {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let compose = pipeline(
            device,
            include_str!("hd.wgsl"),
            "compose",
            &[
                Some(wgpu::TextureFormat::Rgba8Unorm.into()),
                Some(wgpu::TextureFormat::Rgba16Float.into()),
            ],
        );
        let light = pipeline(
            device,
            include_str!("hd_light.wgsl"),
            "light",
            &[Some(wgpu::TextureFormat::Rgba8Unorm.into())],
        );
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("V9988 parameters"),
            size: 80,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            scaler: Scaler::new(device, format),
            compose,
            light,
            params,
            lines: None,
            tiles: None,
            sprites: None,
            native: None,
            atlas: None,
            targets: None,
            present: None,
            error: None,
            staging: Vec::new(),
        }
    }

    fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        request: &HdRequest,
        smooth: bool,
    ) {
        self.present = None;
        self.scaler.set_options(queue, smooth);
        let pack = &request.pack;
        if self
            .atlas
            .as_ref()
            .is_none_or(|a| a.pack.upgrade().is_none_or(|p| !Arc::ptr_eq(&p, pack)))
        {
            match Atlas::new(device, queue, pack) {
                Ok(atlas) => {
                    self.atlas = Some(atlas);
                    self.error = None;
                }
                Err(error) => {
                    self.atlas = None;
                    self.error = Some(error);
                    return;
                }
            }
        }
        let atlas = self.atlas.as_ref().expect("atlas");
        let capture = &request.capture;
        let lines = capture.lines.len() as u32;

        // Resolve keys to atlas cells on the CPU; the GPU only reads tables.
        let mut gpu_lines = Vec::with_capacity(lines as usize);
        let mut gpu_tiles = Vec::new();
        let mut gpu_sprites = Vec::new();
        let mut native = vec![0u8; 512 * lines as usize * 4];
        let mut background = vec![0u8; 512 * lines as usize * 4];
        let mut owners = vec![0xffu8; 256 * lines as usize];
        for (y, line) in capture.lines.iter().enumerate() {
            let Some(line) = line else {
                gpu_lines.push(GpuLine::default());
                continue;
            };
            let tile_first = gpu_tiles.len() as u32;
            for tile in &line.tiles {
                if let Some(id) = pack.tile(tile) {
                    gpu_tiles.push(GpuTile {
                        x: i32::from(tile.x),
                        row: u32::from(tile.row),
                        slot: atlas.index[id as usize],
                        pad: 0,
                    });
                }
            }
            let sprite_first = gpu_sprites.len() as u32;
            for (index, sprite) in line.sprites.iter().enumerate() {
                gpu_sprites.push(GpuSprite {
                    x: i32::from(sprite.x),
                    row: u32::from(sprite.row),
                    row_sub: u32::from(sprite.row_sub),
                    size: u32::from(sprite.size),
                    magnified: u32::from(sprite.magnified),
                    slot: pack
                        .sprite(sprite)
                        .map_or(NONE, |id| atlas.index[id as usize]),
                    owner: index as u32,
                    pad: 0,
                });
            }
            for (x, (n, b)) in line.native.iter().zip(&line.background).enumerate() {
                let at = (y * 512 + x) * 4;
                native[at..at + 3].copy_from_slice(n);
                native[at + 3] = 255;
                background[at..at + 3].copy_from_slice(b);
                background[at + 3] = 255;
            }
            owners[y * 256..y * 256 + 256].copy_from_slice(&line.owner);
            gpu_lines.push(GpuLine {
                width: u32::from(line.width),
                tile_first,
                tile_count: gpu_tiles.len() as u32 - tile_first,
                sprite_first,
                sprite_count: gpu_sprites.len() as u32 - sprite_first,
                shift: i32::from(line.sprite_shift),
                sprite_scale: u32::from(line.sprite_scale),
                flags: 1 | if line.masked { 2 } else { 0 },
                backdrop: [
                    f32::from(line.backdrop[0]) / 255.0,
                    f32::from(line.backdrop[1]) / 255.0,
                    f32::from(line.backdrop[2]) / 255.0,
                    1.0,
                ],
            });
        }
        words(&gpu_lines, &mut self.staging, |l, out| {
            for v in [
                l.width,
                l.tile_first,
                l.tile_count,
                l.sprite_first,
                l.sprite_count,
            ] {
                push_u32(out, v);
            }
            push_u32(out, l.shift as u32);
            push_u32(out, l.sprite_scale);
            push_u32(out, l.flags);
            for v in l.backdrop {
                push_f32(out, v);
            }
        });
        storage(device, &mut self.lines, queue, &self.staging);
        words(&gpu_tiles, &mut self.staging, |t, out| {
            for v in [t.x as u32, t.row, t.slot, t.pad] {
                push_u32(out, v);
            }
        });
        storage(device, &mut self.tiles, queue, &self.staging);
        words(&gpu_sprites, &mut self.staging, |s, out| {
            for v in [
                s.x as u32,
                s.row,
                s.row_sub,
                s.size,
                s.magnified,
                s.slot,
                s.owner,
                s.pad,
            ] {
                push_u32(out, v);
            }
        });
        storage(device, &mut self.sprites, queue, &self.staging);

        let native_size = wgpu::Extent3d {
            width: 512,
            height: lines,
            depth_or_array_layers: 1,
        };
        if self
            .native
            .as_ref()
            .is_none_or(|n| n.0.size() != native_size)
        {
            let make = |label, width, format| {
                device.create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width,
                        ..native_size
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                })
            };
            self.native = Some((
                make("V9988 native", 512, wgpu::TextureFormat::Rgba8Unorm),
                make("V9988 background", 512, wgpu::TextureFormat::Rgba8Unorm),
                make("V9988 owners", 256, wgpu::TextureFormat::R8Uint),
            ));
        }
        let (native_texture, background_texture, owner_texture) =
            self.native.as_ref().expect("native");
        for (texture, bytes, row) in [
            (native_texture, &native, 512 * 4),
            (background_texture, &background, 512 * 4),
            (owner_texture, &owners, 256),
        ] {
            queue.write_texture(
                texture.as_image_copy(),
                bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(lines),
                },
                texture.size(),
            );
        }

        // Canvas at pack scale, bounded by the device.
        let limit = device.limits().max_texture_dimension_2d.min(MAX_CANVAS);
        let scale = pack
            .scale()
            .min(limit / 256)
            .min(limit / lines.max(1))
            .max(1);
        let size = wgpu::Extent3d {
            width: 256 * scale,
            height: lines * scale,
            depth_or_array_layers: 1,
        };
        if self.targets.as_ref().is_none_or(|t| t.size != size) {
            let make = |label, format| {
                device.create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                })
            };
            self.targets = Some(FrameTargets {
                size,
                color: make("V9988 composed", wgpu::TextureFormat::Rgba8Unorm),
                material: make("V9988 material", wgpu::TextureFormat::Rgba16Float),
                lit: make("V9988 lit", wgpu::TextureFormat::Rgba8Unorm),
            });
        }
        let lighting = &pack.manifest.lighting;
        let light = request.light && lighting.enabled;
        let mut params = Vec::with_capacity(80);
        for v in [
            lines,
            atlas.tile.edge,
            atlas.sprite.edge,
            atlas.tile.columns,
            atlas.sprite.columns,
            atlas.tile.per_page,
            atlas.sprite.per_page,
            u32::from(atlas.has_material),
        ] {
            push_u32(&mut params, v);
        }
        for v in lighting.direction {
            push_f32(&mut params, v);
        }
        push_f32(&mut params, lighting.ambient);
        for v in lighting.color {
            push_f32(&mut params, v);
        }
        push_f32(&mut params, lighting.shadow);
        for v in [
            lighting.height_scale,
            lighting.sprite_height,
            scale as f32,
            0.0,
        ] {
            push_f32(&mut params, v);
        }
        queue.write_buffer(&self.params, 0, &params);

        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        let targets = self.targets.as_ref().expect("targets");
        let compose_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("V9988 compose"),
            layout: &self.compose.get_bind_group_layout(0),
            entries: &[
                entry(0, &view(native_texture)),
                entry(1, &view(background_texture)),
                entry(2, &view(owner_texture)),
                buffer(3, self.lines.as_ref().expect("lines")),
                buffer(4, self.tiles.as_ref().expect("tiles")),
                buffer(5, self.sprites.as_ref().expect("sprites")),
                entry(6, &atlas.tile.color),
                entry(7, &atlas.sprite.color),
                entry(8, &atlas.tile.material),
                entry(9, &atlas.sprite.material),
                buffer(10, &self.params),
            ],
        });
        let color_view = view(&targets.color);
        let material_view = view(&targets.material);
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("V9988 compose"),
                color_attachments: &[attachment(&color_view), attachment(&material_view)],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.compose);
            pass.set_bind_group(0, &compose_group, &[]);
            pass.draw(0..3, 0..1);
        }
        let shown = if light {
            let lit_view = view(&targets.lit);
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("V9988 light"),
                layout: &self.light.get_bind_group_layout(0),
                entries: &[
                    entry(0, &color_view),
                    entry(1, &material_view),
                    buffer(2, &self.params),
                ],
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("V9988 light"),
                color_attachments: &[attachment(&lit_view)],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.light);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
            drop(pass);
            lit_view
        } else {
            color_view
        };
        self.present = Some(self.scaler.bind(device, &shown));
    }
}

fn attachment(view: &wgpu::TextureView) -> Option<wgpu::RenderPassColorAttachment<'_>> {
    Some(wgpu::RenderPassColorAttachment {
        view,
        depth_slice: None,
        resolve_target: None,
        ops: wgpu::Operations {
            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
            store: wgpu::StoreOp::Store,
        },
    })
}

fn entry(binding: u32, view: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(view),
    }
}
fn buffer(binding: u32, buffer: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: buffer.as_entire_binding(),
    }
}
