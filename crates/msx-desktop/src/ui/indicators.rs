//! Compact status lenses. Callers supply real state; this module neither
//! polls devices nor invents activity. Blink phase changes only the drawing,
//! while hover and accessibility consistently describe the state as blinking.
use super::theme;
use egui::{Color32, FontId, Response, Sense, Stroke, Ui, Vec2, WidgetInfo, WidgetType};
use std::time::Duration;

const HEIGHT: f32 = 20.0;
const LENS_SIZE: Vec2 = Vec2::new(10., 4.);
const BLINK_PERIOD: f64 = 1.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum LedState {
    #[default]
    Off,
    On,
    Blink,
}

impl From<bool> for LedState {
    fn from(active: bool) -> Self {
        if active { Self::On } else { Self::Off }
    }
}

impl LedState {
    fn description(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::On => "on",
            Self::Blink => "blinking",
        }
    }

    /// A fixed half-period duty cycle makes screenshots and headless tests
    /// reproducible. Invalid host timestamps safely render a dark blink lens.
    fn lit_at(self, seconds: f64) -> bool {
        match self {
            Self::Off => false,
            Self::On => true,
            Self::Blink => {
                seconds.is_finite() && seconds.rem_euclid(BLINK_PERIOD) < BLINK_PERIOD / 2.0
            }
        }
    }
}

/// Draw a 20-pixel-high lens and short static label, such as PWR, RUN, PAUSE,
/// FDD, WP, DIRTY, KEYS, AUDIO, CAPS, KANA, REC, ERR or PAD1/PAD2.
/// The returned hover response is read-only, rather than a disguised button.
pub(super) fn led(
    ui: &mut Ui,
    label: &str,
    state: LedState,
    color: Color32,
    tooltip: &str,
) -> Response {
    let time = ui.input(|input| input.time);
    let lit = state.lit_at(time);
    let text_color = if state == LedState::Off {
        theme::MUTED
    } else {
        theme::TEXT
    };
    let text = ui
        .painter()
        .layout_no_wrap(label.to_owned(), FontId::monospace(10.0), text_color);
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(20.0 + text.size().x, HEIGHT), Sense::hover());
    let status = format!("{label}: {}", state.description());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, ui.is_enabled(), &status));

    if ui.is_rect_visible(rect) {
        let center = egui::pos2(rect.left() + 8.0, rect.center().y);
        let painter = ui.painter();
        // The original front panel has small rectangular lamps under smoked plastic.
        let lens = egui::Rect::from_center_size(center, LENS_SIZE);
        painter.rect(
            lens.expand(2.),
            2,
            theme::BG,
            Stroke::new(0.7_f32, theme::LINE),
            egui::StrokeKind::Inside,
        );
        if lit {
            painter.rect_filled(lens.expand(3.), 3, color.gamma_multiply(0.12));
        }
        painter.rect_filled(lens, 1, if lit { color } else { Color32::from_gray(48) });
        if lit {
            painter.hline(
                lens.x_range(),
                center.y - 1.,
                Stroke::new(1.0_f32, Color32::from_white_alpha(100)),
            );
        }
        painter.galley(
            egui::pos2(rect.left() + 18.0, rect.center().y - text.size().y / 2.0),
            text,
            text_color,
        );
        if state == LedState::Blink && time.is_finite() {
            let phase = time.rem_euclid(BLINK_PERIOD);
            let edge = if phase < BLINK_PERIOD / 2.0 {
                BLINK_PERIOD / 2.0
            } else {
                BLINK_PERIOD
            };
            ui.ctx()
                .request_repaint_after(Duration::from_secs_f64((edge - phase).max(0.001)));
        }
    }

    response.on_hover_text(if tooltip.is_empty() {
        status
    } else {
        format!("{status}\n{tooltip}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{CentralPanel, Context, RawInput, Rect, epaint::Shape};

    #[test]
    fn blink_changes_only_at_the_fixed_half_period_edges() {
        for (time, expected) in [
            (0.0, true),
            (0.499_999, true),
            (0.5, false),
            (0.999_999, false),
            (1.0, true),
            (1.5, false),
            (1234.25, true),
            (-0.25, false),
            (-0.75, true),
        ] {
            assert_eq!(LedState::Blink.lit_at(time), expected, "time={time}");
        }
        for time in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(!LedState::Blink.lit_at(time));
            assert!(!LedState::Off.lit_at(time));
            assert!(LedState::On.lit_at(time));
        }
        assert_eq!(LedState::from(false), LedState::Off);
        assert_eq!(LedState::from(true), LedState::On);
    }

    fn paint(state: LedState, time: f64) -> (egui::FullOutput, Rect, bool) {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let mut bounds = Rect::NOTHING;
        let mut clickable = true;
        let output = ctx.run(
            RawInput {
                time: Some(time),
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(320.0, 80.0),
                )),
                ..RawInput::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    let response = led(ui, "FDD", state, Color32::GREEN, "Drive transfer activity");
                    bounds = response.rect;
                    clickable = response.sense.senses_click();
                });
            },
        );
        (output, bounds, clickable)
    }

    fn lens_color(output: &egui::FullOutput) -> Color32 {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                Shape::Rect(lens) if lens.rect.size() == LENS_SIZE => Some(lens.fill),
                _ => None,
            })
            .expect("LED lens must be painted")
    }

    #[test]
    fn headless_paint_is_compact_read_only_and_has_distinct_off_on_lenses() {
        let (off, off_rect, off_clickable) = paint(LedState::Off, 0.0);
        let (on, on_rect, on_clickable) = paint(LedState::On, 0.0);
        assert_eq!(off_rect.height(), HEIGHT);
        assert_eq!(on_rect, off_rect);
        assert!(on_rect.width() < 50.0);
        assert!(!off_clickable && !on_clickable);
        assert_ne!(lens_color(&off), lens_color(&on));
        assert_eq!(lens_color(&on), Color32::GREEN);
        assert!(
            on.shapes.len() > off.shapes.len(),
            "only lit lenses have halos"
        );
        assert!(
            on.shapes.iter().any(
                |shape| matches!(&shape.shape, Shape::Text(text) if text.galley.text() == "FDD")
            )
        );
        assert_eq!(lens_color(&paint(LedState::Blink, 0.0).0), lens_color(&on));
        assert_eq!(lens_color(&paint(LedState::Blink, 0.5).0), lens_color(&off));
    }

    #[test]
    fn accessibility_names_include_state_and_blink_remains_blinking_in_dark_phase() {
        for (state, time, expected) in [
            (LedState::Off, 0.0, "FDD: off"),
            (LedState::On, 0.0, "FDD: on"),
            (LedState::Blink, 0.0, "FDD: blinking"),
            (LedState::Blink, 0.5, "FDD: blinking"),
        ] {
            let output = paint(state, time).0;
            let tree = output
                .platform_output
                .accesskit_update
                .expect("accessibility output enabled");
            assert!(
                tree.nodes
                    .iter()
                    .any(|(_, node)| node.value() == Some(expected)),
                "missing {expected}"
            );
        }
    }
}
