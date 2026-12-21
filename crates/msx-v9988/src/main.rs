//! `msx-v9988`: capture templates, draft upscales, pack checks and previews.
use msx_v9988::{
    collect::Template,
    compose::compose,
    headless::{self, KeyHold, Run},
    image::RgbaImage,
    pack::{Pack, SheetKind, rom_sha256},
    upscale::upscale_template,
};
use std::{collections::BTreeSet, path::PathBuf, process::ExitCode};

const HELP: &str = "MSX 3D Studio V9988 tools

msx-v9988 capture --bios-dir DIR --rom GAME.rom --out TEMPLATE_DIR
                  [--frames 3600] [--mapper Konami] [--hold 600-606:space]...
    Run the game headless and add every tile/sprite seen to a scale-1
    template (pack.json + sheets). Existing templates are extended.
msx-v9988 upscale --template DIR --out PACK_DIR [--scale 4] [--heights luma]
    Draft pack: Scale2x per cell (then nearest). Redraw these by hand.
    --heights luma drafts height maps from brightness and turns lighting on.
msx-v9988 check --pack DIR [--template DIR] [--rom GAME.rom]
    Validate a pack and report coverage of a template's keys.
msx-v9988 render --bios-dir DIR --rom GAME.rom --out frame.png
                 [--pack DIR] [--scale 4] [--frames 600] [--light]
                 [--mapper Konami] [--hold ...]
    Composite the last frame with the reference compositor.
msx-v9988 rom-scan --rom FILE --out sheet.png [--bpp 1|4]
    View raw ROM bytes as tiles (reference only; no keys).

Templates and sheets contain the game's own graphics: keep them private.";

