//! Modal shell and navigation. A fixed footer keeps feedback visible without
//! moving the result list or the Play button when a job starts.
use super::{Context, InstalledSet, LibraryPanel, LibraryTab, theme, unix_now};
use egui::{Align, Color32, Layout, RichText, Stroke, Ui, vec2};

impl LibraryPanel {
    pub(super) fn show(&mut self, ctx: &Context) -> Option<InstalledSet> {
        if !self.visible {
            return None;
        }
        let size = (ctx.content_rect().size() - vec2(68.0, 68.0))
            .min(vec2(1096.0, 704.0))
            .max(vec2(1.0, 1.0));
        let window = egui::Modal::new(egui::Id::new("game_library"))
            .backdrop_color(Color32::from_black_alpha(170))
            .frame(
                egui::Frame::window(&ctx.style())
                    .inner_margin(18)
                    .corner_radius(14),
            )
            .show(ctx, |ui| {
                ui.set_width(size.x);
                ui.set_height(size.y);
                ui.spacing_mut().item_spacing = vec2(12.0, 12.0);
                ui.visuals_mut().hyperlink_color = theme::ACCENT;
                ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
                ui.spacing_mut().scroll.bar_width = 6.0;

                self.header(ui);
                self.filters(ui);
                let height =
                    ui.available_height() - theme::BUTTON_HEIGHT - ui.spacing().item_spacing.y;
                let play = ui
                    .allocate_ui_with_layout(
                        vec2(ui.available_width(), height),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_height(height);
                            match self.tab {
                                LibraryTab::Browse => {
                                    self.browse(ui, height);
                                    None
                                }
                                LibraryTab::Installed => self.installed_view(ui, height),
                            }
                        },
                    )
                    .inner;
                self.footer(ui);
                play
            });
        if window.should_close() && !self.close_requested {
            self.visible = false;
        }
        window.inner
    }

    fn header(&mut self, ui: &mut Ui) {
        let before = self.tab;
        let bar = ui.horizontal(|ui| {
            ui.set_height(40.0);
            ui.heading(RichText::new("Game library").size(22.0).color(theme::TEXT));
            ui.add_space(8.0);
            if tab(ui, "All games", self.tab == LibraryTab::Browse) {
                self.tab = LibraryTab::Browse;
            }
            let label = format!("Downloads  {}", self.installed.len());
            if tab(ui, &label, self.tab == LibraryTab::Installed) {
                self.tab = LibraryTab::Installed;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if close_button(ui, "Close library").clicked() {
                    ui.close();
                }
                let (text, tooltip, warning) = self.catalog_status();
                let color = if warning { theme::AMBER } else { theme::MUTED };
                ui.add(egui::Label::new(RichText::new(text).size(12.0).color(color)).truncate())
                    .on_hover_text(tooltip);
            });
        });
        ui.painter().hline(
            bar.response.rect.x_range(),
            bar.response.rect.bottom(),
            Stroke::new(1.0_f32, theme::LINE),
        );
        if before != self.tab {
            if self.tab == LibraryTab::Browse {
                self.request_catalog();
            } else {
                self.scan_then_catalog = false;
            }
        }
    }

    fn catalog_status(&self) -> (String, String, bool) {
        if self.tab == LibraryTab::Installed {
            return (
                "Available offline".into(),
                "Play checks your local files before loading.".into(),
                false,
            );
        }
        if let Some(info) = &self.catalog_info {
            let now = unix_now();
            return (info.brief(now), info.details(now), info.warning.is_some());
        }
        (
            "File-Hunter".into(),
            "The saved list is reused for seven days.".into(),
            false,
        )
    }

    fn footer(&mut self, ui: &mut Ui) {
        let top = ui.cursor().top();
        let span = ui.available_rect_before_wrap().x_range();
        ui.painter()
            .hline(span, top, Stroke::new(1.0_f32, theme::LINE));
        if let Some(fraction) = self.jobs.progress().and_then(|p| p.fraction) {
            ui.painter().hline(
                span.min..=egui::lerp(span.min..=span.max, fraction.clamp(0.0, 1.0)),
                top,
                Stroke::new(2.0_f32, theme::ACCENT),
            );
        }
        ui.horizontal(|ui| {
            ui.set_height(theme::BUTTON_HEIGHT);
            if self.is_busy() {
                ui.add(egui::Spinner::new().size(14.0).color(theme::ACCENT));
            }
            if !self.warnings.is_empty() {
                ui.label(
                    RichText::new(format!("{} need attention", self.warnings.len()))
                        .color(theme::AMBER),
                )
                .on_hover_text(self.warnings.join("\n"));
            }
            let (text, color) = self.feedback();
            ui.add(egui::Label::new(RichText::new(text).size(12.0).color(color)).truncate())
                .on_hover_text(text);
        });
    }

    fn feedback(&self) -> (&str, Color32) {
        if self.close_requested {
            ("Finishing cancellation before closing…", theme::AMBER)
        } else if let Some(error) = &self.error {
            (error.as_str(), theme::RED_TEXT)
        } else if self.jobs.is_busy() {
            (
                self.jobs
                    .progress()
                    .map_or("Preparing…", |p| p.message.as_str()),
                theme::TEXT,
            )
        } else if let Some(message) = &self.message {
            (message.as_str(), theme::MUTED)
        } else if self.tab == LibraryTab::Installed {
            (
                "Personal files stay separate. Use Open ROM or Open disk on the main screen.",
                theme::MUTED,
            )
        } else if self
            .catalog_info
            .as_ref()
            .is_some_and(|info| info.retained_current)
        {
            (
                "Refresh unavailable. The current catalog and selected version are still available.",
                theme::AMBER,
            )
        } else {
            (
                "File-Hunter  /  English first, then Japanese. Play saves mounted media before restarting.",
                theme::MUTED,
            )
        }
    }
}

fn tab(ui: &mut Ui, label: &str, selected: bool) -> bool {
    let color = if selected {
        theme::ACCENT
    } else {
        theme::SILVER
    };
    let response = ui.add(
        egui::Button::new(RichText::new(label).color(color).size(14.0))
            .frame(false)
            .min_size(vec2(94.0, 38.0)),
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, true, selected, label)
    });
    if selected || response.hovered() || response.has_focus() {
        let rect = response.rect;
        ui.painter().hline(
            rect.x_range(),
            rect.bottom() - 1.0,
            Stroke::new(2.5_f32, color),
        );
    }
    response.clicked()
}

pub(super) fn close_button(ui: &mut Ui, label: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(28.0, 28.0), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    if response.has_focus() || response.hovered() {
        ui.painter().rect_filled(rect, 6, theme::CONTROL);
    }
    let x = rect.shrink(9.0);
    let stroke = Stroke::new(1.5_f32, theme::SILVER);
    ui.painter()
        .line_segment([x.left_top(), x.right_bottom()], stroke);
    ui.painter()
        .line_segment([x.right_top(), x.left_bottom()], stroke);
    response.on_hover_text(label)
}
