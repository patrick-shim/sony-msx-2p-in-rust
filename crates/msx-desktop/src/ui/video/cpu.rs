//! Bounded separable fallback for software display adapters. The working set
//! holds four filtered rows, independent of the destination height.
use egui::{Color32, ColorImage};
use msx_session::VideoFrame;

const MAX_EDGE: usize = 8192;
const MAX_PIXELS: usize = MAX_EDGE * 4320;

pub(in crate::ui) fn scale(
    frame: &VideoFrame,
    size: [usize; 2],
    smooth: bool,
) -> Option<ColorImage> {
    let [width, height] = size;
    if !super::valid_rgb(frame)
        || size.iter().any(|d| !(1..=MAX_EDGE).contains(d))
        || width * height > MAX_PIXELS
    {
        return None;
    }
    let shrinking = frame.width > width || frame.height > height;
    let cubic = smooth && !shrinking;
    // Woven modes can shrink vertically while enlarging horizontally.
    // Only Smooth should interpolate the enlarged axis in that case.
    let kernels = |src, dst| axis(src, dst, cubic, src > dst || (smooth && shrinking));
    let columns = kernels(frame.width, width);
    let mut rows: [Vec<Sample>; 4] = std::array::from_fn(|_| Vec::with_capacity(width));
    let mut cached = [usize::MAX; 4];
    let mut pixels = Vec::new();
    pixels.try_reserve_exact(width * height).ok()?;
    for y in kernels(frame.height, height) {
        // Consecutive cubic neighborhoods share three rows. Rotating their
        // slots avoids filtering the same row four times when scrolling.
        let slots = if frame.height > height || (smooth && shrinking) {
            [0, 1, 2, 3]
        } else {
            y.indices.map(|index| index % 4)
        };
        for (slot, index) in slots.into_iter().zip(y.indices) {
            if cached[slot] != index {
                cached[slot] = index;
                let start = index * frame.width * 3;
                let source = frame.pixels[start..start + frame.width * 3]
                    .as_chunks::<3>()
                    .0;
                rows[slot].clear();
                rows[slot].extend(columns.iter().map(|x| Sample::horizontal(source, x)));
            }
        }
        let source = slots.map(|slot| &rows[slot]);
        for x in 0..width {
            let [r, g, b] = std::array::from_fn(|c| {
                let mut value = y.combine(source.map(|row| row[x].rgb[c]));
                if cubic {
                    let low = source[1][x].low[c].min(source[2][x].low[c]);
                    let high = source[1][x].high[c].max(source[2][x].high[c]);
                    value = value.clamp(f32::from(low), f32::from(high));
                }
                (value + 0.5) as u8
            });
            pixels.push(Color32::from_rgb(r, g, b));
        }
    }
    Some(ColorImage::new(size, pixels))
}

#[cfg(test)]
mod tests;

struct Sample {
    rgb: [f32; 3],
    low: [u8; 3],
    high: [u8; 3],
}

impl Sample {
    fn horizontal(row: &[[u8; 3]], kernel: &Kernel) -> Self {
        let rgb = kernel.indices.map(|i| row[i]);
        Self {
            rgb: std::array::from_fn(|c| kernel.combine(rgb.map(|p| f32::from(p[c])))),
            low: std::array::from_fn(|c| rgb[1][c].min(rgb[2][c])),
            high: std::array::from_fn(|c| rgb[1][c].max(rgb[2][c])),
        }
    }
}

struct Kernel {
    indices: [usize; 4],
    weights: [f32; 4],
}

impl Kernel {
    fn combine(&self, [a, b, c, d]: [f32; 4]) -> f32 {
        let [wa, wb, wc, wd] = self.weights;
        a * wa + b * wb + c * wc + d * wd
    }
}

fn axis(src: usize, dst: usize, cubic: bool, shrinking: bool) -> Vec<Kernel> {
    let width = src as f32 / dst as f32;
    let bounded = |i: isize| i.clamp(0, src as isize - 1) as usize;
    (0..dst)
        .map(|i| {
            let pos = (i as f32 + 0.5) * width - 0.5;
            if shrinking {
                let offset = 0.5 * (width - 1.0).max(0.0);
                let [a, b] = [pos - offset, pos + offset];
                let [ia, ib] = [a, b].map(|p| p.floor() as isize);
                let [fa, fb] = [a, b].map(|p| (p - p.floor()) * 0.5);
                return Kernel {
                    indices: [ia, ia + 1, ib, ib + 1].map(bounded),
                    weights: [0.5 - fa, fa, 0.5 - fb, fb],
                };
            }
            let left = pos.floor() as isize;
            let f = pos - pos.floor();
            let weights = if cubic {
                [
                    f * (-0.5 + f * (1.0 - 0.5 * f)),
                    1.0 + f * f * (-2.5 + 1.5 * f),
                    f * (0.5 + f * (2.0 - 1.5 * f)),
                    f * f * (-0.5 + 0.5 * f),
                ]
            } else {
                let coverage = ((f - 0.5) / width + 0.5).clamp(0.0, 1.0);
                [0.0, 1.0 - coverage, coverage, 0.0]
            };
            Kernel {
                indices: [left - 1, left, left + 1, left + 2].map(bounded),
                weights,
            }
        })
        .collect()
}
