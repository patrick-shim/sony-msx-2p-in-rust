//! Beam-ordered framebuffer accumulation. Sealed rows never read newer VRAM.
//! Mixed-width lines are scaled to a common 512-dot canvas without losing their
//! palette or sprite state. Interlace retains the opposite field between seals.

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
    pub number: u64,
    pub field: bool,
}

pub struct FrameAccumulator {
    rows: Vec<Option<Vec<[u8; 3]>>>,
    geometry: [Option<(usize, usize)>; 2],
    writing_field: Option<usize>,
    interlaced: bool,
    completed: Option<Frame>,
}
impl Default for FrameAccumulator {
    fn default() -> Self {
        Self {
            rows: vec![None; 424],
            geometry: [None; 2],
            writing_field: None,
            interlaced: false,
            completed: None,
        }
    }
}
impl FrameAccumulator {
    pub fn record(
        &mut self,
        y: usize,
        field: bool,
        interlaced: bool,
        pixels: Vec<[u8; 3]>,
        display_lines: usize,
    ) {
        if y >= display_lines || display_lines > 212 || ![256, 512].contains(&pixels.len()) {
            return;
        }
        if self.interlaced != interlaced {
            self.rows.fill(None);
            self.geometry = [None; 2];
            self.writing_field = None;
            self.interlaced = interlaced;
        }
        let index = if interlaced { usize::from(field) } else { 0 };
        if self.writing_field != Some(index) {
            // The current field is being replaced; the opposite field is the
            // only history retained. Expire old tail rows before shorter fields.
            for row in (index..self.rows.len()).step_by(if interlaced { 2 } else { 1 }) {
                self.rows[row] = None;
            }
            self.geometry[index] = None;
            self.writing_field = Some(index);
        }
        let (width, lines) = self.geometry[index].unwrap_or((256, 192));
        self.geometry[index] = Some((width.max(pixels.len()), lines.max(display_lines)));
        let row = if interlaced {
            y * 2 + usize::from(field)
        } else {
            y
        };
        self.rows[row] = Some(pixels);
    }
    pub fn seal(&mut self, number: u64, field: bool, backdrop: [u8; 3]) {
        let width = self
            .geometry
            .iter()
            .flatten()
            .map(|&(width, _)| width)
            .max()
            .unwrap_or(256);
        let lines = self
            .geometry
            .iter()
            .flatten()
            .map(|&(_, lines)| lines)
            .max()
            .unwrap_or(192);
        let height = lines * if self.interlaced { 2 } else { 1 };
        let mut pixels = Vec::with_capacity(width * height * 3);
        for row in &self.rows[..height] {
            if let Some(row) = row {
                for x in 0..width {
                    pixels.extend_from_slice(&row[x * row.len() / width]);
                }
            } else {
                for _ in 0..width {
                    pixels.extend_from_slice(&backdrop);
                }
            }
        }
        self.completed = Some(Frame {
            width,
            height,
            pixels,
            number,
            field,
        });
        if !self.interlaced {
            self.rows.fill(None);
            self.geometry = [None; 2];
        }
        self.writing_field = None;
    }
    pub fn completed(&self) -> Option<&Frame> {
        self.completed.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prior_rows_survive_newer_palette_and_mixed_width_changes() {
        let mut frame = FrameAccumulator::default();
        frame.record(0, false, false, vec![[255, 0, 0]; 256], 192);
        frame.record(1, false, false, vec![[0, 0, 255]; 512], 192);
        frame.seal(1, false, [0, 0, 0]);
        let complete = frame.completed().unwrap();
        assert_eq!((complete.width, complete.height), (512, 192));
        assert_eq!(&complete.pixels[..1536], [255, 0, 0].repeat(512));
        assert_eq!(&complete.pixels[1536..3072], [0, 0, 255].repeat(512));
    }
    #[test]
    fn interlaced_fields_are_woven_without_overwriting_opposite_rows() {
        let mut frame = FrameAccumulator::default();
        frame.record(0, false, true, vec![[1, 2, 3]; 256], 212);
        frame.seal(1, false, [0; 3]);
        frame.record(0, true, true, vec![[4, 5, 6]; 256], 212);
        frame.seal(2, true, [0; 3]);
        let complete = frame.completed().unwrap();
        assert_eq!(complete.height, 424);
        assert_eq!(&complete.pixels[..3], &[1, 2, 3]);
        assert_eq!(&complete.pixels[256 * 3..256 * 3 + 3], &[4, 5, 6]);
    }
}

mod state;
