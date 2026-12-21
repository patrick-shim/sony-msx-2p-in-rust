//! Draft packs from a capture template: Scale2x (EPX) for doublings, then
//! nearest neighbour for any remaining factor. Each sheet cell is scaled on
//! its own so neighbouring tiles never bleed into each other.
use crate::{
    image::RgbaImage,
    pack::{Manifest, Pack, SheetSpec, safe_join},
};
use std::{fs, path::Path};

/// One Scale2x pass over a whole image (edges clamp).
pub fn scale2x(source: &RgbaImage) -> RgbaImage {
    let (w, h) = (source.width, source.height);
    let mut out = RgbaImage::new(w * 2, h * 2);
    let at = |x: i64, y: i64| {
        source.get(
            x.clamp(0, i64::from(w) - 1) as u32,
            y.clamp(0, i64::from(h) - 1) as u32,
        )
    };
    for y in 0..h {
        for x in 0..w {
            let (xi, yi) = (i64::from(x), i64::from(y));
            let p = at(xi, yi);
            let a = at(xi, yi - 1);
            let b = at(xi + 1, yi);
            let c = at(xi - 1, yi);
            let d = at(xi, yi + 1);
            let e0 = if c == a && c != d && a != b { a } else { p };
            let e1 = if a == b && a != c && b != d { b } else { p };
            let e2 = if d == c && d != b && c != a { c } else { p };
            let e3 = if b == d && b != a && d != c { d } else { p };
            out.set(2 * x, 2 * y, e0);
            out.set(2 * x + 1, 2 * y, e1);
            out.set(2 * x, 2 * y + 1, e2);
            out.set(2 * x + 1, 2 * y + 1, e3);
        }
    }
    out
}

pub fn nearest(source: &RgbaImage, factor: u32) -> RgbaImage {
    let mut out = RgbaImage::new(source.width * factor, source.height * factor);
    for y in 0..out.height {
        for x in 0..out.width {
            out.set(x, y, source.get(x / factor, y / factor));
        }
    }
    out
}

/// Scale one cell image by `factor` using Scale2x while the factor is even.
pub fn upscale_cell(cell: &RgbaImage, factor: u32) -> RgbaImage {
    let mut image = cell.clone();
    let mut remaining = factor;
    while remaining.is_multiple_of(2) && remaining > 1 {
        image = scale2x(&image);
        remaining /= 2;
    }
    if remaining > 1 {
        image = nearest(&image, remaining);
    }
    image
}

/// Write a scale-`factor` draft pack built from the template in `template`.
/// Draft height map from luminance: brighter dots stand higher. A starting
/// point for hand-painted height maps, not a substitute.
pub fn luma_height(color: &RgbaImage) -> RgbaImage {
    let mut out = RgbaImage::new(color.width, color.height);
    for (target, source) in out.pixels.iter_mut().zip(&color.pixels) {
        let luma =
            (u32::from(source[0]) * 299 + u32::from(source[1]) * 587 + u32::from(source[2]) * 114)
                / 1000;
        let value = (luma * u32::from(source[3]) / 255) as u8;
        *target = [value, value, value, 255];
    }
    out
}

/// Write a scale-`factor` draft pack built from the template in `template`;
/// with `heights`, also draft luminance height maps and enable lighting.
pub fn upscale_template(
    template: &Path,
    out: &Path,
    factor: u32,
    heights: bool,
) -> Result<Manifest, String> {
    let pack = Pack::load(template)?;
    if pack.scale() != 1 {
        return Err("upscale expects a scale-1 capture template".into());
    }
    if !(2..=crate::pack::MAX_SCALE).contains(&factor) {
        return Err(format!("scale must be 2..={}", crate::pack::MAX_SCALE));
    }
    fs::create_dir_all(out.join("sheets")).map_err(|e| format!("{}: {e}", out.display()))?;
    let mut manifest = pack.manifest.clone();
    manifest.scale = factor;
    manifest.name = format!("{} (x{factor} draft)", pack.manifest.name);
    let mut slot = 0usize;
    let mut sheets: Vec<SheetSpec> = Vec::new();
    for sheet in &pack.manifest.sheets {
        let edge = sheet.kind.cell() * factor;
        let rows = (sheet.cells.len() as u32).div_ceil(sheet.columns).max(1);
        let mut image = RgbaImage::new(sheet.columns * edge, rows * edge);
        for index in 0..sheet.cells.len() {
            let cell = upscale_cell(&pack.slots[slot].color, factor);
            image.blit(
                &cell,
                index as u32 % sheet.columns * edge,
                index as u32 / sheet.columns * edge,
            );
            slot += 1;
        }
        image.save_png(&safe_join(out, &sheet.image)?)?;
        let mut spec = sheet.clone();
        spec.height = None;
        spec.emissive = None;
        if heights {
            let name = sheet.image.trim_end_matches(".png").to_string() + "_height.png";
            luma_height(&image).save_png(&safe_join(out, &name)?)?;
            spec.height = Some(name);
        }
        sheets.push(spec);
    }
    manifest.sheets = sheets;
    manifest.lighting.enabled = heights;
    let text = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
    fs::write(out.join("pack.json"), text + "\n").map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(manifest)
}
