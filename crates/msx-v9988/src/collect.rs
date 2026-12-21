//! Capture collector: turns captured fields into a scale-1 template pack
//! whose sheets show each unique tile and sprite as it appeared on screen.
use crate::{
    image::RgbaImage,
    pack::{
        CellSpec, FORMAT, Lighting, Manifest, Match, Pack, SHEET_CELLS, SHEET_COLUMNS, SheetKind,
        SheetSpec, key_text, parse_key,
    },
};
use sony_msx::devices::vdp::capture::{EnhancedFrame, LineCapture, NO_OWNER};
use std::{collections::BTreeMap, fs, path::Path};

#[derive(Clone, Debug)]
pub struct Item {
    pub pattern_key: u64,
    /// Sprites: 8 or 16. Tiles: 8.
    pub size: u8,
    /// Native pixels seen so far; alpha 0 marks a dot not yet observed.
    pub image: RgbaImage,
    pub first_frame: u64,
    pub seen: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Template {
    pub name: String,
    pub rom_sha256: Vec<String>,
    /// Keyed by exact key, in first-seen order (frame, then key).
    pub tiles: BTreeMap<u64, Item>,
    pub sprites: BTreeMap<u64, Item>,
    order: BTreeMap<(SheetKind, u64), (u64, u64)>,
}

impl Template {
    pub fn new(name: &str, rom_sha256: Option<String>) -> Self {
        Self {
            name: name.to_string(),
            rom_sha256: rom_sha256.into_iter().collect(),
            ..Self::default()
        }
    }

    pub fn observe(&mut self, frame: &EnhancedFrame) {
        let mut tiles_this_frame = std::collections::BTreeSet::new();
        let mut sprites_this_frame = std::collections::BTreeSet::new();
        for line in frame.lines.iter().flatten() {
            for tile in &line.tiles {
                let item = self.tiles.entry(tile.exact_key).or_insert_with(|| Item {
                    pattern_key: tile.pattern_key,
                    size: 8,
                    image: RgbaImage::new(8, 8),
                    first_frame: frame.number,
                    seen: 0,
                });
                if tiles_this_frame.insert(tile.exact_key) {
                    item.seen += 1;
                }
                let next = self.order.len() as u64;
                self.order
                    .entry((SheetKind::Tile, tile.exact_key))
                    .or_insert((frame.number, next));
                for dx in 0..8i32 {
                    let x = i32::from(tile.x) + dx;
                    if let Some(pixel) =
                        usize::try_from(x).ok().and_then(|x| line.background.get(x))
                        && !masked(line, x as usize)
                    {
                        item.image
                            .set(dx as u32, u32::from(tile.row), opaque(*pixel));
                    }
                }
            }
            for (index, sprite) in line.sprites.iter().enumerate() {
                let size = u32::from(sprite.size);
                let item = self
                    .sprites
                    .entry(sprite.exact_key)
                    .or_insert_with(|| Item {
                        pattern_key: sprite.pattern_key,
                        size: sprite.size,
                        image: RgbaImage::new(size, size),
                        first_frame: frame.number,
                        seen: 0,
                    });
                if sprites_this_frame.insert(sprite.exact_key) {
                    item.seen += 1;
                }
                let next = self.order.len() as u64;
                self.order
                    .entry((SheetKind::Sprite, sprite.exact_key))
                    .or_insert((frame.number, next));
                let magnify = if sprite.magnified { 2 } else { 1 };
                for dot in 0..size {
                    let plane = i32::from(sprite.x) + (dot * magnify) as i32;
                    let Ok(plane) = usize::try_from(plane) else {
                        continue;
                    };
                    if plane >= 256 || line.owner[plane] != index as u8 {
                        continue;
                    }
                    let x =
                        plane as i32 * i32::from(line.sprite_scale) + i32::from(line.sprite_shift);
                    if let Some(pixel) = usize::try_from(x).ok().and_then(|x| line.native.get(x)) {
                        item.image.set(dot, u32::from(sprite.row), opaque(*pixel));
                    }
                }
                debug_assert!(
                    line.owner
                        .iter()
                        .all(|&o| o == NO_OWNER || (o as usize) < line.sprites.len())
                );
            }
        }
    }

    pub fn tile_count(&self) -> usize {
        self.tiles.len()
    }
    pub fn sprite_count(&self) -> usize {
        self.sprites.len()
    }

