pub(super) mod keycap;
use egui::{Color32, FontId, RichText, Stroke, TextStyle};
use keycap::Finish;

// Restrained casework and printed legends echo the HB-F1XV's charcoal shell,
// silver lettering and red disk-drive marking. LEDs retain their own colors.
pub const BG: Color32 = Color32::from_rgb(16, 15, 15);
pub const PANEL: Color32 = Color32::from_rgb(32, 31, 31);
pub const CARD: Color32 = Color32::from_rgb(42, 41, 41);
pub const CONTROL: Color32 = Color32::from_rgb(55, 54, 54);
pub const LINE: Color32 = Color32::from_rgb(76, 74, 72);
pub const TEXT: Color32 = Color32::from_rgb(248, 246, 239);
pub const MUTED: Color32 = Color32::from_rgb(194, 190, 182);
pub const SILVER: Color32 = Color32::from_rgb(225, 222, 215);
pub const AMBER: Color32 = Color32::from_rgb(255, 194, 86);
pub const SELECTED: Color32 = Color32::from_rgb(84, 65, 35);
pub const POWER_LAMP: Color32 = Color32::from_rgb(128, 232, 127);
pub const ACCENT: Color32 = Color32::from_rgb(255, 188, 66);
pub const BLUE: Color32 = Color32::from_rgb(203, 212, 234);
pub const RED: Color32 = Color32::from_rgb(255, 95, 74);
/// Small text needs more luminance than the saturated physical red lamp.
pub const RED_TEXT: Color32 = Color32::from_rgb(255, 159, 148);
pub const BUTTON_HEIGHT: f32 = 28.0;
pub const CONSOLE_WIDTH: f32 = 1400.0;
pub const CARD_RADIUS: u8 = 7;
const CONTROL_RADIUS: u8 = 4;
const HOVER: Color32 = Color32::from_rgb(76, 74, 73);
const PRESSED: Color32 = Color32::from_rgb(42, 40, 38);
const FOCUS: Color32 = Color32::from_rgb(255, 204, 114);

pub fn icon() -> egui::IconData {
    super::branding::icon()
}

pub fn install(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    style.visuals = egui::Visuals::dark();
    style.visuals.panel_fill = PANEL;
    style.visuals.window_fill = PANEL;
    style.visuals.window_corner_radius = egui::CornerRadius::same(CARD_RADIUS);
    style.visuals.window_stroke = Stroke::new(1.0_f32, LINE);
    style.visuals.extreme_bg_color = BG;
    style.visuals.faint_bg_color = CARD;
    style.visuals.override_text_color = Some(TEXT);
    style.visuals.selection.bg_fill = SELECTED;
    style.visuals.hyperlink_color = AMBER;
    style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, LINE);
    style.visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, SILVER);
    style.visuals.widgets.noninteractive.bg_fill = CARD;
    style.visuals.widgets.noninteractive.weak_bg_fill = CARD;
    style.visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    for (visuals, fill, border) in [
        (&mut style.visuals.widgets.inactive, CONTROL, LINE),
        (
            &mut style.visuals.widgets.hovered,
            HOVER,
            Color32::from_rgb(139, 135, 128),
        ),
        (&mut style.visuals.widgets.active, PRESSED, FOCUS),
        (&mut style.visuals.widgets.open, PRESSED, FOCUS),
    ] {
        visuals.bg_fill = fill;
        visuals.weak_bg_fill = fill;
        visuals.bg_stroke = Stroke::new(1.0_f32, border);
        visuals.corner_radius = egui::CornerRadius::same(CONTROL_RADIUS);
    }
    style.spacing.item_spacing = egui::vec2(6.0, 4.0);
    style.spacing.button_padding = egui::vec2(7.0, 4.0);
    style.spacing.interact_size.y = BUTTON_HEIGHT;
    style
        .text_styles
        .insert(TextStyle::Body, FontId::proportional(13.0));
    style
        .text_styles
        .insert(TextStyle::Button, FontId::proportional(12.0));
    style
        .text_styles
        .insert(TextStyle::Small, FontId::proportional(11.0));
    style
        .text_styles
        .insert(TextStyle::Heading, FontId::proportional(20.0));
    style
        .text_styles
        .insert(TextStyle::Monospace, FontId::monospace(12.0));
    ctx.set_style(style);
}
pub fn eyebrow(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).small().strong().color(MUTED));
}
pub fn muted(ui: &mut egui::Ui, text: impl Into<String>) {
    ui.label(RichText::new(text).color(MUTED));
}
pub fn card() -> egui::Frame {
    egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0_f32, LINE))
        .corner_radius(CARD_RADIUS)
        .inner_margin(12)
}
/// Tool sections occupy the pane width even when their first row is short.
pub fn full_card<R>(
    ui: &mut egui::Ui,
    contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    card().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 6.0;
        contents(ui)
    })
}
pub fn action(ui: &mut egui::Ui, label: &str, primary: bool) -> egui::Response {
    let finish = if primary {
        Finish::Pause
    } else {
        Finish::Charcoal
    };
    fitted_action(ui, label, finish)
}

