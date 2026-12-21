//! CPU reference compositor. The desktop GPU shader implements the same
//! rules; this version defines them, renders previews, and backs tests.
//!
//! Per output pixel: background (HD tile or captured background) -> sprites
//! from lowest to highest priority (HD image, or the captured native dots the
//! sprite owns) -> R25 left mask -> optional 2.5D lighting.
use crate::{
    image::RgbaImage,
    pack::{Lighting, Pack, Slot},
};
use sony_msx::devices::vdp::capture::{EnhancedFrame, LineCapture};

#[derive(Clone, Copy, Debug, Default)]
pub struct Sample {
    pub color: [f32; 3],
    /// Surface height in native pixels.
    pub height: f32,
    pub emissive: [f32; 3],
}

fn unit(pixel: [u8; 3]) -> [f32; 3] {
    pixel.map(|c| f32::from(c) / 255.0)
}

fn slot_texel(slot: &Slot, u: f32, v: f32) -> ([f32; 4], f32, [f32; 3]) {
    let edge = slot.color.width;
    let x = ((u * edge as f32) as u32).min(edge - 1);
    let y = ((v * edge as f32) as u32).min(edge - 1);
    let p = slot.color.get(x, y);
    let height = slot
        .height
        .as_ref()
        .map_or(0.0, |h| f32::from(h[(y * edge + x) as usize]) / 255.0);
    let emissive = slot.emissive.as_ref().map_or([0.0; 3], |e| {
        unit([e.get(x, y)[0], e.get(x, y)[1], e.get(x, y)[2]])
    });
    (p.map(|c| f32::from(c) / 255.0), height, emissive)
}

fn blend(under: [f32; 3], over: [f32; 4]) -> [f32; 3] {
    [0, 1, 2].map(|i| under[i] * (1.0 - over[3]) + over[i] * over[3])
}

/// Sample one captured line at line-pixel coordinate `fx` (fractional) and
/// fractional row `fv` (0..1) inside the native scanline.
pub fn sample(line: &LineCapture, pack: Option<&Pack>, fx: f32, fv: f32) -> Sample {
    let width = usize::from(line.width);
    let nx = (fx.max(0.0) as usize).min(width - 1);
    let lighting = pack.map(|p| &p.manifest.lighting);
    let height_scale = lighting.map_or(0.0, |l| l.height_scale);
    let mut out = Sample {
        color: unit(line.background[nx]),
        ..Sample::default()
    };
    if let Some(pack) = pack {
        // Cells are sorted by x; at most 65 per line.
        if let Some(tile) = line
            .tiles
            .iter()
            .rev()
            .find(|t| f32::from(t.x) <= fx && fx < f32::from(t.x) + 8.0)
            && let Some(id) = pack.tile(tile)
        {
            let u = (fx - f32::from(tile.x)) / 8.0;
            let v = (f32::from(tile.row) + fv) / 8.0;
            let (texel, height, emissive) = slot_texel(pack.slot(id), u, v);
            out.color = blend(unit(line.backdrop), texel);
            out.height = height * height_scale;
            out.emissive = emissive.map(|e| e * texel[3]);
        }
    }
    let scale = f32::from(line.sprite_scale.max(1));
    let plane = (fx - f32::from(line.sprite_shift)) / scale;
    let sprite_base = lighting.map_or(0.0, |l| l.sprite_height);
    for (index, sprite) in line.sprites.iter().enumerate().rev() {
        let magnify = if sprite.magnified { 2.0 } else { 1.0 };
        let size = f32::from(sprite.size);
        let relative = plane - f32::from(sprite.x);
        if !(0.0..size * magnify).contains(&relative) {
            continue;
        }
        let replacement = pack.and_then(|p| p.sprite(sprite).map(|id| (p, id)));
        if let Some((pack, id)) = replacement {
            let slot = pack.slot(id);
            // Sprite cells are 16 dots; 8-dot sprites use the top-left quarter.
            let cell = slot.size as f32;
            let u = relative / magnify / cell;
            let v = (f32::from(sprite.row) + (f32::from(sprite.row_sub) + fv) / magnify) / cell;
            let (texel, height, emissive) = slot_texel(slot, u, v);
            if texel[3] > 0.0 {
                out.color = blend(out.color, texel);
                out.height = sprite_base + height * height_scale;
                out.emissive = emissive.map(|e| e * texel[3]);
            }
        } else if line.owner.get(plane.max(0.0) as usize) == Some(&(index as u8)) && plane >= 0.0 {
            out.color = unit(line.native[nx]);
            out.height = sprite_base;
            out.emissive = [0.0; 3];
        }
    }
    if line.masked && fx < 8.0 * scale {
        out = Sample {
            color: unit(line.backdrop),
            ..Sample::default()
        };
    }
    out
}

