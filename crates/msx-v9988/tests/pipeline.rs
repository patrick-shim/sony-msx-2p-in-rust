//! Capture -> template -> draft pack -> composite, on a synthetic field.
use msx_v9988::{
    EnhancedFrame, LineCapture, SpriteRef, TileRef,
    collect::Template,
    compose::compose,
    pack::{Pack, SheetKind, key_text, parse_key, safe_join},
    upscale::{scale2x, upscale_template},
};
use sony_msx::devices::vdp::capture::{NO_OWNER, TileKind};
use std::path::PathBuf;

struct Scratch(PathBuf);
impl Scratch {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("msx-v9988-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const GREEN: [u8; 3] = [0, 255, 0];

/// 8 lines, 256 dots: tile A everywhere (red/blue stripes), one 8x8 sprite
/// (green) at x=16 on lines 2..6.
fn field() -> EnhancedFrame {
    let lines = (0..8u16)
        .map(|y| {
            let background: Vec<[u8; 3]> = (0..256)
                .map(|x| if x % 2 == 0 { RED } else { BLUE })
                .collect();
            let mut native = background.clone();
            let mut owner = vec![NO_OWNER; 256];
            let mut sprites = Vec::new();
            if (2..6).contains(&y) {
                for x in 16..24 {
                    native[x] = GREEN;
                    owner[x] = 0;
                }
                sprites.push(SpriteRef {
                    x: 16,
                    row: (y - 2) as u8,
                    row_sub: 0,
                    size: 8,
                    magnified: false,
                    index: 0,
                    combined: 0,
                    pattern_key: 0x5151,
                    exact_key: 0x5152,
                });
            }
            Some(LineCapture {
                line: y,
                width: 256,
                native,
                background,
                backdrop: [0; 3],
                tiles: (0..32)
                    .map(|c| TileRef {
                        x: c * 8,
                        row: y as u8,
                        kind: TileKind::Graphic3,
                        pattern_key: 0xa1,
                        exact_key: 0xa2,
                        pattern: [0; 8],
                        colors: [0; 8],
                    })
                    .collect(),
                sprites,
                owner,
                sprite_shift: 0,
                sprite_scale: 1,
                masked: false,
            })
        })
        .collect();
    EnhancedFrame {
        number: 7,
        interlaced: false,
        lines,
    }
}

#[test]
fn keys_round_trip_and_paths_stay_inside_the_pack() {
    let text = key_text(SheetKind::Sprite, 0x0123_4567_89ab_cdef);
    assert_eq!(text, "s:0123456789abcdef");
    assert_eq!(
        parse_key(&text).unwrap(),
        (SheetKind::Sprite, 0x0123_4567_89ab_cdef)
    );
    assert!(parse_key("x:00").is_err());
    let root = PathBuf::from("pack");
    assert!(safe_join(&root, "../secret.png").is_err());
    assert!(safe_join(&root, "/abs.png").is_err());
    assert!(safe_join(&root, "sheets/a.png").is_ok());
}

#[test]
fn template_records_unique_cells_with_their_screen_pixels() {
    let mut template = Template::new("test", None);
    template.observe(&field());
    template.observe(&field());
    assert_eq!(template.tile_count(), 1);
    assert_eq!(template.sprite_count(), 1);
    let tile = &template.tiles[&0xa2];
    assert_eq!(tile.seen, 2);
    assert_eq!(tile.image.get(0, 0), [255, 0, 0, 255]);
    assert_eq!(tile.image.get(1, 7), [0, 0, 255, 255]);
    let sprite = &template.sprites[&0x5152];
    assert_eq!(sprite.image.get(0, 0), [0, 255, 0, 255]);
    assert_eq!(sprite.image.get(0, 5)[3], 0, "row 5 never shown");
}

#[test]
fn compositing_without_a_pack_is_the_native_frame_enlarged() {
    let image = compose(&field(), None, 3, false);
    assert_eq!((image.width, image.height), (768, 24));
    for y in 0..24 {
        for x in 0..768 {
            let native = field().lines[y as usize / 3].as_ref().unwrap().native[x as usize / 3];
            assert_eq!(
                image.get(x, y),
                [native[0], native[1], native[2], 255],
                "{x},{y}"
            );
        }
    }
}

#[test]
fn draft_pack_replaces_cells_and_round_trips_through_files() {
    let scratch = Scratch::new("pipeline");
    let template_dir = scratch.0.join("template");
    let pack_dir = scratch.0.join("pack");
    let mut template = Template::new("test", Some("ab".repeat(32)));
    template.observe(&field());
    template.save(&template_dir).unwrap();
    let reloaded = Template::load(&template_dir).unwrap();
    assert_eq!(reloaded.tile_count(), 1);
    assert_eq!(reloaded.sprites[&0x5152].image.get(3, 1), [0, 255, 0, 255]);

    upscale_template(&template_dir, &pack_dir, 4, true).unwrap();
    let pack = Pack::load(&pack_dir).unwrap();
    // Choosing the sheets folder or pack.json itself finds the same pack.
    assert_eq!(
        Pack::load(&pack_dir.join("sheets")).unwrap().root,
        pack.root
    );
    assert_eq!(
        Pack::load(&pack_dir.join("pack.json")).unwrap().root,
        pack.root
    );
    let missing = Pack::load(&scratch.0.join("nothing")).unwrap_err();
    assert!(missing.contains("choose the pack folder"), "{missing}");
    assert_eq!(pack.scale(), 4);
    assert!(pack.accepts_rom(&"ab".repeat(32)));
    assert!(!pack.accepts_rom(&"cd".repeat(32)));
    assert!(pack.manifest.lighting.enabled);
    let image = compose(&field(), Some(&pack), 4, false);
    // The replaced sprite still shows green; the partly-unseen rows of the
    // HD sprite are transparent, so the background shows through there.
    let sprite = image.get(16 * 4 + 1, 2 * 4 + 1);
    let corner = image.get(0, 0);
    assert_eq!(sprite, [0, 255, 0, 255]);
    assert_eq!(corner, [255, 0, 0, 255]);
    // Height maps change shading; a flat pack with sprites on the ground
    // keeps colors exactly.
    let lit = compose(&field(), Some(&pack), 4, true);
    assert_ne!(lit.pixels, image.pixels);
    let flat_dir = scratch.0.join("flat");
    upscale_template(&template_dir, &flat_dir, 4, false).unwrap();
    let mut flat = Pack::load(&flat_dir).unwrap();
    flat.manifest.lighting.enabled = true;
    flat.manifest.lighting.sprite_height = 0.0;
    let flat_lit = compose(&field(), Some(&flat), 4, true);
    assert_eq!(
        flat_lit.pixels,
        compose(&field(), Some(&flat), 4, false).pixels
    );
}

#[test]
fn a_wrong_sized_sheet_is_rejected_not_stretched() {
    let scratch = Scratch::new("badsize");
    let mut template = Template::new("test", None);
    template.observe(&field());
    template.save(&scratch.0).unwrap();
    let text = std::fs::read_to_string(scratch.0.join("pack.json")).unwrap();
    std::fs::write(
        scratch.0.join("pack.json"),
        text.replace("\"scale\": 1", "\"scale\": 2"),
    )
    .unwrap();
    let error = Pack::load(&scratch.0).unwrap_err();
    assert!(error.contains("need"), "{error}");
}

#[test]
fn scale2x_rounds_diagonal_steps() {
    let mut image = msx_v9988::image::RgbaImage::new(2, 2);
    let on = [255, 255, 255, 255];
    image.set(0, 0, on);
    image.set(1, 1, on);
    let out = scale2x(&image);
    // EPX fills the inner corners of the step and trims the outer ones.
    assert_eq!(out.get(2, 1), on, "diagonal gap closes");
    assert_eq!(out.get(1, 2), on, "diagonal gap closes");
    assert_eq!(out.get(0, 0), on);
    assert_eq!(out.get(1, 1), [0, 0, 0, 0], "outer corner is trimmed");
}
