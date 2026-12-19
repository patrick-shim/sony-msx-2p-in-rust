//! Optional system-font fallback keeps Unicode media paths and device names
//! readable. Fonts are read at startup, never redistributed or required to boot.
use std::{fs::File, io::Read, path::PathBuf};

pub fn install(ctx: &egui::Context) {
    let candidates: Vec<PathBuf> = if cfg!(windows) {
        std::env::var_os("WINDIR")
            .map(PathBuf::from)
            .into_iter()
            .map(|root| root.join("Fonts/malgun.ttf"))
            .collect()
    } else if cfg!(target_os = "macos") {
        vec![PathBuf::from("/System/Library/Fonts/AppleGothic.ttf")]
    } else {
        vec![PathBuf::from(
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        )]
    };
    for path in candidates {
        let Ok(file) = File::open(path) else {
            continue;
        };
        let Ok(metadata) = file.metadata() else {
            continue;
        };
        if metadata.len() == 0 || metadata.len() > 32 * 1024 * 1024 {
            continue;
        }
        let mut bytes = Vec::new();
        if file
            .take(metadata.len() + 1)
            .read_to_end(&mut bytes)
            .is_err()
            || bytes.len() as u64 != metadata.len()
        {
            continue;
        }
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert(
            "native-cjk".into(),
            egui::FontData::from_owned(bytes).into(),
        );
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            fonts
                .families
                .entry(family)
                .or_default()
                .push("native-cjk".into());
        }
        ctx.set_fonts(fonts);
        break;
    }
}
