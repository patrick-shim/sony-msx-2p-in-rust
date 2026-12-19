//! Adaptive console around the unmodified video presenter.
use super::{
    app::{Confirmation, StudioApp},
    branding,
    controls::ToolTab,
    glyphs::{Icon, Style},
    indicators::{LedState, led},
    theme, video,
};
use egui::{Align, Align2, Color32, Context, FontId, Layout, RichText, Sense, Stroke};
use msx_session::Command;

mod display;
mod status;
#[cfg(test)]
mod tests;
mod transport;

const DECK_HEIGHT: f32 = 160.0;
const RAIL_WIDTH: f32 = 316.0;

/// Keep the arrangement with more space for a complete 4:3 picture.
/// Tall portrait windows keep the three slots under the display.
pub(super) fn use_rail(size: egui::Vec2) -> bool {
    size.x >= 900.
        && size.y >= 600.
        && size.x - RAIL_WIDTH - 24. >= (size.y - DECK_HEIGHT - 162.) * 4. / 3.
}

/// Keep media close to the picture on ultrawide displays without sacrificing
/// any active rows. Fullscreen uses the physical surface directly.
fn gutter(size: egui::Vec2) -> f32 {
    let width = (size.y * 4. / 3. + RAIL_WIDTH).max(theme::CONSOLE_WIDTH);
    ((size.x - width) * 0.5).floor().max(0.)
}

impl StudioApp {
    pub(super) fn draw(&mut self, ctx: &Context) {
        let focus = self.fullscreen && self.presentation_frame().is_some();
        if !focus {
            self.transport_bar(ctx);
            self.status_bar(ctx);
            if use_rail(ctx.content_rect().size()) {
                let inset = gutter(ctx.content_rect().size());
                if inset > 0. {
                    for edge in [
                        egui::SidePanel::left("outer_left"),
                        egui::SidePanel::right("outer_right"),
                    ] {
                        edge.exact_width(inset)
                            .resizable(false)
                            .show_separator_line(false)
                            .frame(egui::Frame::new().fill(theme::BG))
                            .show(ctx, |_| {});
                    }
                }
                egui::SidePanel::right("slots")
                    .exact_width(RAIL_WIDTH)
                    .resizable(false)
                    .show_separator_line(false)
                    .frame(
                        egui::Frame::new()
                            .fill(theme::BG)
                            .inner_margin(egui::Margin {
                                left: 0,
                                right: 14,
                                top: 14,
                                bottom: 12,
                            }),
                    )
                    .show(ctx, |ui| self.media_panel(ui, true));
            } else {
                egui::TopBottomPanel::bottom("media_deck")
                    .exact_height(DECK_HEIGHT)
                    .show_separator_line(false)
                    .frame(
                        egui::Frame::new()
                            .fill(theme::BG)
                            .inner_margin(egui::Margin::symmetric(10, 4)),
                    )
                    .show(ctx, |ui| self.media_panel(ui, false));
            }
        }
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme::BG)
                    .inner_margin(if focus { 0 } else { 12 }),
            )
            .show(ctx, |ui| {
                if !focus {
                    self.display_controls(ui);
                    ui.add_space(7.0);
                }
                let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click());
                ui.painter().rect_filled(rect, 3, Color32::BLACK);
                if !focus {
                    ui.painter().rect_stroke(
                        rect,
                        3,
                        Stroke::new(1.0_f32, theme::LINE),
                        egui::StrokeKind::Inside,
                    );
                }
                if let Some(frame) = self.presentation_frame() {
                    let display = video::display_rect_physical(
                        if focus { rect } else { rect.shrink(5.0) },
                        [frame.width, frame.height],
                        self.prefs.integer_scale,
                        ctx.pixels_per_point(),
                    );
                    self.paint_video(ui, display, &frame);
                    if self.prefs.scanlines {
                        video::scanlines(ui.painter(), display, frame.height);
                    }
                    response.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::WidgetType::Image,
                            true,
                            self.snapshot
                                .as_ref()
                                .map_or("MSX display", |s| s.screen_text.as_str()),
                        )
                    });
                } else {
                    self.power_screen(ui, rect);
                }
                if response.clicked()
                    && self.snapshot.as_ref().is_some_and(|s| s.powered)
                    && !self.session_tools.pending()
                {
                    self.prefs.keyboard_capture = true;
                    ctx.memory_mut(|memory| {
                        if let Some(id) = memory.focused() {
                            memory.surrender_focus(id);
                        }
                    });
                }
            });
        if focus && ctx.input(|i| i.pointer.hover_pos().is_some_and(|p| p.y < 62.0)) {
            egui::Area::new("leave_fullscreen".into())
                .anchor(Align2::RIGHT_TOP, [-12., 12.])
                .show(ctx, |ui| {
                    if Icon::Expand
                        .button(ui, "Exit fullscreen", 142., true, Style::Standard)
                        .on_hover_text("F11")
                        .clicked()
                    {
                        self.toggle_fullscreen(ctx);
                    }
                });
        }
        self.tools_window(ctx);
        self.library_window(ctx);
        self.confirmations(ctx);
        self.rom_choice(ctx);
        self.disk_queue_dialog(ctx);
    }
}
