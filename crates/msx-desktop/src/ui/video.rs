//! Geometry and presentation are independent of the emulator's frame producer.
pub(super) mod cpu;
pub(super) mod gpu;
use egui::{Rect, Vec2};

fn valid_rgb(frame: &msx_session::VideoFrame) -> bool {
    // Both renderers accept all V9958 modes within the downlevel texture limit.
    (1..=2048).contains(&frame.width)
        && (1..=2048).contains(&frame.height)
        && frame.pixels.len() == frame.width * frame.height * 3
}

/// A low-resolution-dot presentation grid: high-resolution dots contribute half
/// a grid column, and a woven frame has twice the vertical sample density.
/// This is a desktop zoom policy, not an exact analog CRT pixel-aspect model.
/// Pixels zooms this common active grid;
/// it does not treat every stored RGB sample as a square display pixel.
/// The 212-line image keeps its extra active rows rather than becoming 192.
pub fn msx_display_grid(native: [usize; 2]) -> [usize; 2] {
    if matches!(native[0], 256 | 512) && matches!(native[1], 192 | 212 | 384 | 424) {
        [
            256,
            if native[1] >= 384 {
                native[1] / 2
            } else {
                native[1]
            },
        ]
    } else {
        // Small diagnostic fixtures are not V9958 frame formats.
        native
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextureSampling {
    pub factors: [usize; 2],
    pub linear: bool,
}

pub fn display_rect(available: Rect, native: [usize; 2], integer: bool) -> Rect {
    display_rect_physical(available, native, integer, 1.0)
}

/// Snap every edge to physical pixels, even at fractional desktop DPI. Fit mode
/// uses exact 4:3 units. Pixels uses integer physical zoom of the MSX active
/// grid, correcting high-resolution and interlaced sample density.
pub fn display_rect_physical(
    available: Rect,
    native: [usize; 2],
    integer: bool,
    pixels_per_point: f32,
) -> Rect {
    if native.contains(&0)
        || !available.is_finite()
        || available.width() <= 0.0
        || available.height() <= 0.0
        || !pixels_per_point.is_finite()
        || pixels_per_point <= 0.0
    {
        return Rect::from_min_size(egui::Pos2::ZERO, Vec2::ZERO);
    }
    let left = (available.left() * pixels_per_point).ceil();
    let top = (available.top() * pixels_per_point).ceil();
    let right = (available.right() * pixels_per_point).floor();
    let bottom = (available.bottom() * pixels_per_point).floor();
    if [left, top, right, bottom].iter().any(|n| !n.is_finite()) {
        return Rect::from_min_size(egui::Pos2::ZERO, Vec2::ZERO);
    }
    let space = egui::vec2(right - left, bottom - top).max(Vec2::ZERO);
    if !space.is_finite() {
        return Rect::from_min_size(egui::Pos2::ZERO, Vec2::ZERO);
    }
    let size = if integer {
        let grid = msx_display_grid(native);
        let base = egui::vec2(grid[0] as f32, grid[1] as f32);
        let ratio = (space.x / base.x).min(space.y / base.y);
        base * if ratio >= 1.0 { ratio.floor() } else { ratio }
    } else {
        let units = (space.x / 4.0).min(space.y / 3.0).floor();
        egui::vec2(4.0 * units, 3.0 * units)
    };
    let size = size.floor().max(Vec2::ZERO);
    let offset = ((space - size) / 2.0).floor();
    Rect::from_min_size(
        egui::pos2(left + offset.x, top + offset.y) / pixels_per_point,
        size / pixels_per_point,
    )
}

/// Nearest integer expansion followed by linear presentation keeps fractional
/// fit sharp without uneven nearest-neighbor pixel widths. Texture work is
/// capped at 4x per axis, independent of window size or a 4K/8K monitor.
pub fn sharp_factors(physical_size: Vec2, native: [usize; 2]) -> [usize; 2] {
    let factor = |value: f32, source: usize| {
        if value.is_finite() && value > 0.0 && source > 0 {
            (value / source as f32).ceil().clamp(1.0, 4.0) as usize
        } else {
            1
        }
    };
    [
        factor(physical_size.x, native[0]),
        factor(physical_size.y, native[1]),
    ]
}

/// Choose from the actual completed frame and snapped physical destination.
/// Integer source-axis scales need only nearest sampling. Corrected fractional
/// scales use a bounded sharp expansion, then linear sampling, so e.g. 512 dots
/// at 768 physical pixels do not alternate hard one/two-pixel column widths.
pub fn texture_sampling(physical_size: Vec2, native: [usize; 2]) -> TextureSampling {
    let whole_source_scale = |extent: f32, source: usize| {
        if !extent.is_finite() || extent <= 0.0 || source == 0 {
            return false;
        }
        let scale = extent / source as f32;
        let integer = scale.round();
        integer >= 1.0 && (extent - integer * source as f32).abs() < 0.01
    };
    if whole_source_scale(physical_size.x, native[0])
        && whole_source_scale(physical_size.y, native[1])
    {
        TextureSampling {
            factors: [1, 1],
            linear: false,
        }
    } else {
        TextureSampling {
            factors: sharp_factors(physical_size, native),
            linear: true,
        }
    }
}

pub fn scaled_rgb(
    width: usize,
    height: usize,
    rgb: &[u8],
    factors: [usize; 2],
) -> Option<egui::ColorImage> {
    if width == 0
        || height == 0
        || factors.iter().any(|&f| !(1..=4).contains(&f))
        || rgb.len() != width.checked_mul(height)?.checked_mul(3)?
    {
        return None;
    }
    let target_width = width.checked_mul(factors[0])?;
    let target_height = height.checked_mul(factors[1])?;
    let count = target_width.checked_mul(target_height)?;
    if count > 16 * 1024 * 1024 {
        return None;
    }
    let mut pixels = Vec::with_capacity(count);
    for row in rgb.chunks_exact(width * 3) {
        let start = pixels.len();
        for rgb in row.as_chunks::<3>().0 {
            let color = egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
            pixels.extend(std::iter::repeat_n(color, factors[0]));
        }
        let end = pixels.len();
        for _ in 1..factors[1] {
            pixels.extend_from_within(start..end);
        }
    }
    Some(egui::ColorImage::new([target_width, target_height], pixels))
}

pub fn scanlines(painter: &egui::Painter, rect: Rect, native_height: usize) {
    if native_height == 0 {
        return;
    }
    let pitch = rect.height() / native_height as f32;
    if pitch < 2.0 {
        return;
    }
    for line in 0..native_height {
        let y = rect.top() + (line as f32 + 0.75) * pitch;
        painter.line_segment(
            [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
            egui::Stroke::new((pitch * 0.16).max(0.5), egui::Color32::from_black_alpha(55)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fitted_and_integer_video_stay_centered_inside_the_viewport() {
        let available = Rect::from_min_size(egui::pos2(20.0, 40.0), egui::vec2(1000.0, 700.0));
        let integer = display_rect(available, [256, 192], true);
        assert_eq!(integer.size(), egui::vec2(768.0, 576.0));
        assert_eq!(integer.center(), available.center());
        assert!(available.contains_rect(integer));
        let fit = display_rect(available, [512, 212], false);
        assert!((fit.width() / fit.height() - 4.0 / 3.0).abs() < 0.001);
        assert!(available.contains_rect(fit));
        let tiny = display_rect(
            Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(50.0, 40.0)),
            [512, 424],
            true,
        );
        assert!(tiny.width() <= 50.0 && tiny.height() <= 40.0);
    }
}