pub fn destructive_action(ui: &mut egui::Ui, label: &str) -> egui::Response {
    fitted_action(ui, label, Finish::Danger)
}

fn fitted_action(ui: &mut egui::Ui, label: &str, finish: Finish) -> egui::Response {
    let font = TextStyle::Button.resolve(ui.style());
    let width = ui
        .painter()
        .layout_no_wrap(label.into(), font, TEXT)
        .size()
        .x
        + 24.;
    keycap::label(ui, label, width.min(ui.max_rect().width().max(48.)), finish)
}

pub fn switch(ui: &mut egui::Ui, label: &str, width: f32, engaged: bool) -> egui::Response {
    keycap::label(
        ui,
        label,
        width,
        if engaged {
            Finish::Engaged
        } else {
            Finish::Charcoal
        },
    )
}

pub fn section_title(ui: &mut egui::Ui, title: &str) {
    ui.label(RichText::new(title).size(15.0).strong().color(TEXT));
}

/// Common dimensions keep controls aligned, including disabled media actions.
pub fn button(
    ui: &mut egui::Ui,
    label: &str,
    width: f32,
    enabled: bool,
    primary: bool,
) -> egui::Response {
    let finish = if primary {
        Finish::Pause
    } else {
        Finish::Charcoal
    };
    ui.add_enabled_ui(enabled, |ui| keycap::label(ui, label, width, finish))
        .inner
}

/// Console rows stay together on wide monitors rather than drifting to edges.
pub fn centered<R>(
    ui: &mut egui::Ui,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    let available = ui.available_rect_before_wrap();
    let width = available.width().min(CONSOLE_WIDTH);
    let rect = egui::Rect::from_min_size(
        egui::pos2(available.center().x - width / 2.0, available.top()),
        egui::vec2(width, available.height()),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), add_contents)
}

pub fn vertical_rule(ui: &mut egui::Ui, height: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(7.0, height), egui::Sense::hover());
    ui.painter()
        .vline(rect.center().x, rect.y_range(), Stroke::new(1.0_f32, LINE));
}

