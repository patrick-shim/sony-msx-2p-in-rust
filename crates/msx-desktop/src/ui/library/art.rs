//! Resolution-independent media illustrations drawn on a 64-unit grid.
use super::{MediaKind, theme};
use egui::{Color32, Painter, Rect, Stroke, pos2};

pub(in crate::ui) fn media(painter: &Painter, bounds: Rect, kind: MediaKind) {
    let scale = bounds.width().min(bounds.height()) / 64.0;
    let center = bounds.center();
    let point = |x: f32, y: f32| pos2(center.x + (x - 32.0) * scale, center.y + (y - 32.0) * scale);
    let block = |x, y, w, h, r: f32, color| {
        painter.rect_filled(
            Rect::from_min_max(point(x, y), point(x + w, y + h)),
            r * scale,
            color,
        );
    };
    let silver = theme::SILVER;
    let ink = theme::BG;
    let shell = Color32::from_gray(82);
    let edge = Color32::from_gray(123);

    match kind {
        MediaKind::Disk => {
            block(6.0, 5.0, 52.0, 54.0, 4.0, edge);
            block(6.0, 7.0, 52.0, 52.0, 4.0, shell);
            block(15.0, 5.0, 31.0, 22.0, 2.0, ink);
            block(19.0, 5.0, 27.0, 21.0, 1.5, silver);
            block(35.0, 8.0, 7.0, 15.0, 1.0, theme::CARD);
            block(14.0, 32.0, 36.0, 27.0, 2.0, silver);
            block(14.0, 32.0, 36.0, 6.0, 1.0, theme::AMBER);
            for x in [8.0, 52.0] {
                block(x, 52.0, 4.0, 4.0, 0.0, ink);
            }
            if scale >= 0.6 {
                for y in [43.0, 48.0, 53.0] {
                    block(18.0, y, 28.0, 1.0, 0.0, edge);
                }
            }
        }
        MediaKind::Rom => {
            block(2.0, 9.0, 60.0, 46.0, 5.0, edge);
            block(2.0, 11.0, 60.0, 46.0, 5.0, shell);
            block(9.0, 15.0, 46.0, 27.0, 2.0, ink);
            block(9.0, 35.0, 46.0, 7.0, 1.0, silver);
            block(11.0, 50.0, 42.0, 7.0, 1.0, ink);
            for i in 0..9 {
                block(14.0 + i as f32 * 4.25, 52.0, 2.0, 5.0, 0.0, theme::AMBER);
            }
            for x in [18.0, 27.0, 36.0] {
                painter.line_segment(
                    [point(x, 31.0), point(x + 9.0, 21.0)],
                    Stroke::new(4.0 * scale, silver),
                );
            }
        }
    }
}