fn main() -> ExitCode {
    match run(std::env::args().skip(1).collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

struct Args {
    values: Vec<(String, String)>,
    flags: BTreeSet<String>,
}
impl Args {
    fn parse(items: &[String]) -> Result<Self, String> {
        let mut values = Vec::new();
        let mut flags = BTreeSet::new();
        let mut iter = items.iter();
        while let Some(item) = iter.next() {
            let Some(name) = item.strip_prefix("--") else {
                return Err(format!("unexpected argument {item:?}"));
            };
            if name == "light" {
                flags.insert(name.to_string());
                continue;
            }
            let value = iter
                .next()
                .ok_or_else(|| format!("--{name} needs a value"))?;
            values.push((name.to_string(), value.clone()));
        }
        Ok(Self { values, flags })
    }
    fn get(&self, name: &str) -> Option<&str> {
        self.values
            .iter()
            .rev()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
    fn need(&self, name: &str) -> Result<&str, String> {
        self.get(name)
            .ok_or_else(|| format!("--{name} is required"))
    }
    fn number(&self, name: &str, default: u64) -> Result<u64, String> {
        self.get(name).map_or(Ok(default), |v| {
            v.parse().map_err(|_| format!("--{name} must be a number"))
        })
    }
    fn all(&self, name: &str) -> impl Iterator<Item = &str> {
        self.values
            .iter()
            .filter(move |(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
    fn check(&self, allowed: &[&str]) -> Result<(), String> {
        for (name, _) in &self.values {
            if !allowed.contains(&name.as_str()) {
                return Err(format!("unknown option --{name}"));
            }
        }
        Ok(())
    }
}

fn holds(args: &Args) -> Result<Vec<KeyHold>, String> {
    args.all("hold").map(headless::parse_hold).collect()
}

fn mapper(args: &Args) -> Result<Option<sony_msx::devices::cartridge::MapperKind>, String> {
    args.get("mapper")
        .map(|name| {
            headless::mapper_by_name(name).ok_or_else(|| format!("unknown mapper {name:?}"))
        })
        .transpose()
}

fn read(path: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("{path}: {e}"))
}

fn run(items: Vec<String>) -> Result<(), String> {
    let Some((command, rest)) = items.split_first() else {
        println!("{HELP}");
        return Ok(());
    };
    let args = Args::parse(rest)?;
    match command.as_str() {
        "capture" => {
            args.check(&["bios-dir", "rom", "out", "frames", "mapper", "hold"])?;
            let rom = read(args.need("rom")?)?;
            let out = PathBuf::from(args.need("out")?);
            let sha = rom_sha256(&rom);
            let mut template = if out.join("pack.json").exists() {
                Template::load(&out)?
            } else {
                let name = PathBuf::from(args.need("rom")?)
                    .file_stem()
                    .map_or("capture".into(), |s| s.to_string_lossy().into_owned());
                Template::new(&name, Some(sha.clone()))
            };
            if !template.rom_sha256.is_empty() && !template.rom_sha256.contains(&sha) {
                return Err("template was captured from a different ROM".into());
            }
            let (tiles, sprites) = (template.tile_count(), template.sprite_count());
            headless::run(
                Run {
                    bios: args.need("bios-dir")?.as_ref(),
                    rom,
                    mapper: mapper(&args)?,
                    frames: args.number("frames", 3600)?,
                    holds: holds(&args)?,
                },
                |frame| template.observe(frame),
            )?;
            template.save(&out)?;
            println!(
                "template {}: {} tiles (+{}), {} sprites (+{})",
                out.display(),
                template.tile_count(),
                template.tile_count() - tiles,
                template.sprite_count(),
                template.sprite_count() - sprites
            );
        }
        "upscale" => {
            args.check(&["template", "out", "scale", "heights"])?;
            let heights = match args.get("heights") {
                None | Some("none") => false,
                Some("luma") => true,
                Some(other) => return Err(format!("--heights {other:?}: use luma or none")),
            };
            let manifest = upscale_template(
                args.need("template")?.as_ref(),
                args.need("out")?.as_ref(),
                args.number("scale", 4)? as u32,
                heights,
            )?;
            println!("draft pack {} at x{}", args.need("out")?, manifest.scale);
        }
        "check" => {
            args.check(&["pack", "template", "rom"])?;
            let pack = Pack::load(args.need("pack")?.as_ref())?;
            println!(
                "pack {:?}: scale x{}, {} images, lighting {}",
                pack.manifest.name,
                pack.scale(),
                pack.slots.len(),
                if pack.manifest.lighting.enabled {
                    "on"
                } else {
                    "off"
                }
            );
            if let Some(rom) = args.get("rom") {
                let sha = rom_sha256(&read(rom)?);
                if !pack.accepts_rom(&sha) {
                    return Err(format!("pack does not target this ROM ({sha})"));
                }
                println!("ROM accepted");
            }
            if let Some(template) = args.get("template") {
                let template = Template::load(template.as_ref())?;
                let tiles = template
                    .tiles
                    .keys()
                    .filter(|k| pack.has_exact(SheetKind::Tile, **k))
                    .count();
                let sprites = template
                    .sprites
                    .keys()
                    .filter(|k| pack.has_exact(SheetKind::Sprite, **k))
                    .count();
                println!(
                    "coverage: tiles {tiles}/{} , sprites {sprites}/{}",
                    template.tile_count(),
                    template.sprite_count()
                );
            }
        }
        "render" => {
            args.check(&[
                "bios-dir", "rom", "out", "pack", "scale", "frames", "mapper", "hold",
            ])?;
            let pack = args
                .get("pack")
                .map(|p| Pack::load(p.as_ref()))
                .transpose()?;
            let mut last = None;
            headless::run(
                Run {
                    bios: args.need("bios-dir")?.as_ref(),
                    rom: read(args.need("rom")?)?,
                    mapper: mapper(&args)?,
                    frames: args.number("frames", 600)?,
                    holds: holds(&args)?,
                },
                |frame| last = Some(frame.clone()),
            )?;
            let frame = last.ok_or("no frame was completed")?;
            let scale = args.number("scale", 4)?.clamp(1, 20) as u32;
            compose(&frame, pack.as_ref(), scale, args.flags.contains("light"))
                .save_png(args.need("out")?.as_ref())?;
            println!("wrote {}", args.need("out")?);
        }
        "rom-scan" => {
            args.check(&["rom", "out", "bpp"])?;
            let rom = read(args.need("rom")?)?;
            let bpp = args.number("bpp", 1)?;
            let image = rom_scan(&rom, bpp)?;
            image.save_png(args.need("out")?.as_ref())?;
            println!(
                "wrote {} ({}x{})",
                args.need("out")?,
                image.width,
                image.height
            );
        }
        "help" | "--help" | "-h" => println!("{HELP}"),
        other => return Err(format!("unknown command {other:?}\n\n{HELP}")),
    }
    Ok(())
}

/// Raw view: 1 bpp = 8 bytes per 8x8 tile (G1/G2 patterns), 4 bpp = 32 bytes
/// per 8x8 tile (packed SCREEN 5 rows). 32 tiles per row, grayscale.
fn rom_scan(rom: &[u8], bpp: u64) -> Result<RgbaImage, String> {
    let bytes_per_tile = match bpp {
        1 => 8,
        4 => 32,
        _ => return Err("--bpp must be 1 or 4".into()),
    };
    let tiles = rom.len().div_ceil(bytes_per_tile) as u32;
    let rows = tiles.div_ceil(32).max(1);
    let mut image = RgbaImage::new(32 * 8, rows * 8);
    for tile in 0..tiles {
        let base = tile as usize * bytes_per_tile;
        let (tx, ty) = (tile % 32 * 8, tile / 32 * 8);
        for y in 0..8u32 {
            for x in 0..8u32 {
                let value = if bpp == 1 {
                    let byte = rom.get(base + y as usize).copied().unwrap_or(0);
                    if byte & (0x80 >> x) != 0 { 255 } else { 0 }
                } else {
                    let byte = rom
                        .get(base + y as usize * 4 + x as usize / 2)
                        .copied()
                        .unwrap_or(0);
                    let nibble = if x % 2 == 0 { byte >> 4 } else { byte & 15 };
                    nibble * 17
                };
                image.set(tx + x, ty + y, [value, value, value, 255]);
            }
        }
    }
    Ok(image)
}
