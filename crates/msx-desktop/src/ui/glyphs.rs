//! Resolution-independent symbols. Controls keep text names in the accessibility tree.
use super::theme;
use egui::{Color32, Pos2, Rect, Response, Sense, Shape, Stroke, Ui, Vec2, vec2};

#[derive(Clone, Copy)]
pub(super) enum Icon {
    Power,
    Play,
    Pause,
    Step,
    Restart,
    Sound,
    Silent,
    Settings,
    Library,
    Save,
    Camera,
    Keyboard,
    Expand,
}

impl Icon {
    pub fn paint(self, painter: &egui::Painter, center: Pos2, color: Color32) {
        let point = |(x, y)| center + vec2(x, y);
        let stroke = Stroke::new(1.55_f32, color);
        let path = |points: &[(f32, f32)]| {
            painter.add(Shape::line(
                points.iter().copied().map(point).collect(),
                stroke,
            ));
        };
        let line = |a, b| path(&[a, b]);
        let outline = |w, h| {
            painter.rect_stroke(
                Rect::from_center_size(center, vec2(w, h)),
                2,
                stroke,
                egui::StrokeKind::Middle,
            );
        };
        match self {
            Self::Restart => {
                painter.circle_filled(center, 8.5, Color32::from_gray(14));
                painter.circle_filled(center, 7.4, Color32::from_rgb(137, 44, 30));
                painter.circle_filled(center - vec2(0., 1.), 6.7, theme::RED);
                painter.circle_stroke(
                    center - vec2(0., 1.),
                    6.1,
                    Stroke::new(0.8_f32, theme::RED_TEXT),
                );
                painter.line_segment(
                    [center - vec2(3., 5.), center - vec2(0., 6.)],
                    Stroke::new(1.2_f32, Color32::from_white_alpha(135)),
                );
            }
            Self::Power => {
                let sweep = 2.58;
                let points = (0..=28)
                    .map(|i| {
                        let angle = sweep * (i as f32 / 14.0 - 1.0);
                        center + vec2(angle.sin(), angle.cos()) * 6.5
                    })
                    .collect();
                painter.add(Shape::line(points, stroke));
                line((0., -8.), (0., 0.));
            }
            Self::Play | Self::Step => {
                let x = if matches!(self, Self::Step) {
                    line((6., -6.), (6., 6.));
                    -1.5
                } else {
                    0.0
                };
                painter.add(Shape::convex_polygon(
                    vec![
                        point((x - 4., -6.)),
                        point((x + 5., 0.)),
                        point((x - 4., 6.)),
                    ],
                    color,
                    Stroke::NONE,
                ));
            }
            Self::Pause => {
                for x in [-3.0, 3.0] {
                    painter.rect_filled(
                        Rect::from_center_size(point((x, 0.)), vec2(3.4, 12.)),
                        1,
                        color,
                    );
                }
            }
            Self::Sound | Self::Silent => {
                path(&[
                    (-7., -2.),
                    (-4., -2.),
                    (0., -6.),
                    (0., 6.),
                    (-4., 2.),
                    (-7., 2.),
                    (-7., -2.),
                ]);
                if matches!(self, Self::Sound) {
                    path(&[(3., -3.), (4., 0.), (3., 3.)]);
                    path(&[(5., -5.), (7., -2.), (7., 2.), (5., 5.)]);
                } else {
                    line((3., -2.), (7., 2.));
                    line((3., 2.), (7., -2.));
                }
            }
            Self::Settings => {
                for (x, y) in [(-3., -5.), (3., 0.), (-2., 5.)] {
                    line((-7., y), (x - 2., y));
                    line((x + 2., y), (7., y));
                    painter.circle_stroke(point((x, y)), 1.8, stroke);
                }
            }
            Self::Library => {
                for x in [-6., -2.] {
                    line((x, -6.), (x, 6.));
                }
                path(&[(1., -5.), (4., -6.), (7., 5.), (4., 6.), (1., -5.)]);
            }
            Self::Save => {
                path(&[
                    (-7., -7.),
                    (4., -7.),
                    (7., -4.),
                    (7., 7.),
                    (-7., 7.),
                    (-7., -7.),
                ]);
                path(&[(-4., 7.), (-4., 1.), (4., 1.), (4., 7.)]);
                path(&[(-4., -7.), (-4., -3.), (2., -3.), (2., -7.)]);
            }
            Self::Camera => {
                outline(15., 10.);
                path(&[(-4., -5.), (-2., -7.), (2., -7.), (4., -5.)]);
                painter.circle_stroke(center, 2.7, stroke);
            }
            Self::Keyboard => {
                outline(16., 11.);
                for x in [-5., -2., 1., 4.] {
                    painter.circle_filled(point((x, -2.)), 0.9, color);
                }
                line((-4., 2.), (4., 2.));
            }
            Self::Expand => {
                for x in [-1., 1.] {
                    for y in [-1., 1.] {
                        path(&[(x * 3., y * 7.), (x * 7., y * 7.), (x * 7., y * 3.)]);
                    }
                }
            }
        }
    }

    pub fn button(
        self,
        ui: &mut Ui,
        label: &str,
        width: f32,
        enabled: bool,
        style: Style,
    ) -> Response {
        ui.add_enabled_ui(enabled, |ui| {
            let (_, response) = ui.allocate_exact_size(Vec2::new(width, 32.), Sense::click());
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
            });
            use theme::keycap::{Finish, paint};
            let material = match style {
                Style::Primary => Finish::Pause,
                Style::Standard => Finish::Charcoal,
                Style::Lit => Finish::Engaged,
                Style::Silver => Finish::Silver,
            };
            let radius = if matches!(self, Self::Play | Self::Pause) {
                10
            } else {
                5
            };
            let painter = ui.painter();
            let (rect, ink) = paint(ui, &response, material, radius);
            if width <= 40. {
                self.paint(painter, rect.center(), ink);
            } else {
                let text =
                    painter.layout_no_wrap(label.into(), egui::FontId::proportional(13.), ink);
                let anchor = rect.center() - vec2((text.size().x + 6.) / 2., 0.);
                self.paint(painter, anchor, ink);
                painter.galley(anchor + vec2(14., -text.size().y / 2.), text, ink);
            }
            response
        })
        .inner
    }
}

pub(super) enum Style {
    Primary,
    Silver,
    Standard,
    Lit,
}
