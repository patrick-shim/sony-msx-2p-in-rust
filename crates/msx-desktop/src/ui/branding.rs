//! Embedded original MSX wordmark; texture ownership stays in egui's context.
use super::theme;
mod fascia;
use egui::{Align2, Color32, FontId, Rect, Sense, TextureHandle, TextureOptions, Ui};
pub(super) use fascia::fascia;

const LOGO: &[u8] = include_bytes!("../../assets/branding/msx-logo.png");
const SONY_LOGO: &[u8] = include_bytes!("../../assets/branding/sony-logo.png");
const APP_ICON: &[u8] = include_bytes!("../../assets/branding/msx-studio-256.png");

#[cfg(test)]
fn decoded_logo() -> egui::IconData {
    eframe::icon_data::from_png_bytes(LOGO).expect("embedded MSX logo is valid PNG")
}

/// The same square artwork is embedded in the window, executable and installer.
pub(super) fn icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(APP_ICON).expect("embedded MSX Studio icon is valid PNG")
}

fn texture(ui: &Ui, name: &'static str, bytes: &[u8]) -> TextureHandle {
    let id = egui::Id::new(name);
    if let Some(texture) = ui.ctx().data(|data| data.get_temp::<TextureHandle>(id)) {
        return texture;
    }
    let icon = eframe::icon_data::from_png_bytes(bytes).expect("embedded wordmark is valid PNG");
    let mut image = egui::ColorImage::from_rgba_unmultiplied(
        [icon.width as usize, icon.height as usize],
        &icon.rgba,
    );
    // The supplied white MSX mark includes a black matte. Use the lettering
    // as coverage so it prints on the same fascia as the Sony mark.
    if name == "original_msx_wordmark" {
        for pixel in &mut image.pixels {
            *pixel = Color32::from_white_alpha(pixel.r());
        }
    }
    let texture = ui.ctx().load_texture(name, image, TextureOptions::LINEAR);
    ui.ctx()
        .data_mut(|data| data.insert_temp(id, texture.clone()));
    texture
}

pub(super) fn logo(ui: &Ui, rect: Rect) {
    ui.painter().image(
        texture(ui, "original_msx_wordmark", LOGO).id(),
        rect,
        Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
        Color32::WHITE,
    );
}

pub(super) fn identity(ui: &mut Ui) {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(167.0, 36.0), Sense::hover());
    let painter = ui.painter();
    let sony_rect = Rect::from_min_size(
        rect.left_top() + egui::vec2(0.0, 2.0),
        egui::vec2(78.0, 78.0 * 61.0 / 330.0),
    );
    painter.image(
        texture(ui, "original_sony_wordmark", SONY_LOGO).id(),
        sony_rect,
        Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
        Color32::WHITE,
    );
    painter.text(
        rect.left_bottom() - egui::vec2(0.0, 1.0),
        Align2::LEFT_BOTTOM,
        "HB-F1XV · MSX2+",
        FontId::monospace(10.0),
        theme::MUTED,
    );
    logo(
        ui,
        Rect::from_min_size(
            rect.left_top() + egui::vec2(96.0, 3.0),
            egui::vec2(70.0, 70.0 * 137.0 / 330.0),
        ),
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Image, true, "Sony HB-F1XV MSX2+")
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sony_wordmark_preserves_its_original_wide_transparent_asset() {
        let image = eframe::icon_data::from_png_bytes(SONY_LOGO).unwrap();
        assert_eq!((image.width, image.height), (330, 61));
        assert_eq!(image.rgba.len(), 330 * 61 * 4);
        let pixels = image.rgba.as_chunks::<4>().0;
        assert!(pixels.iter().any(|pixel| pixel[3] == 0));
        assert!(
            pixels
                .iter()
                .any(|pixel| pixel[3] == 255 && pixel[..3] == [255, 255, 255])
        );
    }
    #[test]
    fn original_wordmark_decodes_with_nonempty_alpha_and_wide_aspect() {
        let icon = decoded_logo();
        assert_eq!((icon.width, icon.height), (330, 137));
        assert_eq!(icon.rgba.len(), 330 * 137 * 4);
        assert!(
            icon.rgba
                .as_chunks::<4>()
                .0
                .iter()
                .any(|pixel| pixel[3] != 0)
        );
        assert!(
            icon.rgba
                .as_chunks::<4>()
                .0
                .iter()
                .any(|pixel| pixel[..3] == [255, 255, 255])
        );
    }

    #[test]
    fn window_icon_matches_the_largest_native_icon_and_has_transparent_corners() {
        let icon = icon();
        assert_eq!((icon.width, icon.height), (256, 256));
        assert_eq!(icon.rgba.len(), 256 * 256 * 4);
        assert_eq!(icon.rgba[3], 0);
        let ico = include_bytes!("../../assets/branding/msx-studio.ico");
        assert_eq!(&ico[..6], &[0, 0, 1, 0, 7, 0]);
        for (index, size) in [16u16, 24, 32, 48, 64, 128, 256].into_iter().enumerate() {
            let entry = &ico[6 + index * 16..6 + (index + 1) * 16];
            assert_eq!(
                if entry[0] == 0 {
                    256
                } else {
                    u16::from(entry[0])
                },
                size
            );
            let length = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
            let offset = u32::from_le_bytes(entry[12..16].try_into().unwrap()) as usize;
            let frame = eframe::icon_data::from_png_bytes(&ico[offset..offset + length]).unwrap();
            assert_eq!(
                (frame.width, frame.height),
                (u32::from(size), u32::from(size))
            );
            if size == 256 {
                assert_eq!(frame.rgba, icon.rgba);
            }
        }
        assert!(
            icon.rgba
                .as_chunks::<4>()
                .0
                .iter()
                .any(|pixel| pixel[0] > 220 && pixel[1] > 220 && pixel[2] > 220)
        );
    }
}
