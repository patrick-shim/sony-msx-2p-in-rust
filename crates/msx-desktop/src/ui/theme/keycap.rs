//! One physical key profile for transport, media and dialog actions.
//! The well and hit rectangle stay fixed while the face and its legend travel.
use super::*;
use egui::{Mesh, Painter, Rect, Response, StrokeKind, Ui, pos2, vec2};

#[derive(Clone, Copy)]
pub(in crate::ui) enum Finish {
    Charcoal,
    Pause,
    Silver,
    Engaged,
    Danger,
}

impl Finish {
    fn material(self, hot: bool, pressed: bool) -> (Color32, Color32, Color32) {
        let (base, hover, down, rim, ink) = match self {
            Self::Charcoal => (CONTROL, HOVER, PRESSED, Color32::from_gray(26), TEXT),
            Self::Danger => (CONTROL, HOVER, PRESSED, Color32::from_gray(26), RED_TEXT),
            Self::Pause => (
                ACCENT,
                Color32::from_rgb(255, 206, 103),
                Color32::from_rgb(228, 149, 35),
                Color32::from_rgb(145, 77, 12),
                BG,
            ),
            Self::Silver => (
                SILVER,
                TEXT,
                Color32::from_gray(184),
                Color32::from_rgb(118, 113, 105),
                BG,
            ),
            Self::Engaged => (
                SELECTED,
                Color32::from_rgb(103, 78, 39),
                PRESSED,
                Color32::from_rgb(57, 43, 23),
                ACCENT,
            ),
        };
        (
            if pressed {
                down
            } else if hot {
                hover
            } else {
                base
            },
            rim,
            ink,
        )
    }
}

/// A shallow concave face, with a polished upper lip and a broad light band
/// over the near edge. The strips share vertices and follow the rounded ends.
fn surface(p: &Painter, r: Rect, radius: f32, down: bool, bright: bool) {
    let mut mesh = Mesh::default();
    // Light plastic needs shadow in the hollow for the profile to read.
    let stops: [(f32, i16); 7] = if bright {
        [
            (0., 165),
            (0.08, 86),
            (0.25, 20),
            (0.58, -21),
            (0.79, -7),
            (0.92, 44),
            (1., -42),
        ]
    } else {
        [
            (0., 76),
            (0.06, 45),
            (0.22, 17),
            (0.48, 0),
            (0.76, 5),
            (0.93, 22),
            (1., 8),
        ]
    };
    for (i, (f, opacity)) in stops.into_iter().enumerate() {
        let h = r.height() * f;
        let d = (radius - h.min(r.height() - h)).max(0.);
        let margin = radius - (radius * radius - d * d).max(0.).sqrt();
        let alpha = (if down { opacity / 3 } else { opacity }).unsigned_abs() as u8;
        let color = if opacity < 0 {
            Color32::from_black_alpha(alpha)
        } else {
            Color32::from_white_alpha(alpha)
        };
        mesh.colored_vertex(pos2(r.left() + margin, r.top() + h), color);
        mesh.colored_vertex(pos2(r.right() - margin, r.top() + h), color);
        if i > 0 {
            let v = i as u32 * 2;
            mesh.add_triangle(v - 2, v - 1, v);
            mesh.add_triangle(v, v - 1, v + 1);
        }
    }
    p.add(mesh);
}

pub(in crate::ui) fn paint(
    ui: &Ui,
    response: &Response,
    finish: Finish,
    radius: u8,
) -> (Rect, Color32) {
    let r = response.rect;
    let pressed = response.is_pointer_button_down_on();
    let hot = response.hovered() || response.has_focus();
    let (base, rim, ink) = finish.material(hot, pressed);
    let p = ui.painter();
    let travel = if pressed {
        2.4
    } else if matches!(finish, Finish::Engaged) {
        1.4
    } else {
        0.
    };
    let face = Rect::from_min_max(
        r.min + vec2(1.5, 0.5 + travel),
        r.max - vec2(1.5, 4. - travel),
    );
    // Moulded socket, exposed front wall, then the moving top.
    let well = r.expand(1.);
    p.rect_filled(
        well.translate(vec2(0., 0.8)),
        radius + 2,
        Color32::from_white_alpha(38),
    );
    p.rect_filled(well, radius + 2, Color32::from_rgb(7, 7, 8));
    p.rect_filled(r.shrink(0.6), radius + 1, rim);
    p.rect_filled(face, radius, base);
    surface(
        p,
        face.shrink(0.5),
        radius as f32,
        pressed,
        matches!(finish, Finish::Pause | Finish::Silver),
    );
    let edge = if pressed {
        25
    } else if hot {
        118
    } else {
        53
    };
    p.rect_stroke(
        face,
        radius,
        Stroke::new(0.8_f32, Color32::from_white_alpha(edge)),
        StrokeKind::Inside,
    );
    p.hline(
        face.x_range().shrink(radius as f32),
        face.top() + 1.,
        Stroke::new(
            0.8_f32,
            Color32::from_white_alpha(if pressed { 25 } else { 100 }),
        ),
    );
    if matches!(finish, Finish::Engaged) {
        p.hline(
            egui::Rangef::new(face.center().x - 6., face.center().x + 6.),
            face.bottom() - 1.5,
            Stroke::new(1.4_f32, ACCENT),
        );
    }
    if response.has_focus() {
        p.rect_stroke(
            r.expand(1.),
            radius + 2,
            Stroke::new(1.0_f32, FOCUS),
            StrokeKind::Outside,
        );
    }
    (face, ink)
}

pub(super) fn label(ui: &mut Ui, caption: &str, width: f32, finish: Finish) -> Response {
    let (_, response) = ui.allocate_exact_size(vec2(width, BUTTON_HEIGHT), egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), caption)
    });
    if ui.is_rect_visible(response.rect) {
        let (face, ink) = paint(ui, &response, finish, CONTROL_RADIUS);
        let font = egui::TextStyle::Button.resolve(ui.style());
        let mut job = egui::text::LayoutJob::simple_singleline(caption.into(), font, ink);
        job.wrap.max_width = (face.width() - 5.).max(1.);
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        let galley = ui.painter().layout_job(job);
        let origin = face.center() - galley.size() * 0.5;
        ui.painter().galley(origin, galley, ink);
    }
    response
}
