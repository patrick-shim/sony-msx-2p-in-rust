//! Bounded floating tools with fixed navigation and independent scroll positions.
use super::{app::StudioApp, theme};
mod activity;
mod diagnostics;
mod input;
mod output;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum ToolTab {
    Input,
    PictureSound,
    Session,
    Diagnostics,
    Activity,
    Updates,
}

impl StudioApp {
    pub(super) fn open_tools(&mut self, tab: ToolTab) {
        self.prefs.keyboard_capture = false;
        self.release_input();
        self.tools_tab = tab;
        self.tools_open = true;
    }
    pub(super) fn tools_window(&mut self, ctx: &egui::Context) -> Option<egui::Rect> {
        if !self.tools_open {
            return None;
        }
        let viewport = ctx.content_rect().shrink(12.0);
        let mut open = true;
        let response = egui::Window::new("MSX tools")
            .open(&mut open)
            .collapsible(false)
            .default_pos(viewport.center() - egui::vec2(310., 230.))
            .default_width(610.0)
            .default_height(420.0)
            .min_width(516.0)
            .max_width(viewport.width().min(800.0))
            .max_height((viewport.height() - 48.0).max(180.0))
            .constrain_to(viewport)
            .resizable(true)
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
                egui::Frame::new()
                    .fill(theme::BG)
                    .corner_radius(4)
                    .inner_margin(3)
                    .show(ui, |ui| {
                        let width = (ui.available_width() - 20.0) / 6.0;
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            for (tab, label) in [
                                (ToolTab::Input, "Input"),
                                (ToolTab::PictureSound, "Picture"),
                                (ToolTab::Session, "State / tape"),
                                (ToolTab::Diagnostics, "Diagnostics"),
                                (ToolTab::Activity, "Activity"),
                                (ToolTab::Updates, "Updates"),
                            ] {
                                if theme::switch(ui, label, width, self.tools_tab == tab).clicked()
                                {
                                    self.tools_tab = tab;
                                }
                            }
                        });
                    });
                egui::ScrollArea::vertical()
                    .id_salt(("tools_panel", self.tools_tab))
                    .scroll_bar_visibility(
                        egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded,
                    )
                    .max_height(ui.available_height().max(120.0))
                    .show(ui, |ui| match self.tools_tab {
                        ToolTab::Input => self.input_panel(ui),
                        ToolTab::PictureSound => self.output_panel(ui),
                        ToolTab::Session => self.session_panel(ui),
                        ToolTab::Diagnostics => self.diagnostics_panel(ui),
                        ToolTab::Activity => self.activity_panel(ui),
                        ToolTab::Updates => {
                            theme::full_card(ui, |ui| self.updates.panel(ui));
                        }
                    });
            });
        self.tools_open = open;
        self.prefs.show_inspector = open && self.tools_tab == ToolTab::Diagnostics;
        response.map(|response| response.response.rect)
    }
}