#[cfg(test)]
mod tests {
    use super::*;
    fn luminance(color: Color32) -> f64 {
        let linear = |channel: u8| {
            let value = f64::from(channel) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.r()) + 0.7152 * linear(color.g()) + 0.0722 * linear(color.b())
    }
    #[test]
    fn small_text_palette_exceeds_four_point_five_contrast_on_console_surfaces() {
        // WCAG relative-luminance calculation; lamps deliberately use a
        // separate saturated color, rather than reducing text readability.
        for foreground in [TEXT, MUTED, SILVER, AMBER, RED_TEXT] {
            for background in [BG, PANEL, CARD, CONTROL] {
                let contrast = (luminance(foreground) + 0.05) / (luminance(background) + 0.05);
                assert!(
                    contrast >= 4.5,
                    "{foreground:?} on {background:?}: {contrast}"
                );
            }
        }
    }
    #[test]
    fn buttons_render_distinct_hover_press_and_focus_states_with_consistent_primary_roles() {
        fn paint(
            ctx: &egui::Context,
            primary: bool,
            dialog: bool,
            events: Vec<egui::Event>,
        ) -> (egui::FullOutput, egui::Response) {
            let mut response = None;
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(320.0, 120.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        response = Some(if dialog {
                            action(ui, "Continue", primary)
                        } else {
                            button(ui, "Continue", 96.0, true, primary)
                        });
                    });
                },
            );
            (output, response.unwrap())
        }
        fn fill(output: &egui::FullOutput, rect: egui::Rect) -> Color32 {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::epaint::Shape::Rect(background)
                        if background.rect.contains(rect.center())
                            && (background.rect.height() - (BUTTON_HEIGHT - 4.5)).abs() < 0.1
                            && background.fill.a() != 0 =>
                    {
                        Some(background.fill)
                    }
                    _ => None,
                })
                .expect("actual painted button background")
        }
        for dialog in [false, true] {
            for primary in [false, true] {
                let ctx = egui::Context::default();
                install(&ctx);
                let mut idle = paint(&ctx, primary, dialog, Vec::new());
                for _ in 0..2 {
                    idle = paint(&ctx, primary, dialog, Vec::new());
                }
                let idle_fill = fill(&idle.0, idle.1.rect);
                assert_eq!(idle_fill, if primary { ACCENT } else { CONTROL });
                let hover = paint(
                    &ctx,
                    primary,
                    dialog,
                    vec![egui::Event::PointerMoved(idle.1.rect.center())],
                );
                assert!(hover.1.hovered());
                let hover_fill = fill(&hover.0, hover.1.rect);
                assert_ne!(
                    idle_fill, hover_fill,
                    "fixed fill must not hide hover feedback"
                );
                let pressed = paint(
                    &ctx,
                    primary,
                    dialog,
                    vec![egui::Event::PointerButton {
                        pos: idle.1.rect.center(),
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
                let press_fill = fill(&pressed.0, pressed.1.rect);
                assert!(pressed.1.is_pointer_button_down_on());
                assert_ne!(hover_fill, press_fill);
                let baseline = |output: &egui::FullOutput| {
                    output
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::epaint::Shape::Text(t) if t.galley.text() == "Continue" => {
                                Some(t.pos.y)
                            }
                            _ => None,
                        })
                        .unwrap()
                };
                assert_eq!(pressed.1.rect, idle.1.rect, "socket must not shift");
                assert!(
                    baseline(&pressed.0) - baseline(&idle.0) >= 2.,
                    "legend travels with the keycap"
                );
                for surface in [idle_fill, hover_fill, press_fill] {
                    let foreground = if primary { BG } else { TEXT };
                    let (high, low) = if primary {
                        (luminance(surface), luminance(foreground))
                    } else {
                        (luminance(foreground), luminance(surface))
                    };
                    assert!((high + 0.05) / (low + 0.05) >= 4.5);
                }
                let _ = paint(
                    &ctx,
                    primary,
                    dialog,
                    vec![egui::Event::PointerButton {
                        pos: idle.1.rect.center(),
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
                ctx.memory_mut(|memory| memory.request_focus(idle.1.id));
                let focused = paint(
                    &ctx,
                    primary,
                    dialog,
                    vec![egui::Event::PointerMoved(egui::pos2(310.0, 110.0))],
                );
                assert!(focused.1.has_focus());
                assert!(focused.0.shapes.iter().any(|shape| matches!(&shape.shape,
                    egui::epaint::Shape::Rect(outline) if outline.stroke.color == FOCUS && outline.rect.contains_rect(focused.1.rect))), "keyboard focus needs a visible ring");
            }
        }
    }
    #[test]
    fn short_tool_sections_fill_the_available_pane_width() {
        let ctx = egui::Context::default();
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(600.0, 160.0),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let width = ui.available_width();
                    let card = full_card(ui, |ui| {
                        ui.strong("Short section");
                        ui.separator();
                    });
                    assert!(
                        (card.response.rect.width() - width).abs() < 0.1,
                        "a short card left unused space: {:?} / {width}",
                        card.response.rect
                    );
                });
            },
        );
    }
}
