//! Printed model badge and vent slots, drawn in points for HiDPI displays.
use super::*;
use egui::{Shape, Stroke, pos2, vec2};

pub(in crate::ui) fn fascia(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 42.), Sense::hover());
    let painter = ui.painter();
    let x = rect.left() + 20.;
    let y = rect.center().y;
    for slot in 0..24 {
        let at = x + slot as f32 * 6.;
        let vent = Rect::from_min_size(pos2(at, y - 8.), vec2(3., 16.));
        painter.rect_filled(vent.translate(vec2(0., 1.)), 1, theme::LINE);
        painter.rect_filled(vent, 1, theme::BG);
    }
    let origin = rect.right_center() - vec2(97., 10.);
    let ink = theme::SILVER;
    painter.text(
        origin + vec2(0., 10.),
        Align2::LEFT_CENTER,
        "F1",
        FontId::proportional(18.),
        ink,
    );
    let at = |(x, y)| origin + vec2(x, y);
    let stripe = |a, b| {
        let points = [at(a), at(a) + vec2(7., 0.), at(b) + vec2(7., 0.), at(b)];
        painter.add(Shape::convex_polygon(points.to_vec(), ink, Stroke::NONE));
    };
    stripe((21., 0.), (38., 20.));
    stripe((38., 0.), (21., 20.));
    stripe((44., 0.), (57., 20.));
    stripe((68., 0.), (57., 20.));
    for i in 0..3 {
        let d = i as f32 * 2.;
        let pen = Stroke::new(1.0_f32, ink);
        painter.line_segment([at((24. + d, 18.)), at((18. + d, 23. - d * 0.25))], pen);
        painter.line_segment([at((69. + d, 2.)), at((72. + d, -2. - d * 0.25))], pen);
    }
}
