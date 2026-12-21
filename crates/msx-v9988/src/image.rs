//! Minimal straight-alpha RGBA images and PNG I/O.
use std::{fs::File, io::BufWriter, path::Path};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<[u8; 4]>,
}

impl RgbaImage {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            pixels: vec![[0; 4]; width as usize * height as usize],
        }
    }
    pub fn get(&self, x: u32, y: u32) -> [u8; 4] {
        self.pixels[(y * self.width + x) as usize]
    }
    pub fn set(&mut self, x: u32, y: u32, pixel: [u8; 4]) {
        let index = (y * self.width + x) as usize;
        self.pixels[index] = pixel;
    }
    /// Copy `size`x`size` pixels from `(sx, sy)` of this image.
    pub fn crop(&self, sx: u32, sy: u32, size: u32) -> Self {
        let mut out = Self::new(size, size);
        for y in 0..size {
            for x in 0..size {
                out.set(x, y, self.get(sx + x, sy + y));
            }
        }
        out
    }
    pub fn blit(&mut self, source: &Self, dx: u32, dy: u32) {
        for y in 0..source.height {
            for x in 0..source.width {
                self.set(dx + x, dy + y, source.get(x, y));
            }
        }
    }

    pub fn load_png(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder
            .read_info()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let size = reader
            .output_buffer_size()
            .ok_or_else(|| format!("{}: image too large", path.display()))?;
        let mut buffer = vec![0; size];
        let info = reader
            .next_frame(&mut buffer)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let bytes = &buffer[..info.buffer_size()];
        let channels = match info.color_type {
            png::ColorType::Rgba => 4,
            png::ColorType::Rgb => 3,
            png::ColorType::GrayscaleAlpha => 2,
            png::ColorType::Grayscale => 1,
            png::ColorType::Indexed => {
                return Err(format!("{}: unexpanded palette", path.display()));
            }
        };
        let pixels = bytes
            .chunks_exact(channels)
            .map(|c| match channels {
                4 => [c[0], c[1], c[2], c[3]],
                3 => [c[0], c[1], c[2], 255],
                2 => [c[0], c[0], c[0], c[1]],
                _ => [c[0], c[0], c[0], 255],
            })
            .collect();
        Ok(Self {
            width: info.width,
            height: info.height,
            pixels,
        })
    }

    pub fn save_png(&self, path: &Path) -> Result<(), String> {
        let file = File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut encoder = png::Encoder::new(BufWriter::new(file), self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        writer
            .write_image_data(self.pixels.as_flattened())
            .map_err(|e| format!("{}: {e}", path.display()))
    }
}