/// Render `frame` at `scale` output pixels per 256-dot native pixel.
pub fn compose(frame: &EnhancedFrame, pack: Option<&Pack>, scale: u32, light: bool) -> RgbaImage {
    let lines = frame.lines.len().max(1) as u32;
    let width = 256 * scale;
    let height = lines * scale;
    let mut samples = vec![Sample::default(); (width * height) as usize];
    for (y, line) in frame.lines.iter().enumerate() {
        let Some(line) = line else { continue };
        let per_dot = f32::from(line.width) / 256.0;
        for sy in 0..scale {
            let fv = (sy as f32 + 0.5) / scale as f32;
            for x in 0..width {
                let fx = (x as f32 + 0.5) / scale as f32 * per_dot;
                samples[((y as u32 * scale + sy) * width + x) as usize] =
                    sample(line, pack, fx, fv);
            }
        }
    }
    let lighting = pack
        .map(|p| p.manifest.lighting.clone())
        .filter(|l| light && l.enabled);
    let mut image = RgbaImage::new(width, height);
    for y in 0..height {
        for x in 0..width {
            let s = samples[(y * width + x) as usize];
            let mut color = s.color;
            if let Some(lighting) = &lighting {
                let factor = light_factor(&samples, width, height, x, y, scale, lighting);
                color = [0, 1, 2].map(|i| color[i] * factor * lighting.color[i] + s.emissive[i]);
            }
            image.set(
                x,
                y,
                [
                    (color[0].clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
                    (color[1].clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
                    (color[2].clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
                    255,
                ],
            );
        }
    }
    image
}

/// Lambert term with a height-field shadow march, normalized so a flat,
/// unshadowed surface keeps its original color exactly.
pub fn light_factor(
    samples: &[Sample],
    width: u32,
    height: u32,
    x: u32,
    y: u32,
    scale: u32,
    lighting: &Lighting,
) -> f32 {
    let at = |x: i64, y: i64| {
        let x = x.clamp(0, i64::from(width) - 1) as u32;
        let y = y.clamp(0, i64::from(height) - 1) as u32;
        samples[(y * width + x) as usize].height
    };
    let (xi, yi) = (i64::from(x), i64::from(y));
    // Heights are native pixels; one native pixel spans `scale` outputs.
    let dx = (at(xi + 1, yi) - at(xi - 1, yi)) * scale as f32 / 2.0;
    let dy = (at(xi, yi + 1) - at(xi, yi - 1)) * scale as f32 / 2.0;
    let normal = normalize([-dx, -dy, 1.0]);
    let light = normalize(lighting.direction);
    let diffuse = dot(normal, light).max(0.0);
    let flat = lighting.ambient + (1.0 - lighting.ambient) * light[2].max(0.0);
    let mut shadow = 0.0;
    let planar = (light[0] * light[0] + light[1] * light[1]).sqrt();
    if planar > 1e-4 && light[2] > 0.0 {
        let step = [light[0] / planar, light[1] / planar];
        let rise = light[2] / planar / scale as f32; // native px per output px
        let start = samples[(y * width + x) as usize].height;
        let steps = 24 * scale;
        for i in 1..=steps {
            let px = x as f32 + 0.5 + step[0] * i as f32;
            let py = y as f32 + 0.5 + step[1] * i as f32;
            if px < 0.0 || py < 0.0 || px >= width as f32 || py >= height as f32 {
                break;
            }
            if at(px as i64, py as i64) > start + rise * i as f32 + 0.05 {
                shadow = lighting.shadow;
                break;
            }
        }
    }
    let lit = lighting.ambient + (1.0 - lighting.ambient) * diffuse * (1.0 - shadow);
    if flat > 0.0 { lit / flat } else { lit }
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn normalize(v: [f32; 3]) -> [f32; 3] {
    let length = dot(v, v).sqrt();
    if length > 0.0 {
        v.map(|c| c / length)
    } else {
        [0.0, 0.0, 1.0]
    }
}
