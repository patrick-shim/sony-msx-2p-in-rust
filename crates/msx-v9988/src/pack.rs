//! V9988 asset pack: `pack.json` plus sheet PNGs. A capture template is the
//! same format at scale 1, so a template folder is itself a valid pack.
use crate::image::RgbaImage;
use serde::{Deserialize, Serialize};
use sony_msx::devices::vdp::capture::{SpriteRef, TileRef};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

pub const FORMAT: u32 = 1;
pub const MAX_SCALE: u32 = 20;
pub const SHEET_COLUMNS: u32 = 16;
pub const SHEET_CELLS: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SheetKind {
    Tile,
    Sprite,
}
impl SheetKind {
    /// Native cell edge: tiles 8, sprites 16 (8-dot sprites use the top-left).
    pub fn cell(self) -> u32 {
        match self {
            Self::Tile => 8,
            Self::Sprite => 16,
        }
    }
    fn prefix(self) -> &'static str {
        match self {
            Self::Tile => "t",
            Self::Sprite => "s",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Match {
    /// Exact key first; also answer for the palette-free pattern key when
    /// no other cell claims it.
    #[default]
    Exact,
    /// Only the exact key (pattern fallback disabled for this cell).
    Strict,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CellSpec {
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern_key: Option<String>,
    /// Sprites: 8 or 16 dots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u8>,
    #[serde(default, rename = "match")]
    pub matching: Match,
    /// Capture statistics, informative only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_frame: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SheetSpec {
    pub kind: SheetKind,
    pub image: String,
    pub columns: u32,
    pub cells: Vec<CellSpec>,
    /// Optional grayscale height map with the same layout (black = 0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<String>,
    /// Optional emissive RGB map with the same layout (black = none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emissive: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lighting {
    pub enabled: bool,
    /// Light reaching surfaces facing away or in shadow, 0..1.
    pub ambient: f32,
    /// Direction toward the light: +x right, +y down the screen, +z out.
    pub direction: [f32; 3],
    pub color: [f32; 3],
    /// Height of white in a height map, in native pixels.
    pub height_scale: f32,
    /// Base height of sprites above the background plane, in native pixels.
    pub sprite_height: f32,
    /// Shadow darkness, 0..1.
    pub shadow: f32,
}
impl Default for Lighting {
    fn default() -> Self {
        Self {
            enabled: false,
            ambient: 0.55,
            direction: [-0.45, -0.6, 0.66],
            color: [1.0, 1.0, 1.0],
            height_scale: 4.0,
            sprite_height: 3.0,
            shadow: 0.55,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u32,
    pub name: String,
    #[serde(default)]
    pub author: String,
    /// Lowercase SHA-256 of each ROM this pack targets; empty = any.
    #[serde(default)]
    pub rom_sha256: Vec<String>,
    pub scale: u32,
    pub sheets: Vec<SheetSpec>,
    #[serde(default)]
    pub lighting: Lighting,
}

pub fn key_text(kind: SheetKind, key: u64) -> String {
    format!("{}:{key:016x}", kind.prefix())
}
pub fn parse_key(text: &str) -> Result<(SheetKind, u64), String> {
    let (prefix, hex) = text
        .split_once(':')
        .ok_or_else(|| format!("key {text:?} lacks a kind prefix"))?;
    let kind = match prefix {
        "t" => SheetKind::Tile,
        "s" => SheetKind::Sprite,
        _ => return Err(format!("key {text:?} has unknown kind {prefix:?}")),
    };
    if hex.len() != 16 {
        return Err(format!("key {text:?} must have 16 hex digits"));
    }
    let value = u64::from_str_radix(hex, 16).map_err(|e| format!("key {text:?}: {e}"))?;
    Ok((kind, value))
}

/// One replacement image, already cut from its sheet at pack scale.
#[derive(Clone, Debug)]
pub struct Slot {
    pub kind: SheetKind,
    /// Native edge in dots (8 or 16).
    pub size: u32,
    pub color: RgbaImage,
    pub height: Option<Vec<u8>>,
    pub emissive: Option<RgbaImage>,
}

#[derive(Clone, Debug)]
pub struct Pack {
    pub manifest: Manifest,
    pub root: PathBuf,
    pub slots: Vec<Slot>,
    tile_exact: HashMap<u64, u32>,
    tile_pattern: HashMap<u64, u32>,
    sprite_exact: HashMap<u64, u32>,
    sprite_pattern: HashMap<u64, u32>,
}

impl Pack {
    /// Load the pack at `path`: its folder, `pack.json` itself, or any
    /// folder or file inside the pack (such as `sheets`).
    pub fn load(path: &Path) -> Result<Self, String> {
        let root = path
            .ancestors()
            .take(3)
            .find(|dir| dir.join("pack.json").is_file())
            .ok_or_else(|| {
                format!(
                    "no pack.json in {} or its parent folders; choose the pack folder",
                    path.display()
                )
            })?;
        let text = fs::read_to_string(root.join("pack.json"))
            .map_err(|e| format!("{}: {e}", root.join("pack.json").display()))?;
        let manifest: Manifest =
            serde_json::from_str(&text).map_err(|e| format!("pack.json: {e}"))?;
        Self::from_manifest(manifest, root)
    }

    pub fn from_manifest(manifest: Manifest, root: &Path) -> Result<Self, String> {
        if manifest.format != FORMAT {
            return Err(format!("pack format {} is not {FORMAT}", manifest.format));
        }
        if !(1..=MAX_SCALE).contains(&manifest.scale) {
            return Err(format!(
                "scale {} is outside 1..={MAX_SCALE}",
                manifest.scale
            ));
        }
        let scale = manifest.scale;
        let mut pack = Self {
            root: root.to_path_buf(),
            slots: Vec::new(),
            tile_exact: HashMap::new(),
            tile_pattern: HashMap::new(),
            sprite_exact: HashMap::new(),
            sprite_pattern: HashMap::new(),
            manifest: manifest.clone(),
        };
        for sheet in &manifest.sheets {
            if sheet.columns == 0 {
                return Err(format!("{}: zero columns", sheet.image));
            }
            let edge = sheet.kind.cell() * scale;
            let rows = (sheet.cells.len() as u32).div_ceil(sheet.columns);
            let expected = (sheet.columns * edge, rows.max(1) * edge);
            let load = |name: &str| -> Result<RgbaImage, String> {
                let image = RgbaImage::load_png(&safe_join(root, name)?)?;
                if (image.width, image.height) != expected {
                    return Err(format!(
                        "{name}: {}x{} but {} cells x{scale} need {}x{}",
                        image.width,
                        image.height,
                        sheet.cells.len(),
                        expected.0,
                        expected.1
                    ));
                }
                Ok(image)
            };
            let color = load(&sheet.image)?;
            let height = sheet.height.as_deref().map(load).transpose()?;
            let emissive = sheet.emissive.as_deref().map(load).transpose()?;
            for (index, cell) in sheet.cells.iter().enumerate() {
                let (kind, exact) = parse_key(&cell.key)?;
                if kind != sheet.kind {
                    return Err(format!(
                        "{}: key {} on a {:?} sheet",
                        sheet.image, cell.key, sheet.kind
                    ));
                }
                let pattern = cell.pattern_key.as_deref().map(parse_key).transpose()?;
                let x = index as u32 % sheet.columns * edge;
                let y = index as u32 / sheet.columns * edge;
                let id = pack.slots.len() as u32;
                pack.slots.push(Slot {
                    kind,
                    size: sheet.kind.cell(),
                    color: color.crop(x, y, edge),
                    height: height
                        .as_ref()
                        .map(|h| h.crop(x, y, edge).pixels.iter().map(|p| p[0]).collect()),
                    emissive: emissive.as_ref().map(|e| e.crop(x, y, edge)),
                });
                let (exact_map, pattern_map) = match kind {
                    SheetKind::Tile => (&mut pack.tile_exact, &mut pack.tile_pattern),
                    SheetKind::Sprite => (&mut pack.sprite_exact, &mut pack.sprite_pattern),
                };
                exact_map.insert(exact, id);
                if let (Some((_, pattern)), Match::Exact) = (pattern, cell.matching) {
                    pattern_map.entry(pattern).or_insert(id);
                }
            }
        }
        Ok(pack)
    }

    pub fn scale(&self) -> u32 {
        self.manifest.scale
    }
    pub fn tile(&self, tile: &TileRef) -> Option<u32> {
        self.tile_exact
            .get(&tile.exact_key)
            .or_else(|| self.tile_pattern.get(&tile.pattern_key))
            .copied()
    }
    pub fn sprite(&self, sprite: &SpriteRef) -> Option<u32> {
        self.sprite_exact
            .get(&sprite.exact_key)
            .or_else(|| self.sprite_pattern.get(&sprite.pattern_key))
            .copied()
    }
    pub fn has_exact(&self, kind: SheetKind, key: u64) -> bool {
        match kind {
            SheetKind::Tile => self.tile_exact.contains_key(&key),
            SheetKind::Sprite => self.sprite_exact.contains_key(&key),
        }
    }
    pub fn slot(&self, id: u32) -> &Slot {
        &self.slots[id as usize]
    }
    /// Does this pack accept a ROM with this SHA-256?
    pub fn accepts_rom(&self, sha256: &str) -> bool {
        self.manifest.rom_sha256.is_empty()
            || self
                .manifest
                .rom_sha256
                .iter()
                .any(|hash| hash.eq_ignore_ascii_case(sha256))
    }
}

/// Resolve a manifest path inside the pack; refuse absolute paths and `..`.
pub fn safe_join(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let path = Path::new(relative);
    if path.is_absolute()
        || path
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return Err(format!(
            "{relative:?} must be a relative path inside the pack"
        ));
    }
    Ok(root.join(path))
}

pub fn rom_sha256(rom: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(rom)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