    fn ordered(&self, kind: SheetKind) -> Vec<(u64, &Item)> {
        let map = match kind {
            SheetKind::Tile => &self.tiles,
            SheetKind::Sprite => &self.sprites,
        };
        let mut items: Vec<_> = map.iter().map(|(&key, item)| (key, item)).collect();
        items.sort_by_key(|(key, item)| {
            self.order
                .get(&(kind, *key))
                .copied()
                .unwrap_or((item.first_frame, u64::MAX))
        });
        items
    }

    /// Write `pack.json` and sheets (scale 1) into `dir`, replacing its
    /// previous template files.
    pub fn save(&self, dir: &Path) -> Result<Manifest, String> {
        fs::create_dir_all(dir.join("sheets")).map_err(|e| format!("{}: {e}", dir.display()))?;
        let mut sheets = Vec::new();
        for kind in [SheetKind::Tile, SheetKind::Sprite] {
            let items = self.ordered(kind);
            for (number, chunk) in items.chunks(SHEET_CELLS).enumerate() {
                let edge = kind.cell();
                let rows = (chunk.len() as u32).div_ceil(SHEET_COLUMNS);
                let mut image = RgbaImage::new(SHEET_COLUMNS * edge, rows * edge);
                let mut cells = Vec::new();
                for (index, (key, item)) in chunk.iter().enumerate() {
                    let x = index as u32 % SHEET_COLUMNS * edge;
                    let y = index as u32 / SHEET_COLUMNS * edge;
                    image.blit(&item.image, x, y);
                    cells.push(CellSpec {
                        key: key_text(kind, *key),
                        pattern_key: Some(key_text(kind, item.pattern_key)),
                        size: (kind == SheetKind::Sprite).then_some(item.size),
                        matching: Match::Exact,
                        first_frame: Some(item.first_frame),
                        seen: Some(item.seen),
                    });
                }
                let name = format!(
                    "sheets/{}_{number:03}.png",
                    match kind {
                        SheetKind::Tile => "tiles",
                        SheetKind::Sprite => "sprites",
                    }
                );
                image.save_png(&dir.join(&name))?;
                sheets.push(SheetSpec {
                    kind,
                    image: name,
                    columns: SHEET_COLUMNS,
                    cells,
                    height: None,
                    emissive: None,
                });
            }
        }
        let manifest = Manifest {
            format: FORMAT,
            name: self.name.clone(),
            author: String::new(),
            rom_sha256: self.rom_sha256.clone(),
            scale: 1,
            sheets,
            lighting: Lighting::default(),
        };
        let text = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
        fs::write(dir.join("pack.json"), text + "\n")
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(manifest)
    }

    /// Resume a template written by `save`, so capture sessions accumulate.
    pub fn load(dir: &Path) -> Result<Self, String> {
        let pack = Pack::load(dir)?;
        if pack.scale() != 1 {
            return Err(format!(
                "{} is a scale-{} pack, not a capture template",
                dir.display(),
                pack.scale()
            ));
        }
        let mut template = Self::new(&pack.manifest.name, None);
        template.rom_sha256 = pack.manifest.rom_sha256.clone();
        let mut slot = 0usize;
        for sheet in &pack.manifest.sheets {
            for cell in &sheet.cells {
                let (kind, key) = parse_key(&cell.key)?;
                let pattern_key = match &cell.pattern_key {
                    Some(text) => parse_key(text)?.1,
                    None => key,
                };
                let size = cell.size.unwrap_or(kind.cell() as u8);
                let image = pack.slots[slot].color.crop(0, 0, u32::from(size));
                let item = Item {
                    pattern_key,
                    size,
                    image,
                    first_frame: cell.first_frame.unwrap_or(0),
                    seen: cell.seen.unwrap_or(0),
                };
                template
                    .order
                    .insert((kind, key), (item.first_frame, template.order.len() as u64));
                match kind {
                    SheetKind::Tile => template.tiles.insert(key, item),
                    SheetKind::Sprite => template.sprites.insert(key, item),
                };
                slot += 1;
            }
        }
        Ok(template)
    }
}

fn opaque(pixel: [u8; 3]) -> [u8; 4] {
    [pixel[0], pixel[1], pixel[2], 255]
}

fn masked(line: &LineCapture, x: usize) -> bool {
    line.masked && x < 8 * usize::from(line.sprite_scale)
}
