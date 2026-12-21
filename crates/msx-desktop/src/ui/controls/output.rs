use super::{StudioApp, theme};
use crate::backend::AudioOutput;
use egui::RichText;
use msx_session::Command;

impl StudioApp {
    pub(super) fn output_panel(&mut self, ui: &mut egui::Ui) {
        theme::full_card(ui, |ui| {
            theme::section_title(ui, "Picture");
            ui.checkbox(&mut self.prefs.integer_scale, "Integer MSX zoom")
                .on_hover_text("Corrects high-resolution and interlaced pixel aspect on a 256-dot active grid. Keeps all 192 or 212 rows. Choose Sharp below for crisp edges. Disable integer zoom for a fitted 4:3 display.");
            ui.horizontal(|ui| {
                ui.label("Scaling");
                for (smooth, label, hint) in [
                    (
                        false,
                        "Sharp",
                        "Preserve solid pixels and blend only across edges at fractional zoom",
                    ),
                    (
                        true,
                        "Smooth",
                        "Cubic interpolation with limited overshoot for high-resolution displays",
                    ),
                ] {
                    if theme::switch(ui, label, 80., self.prefs.smooth_scaling == smooth)
                        .on_hover_text(hint)
                        .clicked()
                    {
                        self.prefs.smooth_scaling = smooth;
                    }
                }
            });
            ui.checkbox(&mut self.prefs.scanlines, "Soft scanlines");
            if !self.renderer_name.is_empty() {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&self.renderer_name)
                            .small()
                            .color(theme::MUTED),
                    )
                    .truncate(),
                )
                .on_hover_text(&self.renderer_name);
            }
        });
        theme::full_card(ui, |ui| {
            ui.horizontal(|ui| {
                theme::section_title(ui, "Sound");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.checkbox(&mut self.prefs.mute, "Mute");
                });
            });
            ui.small("Playback volume leaves recorded audio unchanged.");
            level_row(ui, "Volume", &mut self.prefs.volume, 0.0..=1.0, false);
            level_row(ui, "Playback boost", &mut self.prefs.boost_db, 0.0..=30.0, true)
                .on_hover_text("Default: 18 dB. Raises host playback gain with a peak limiter; this never changes Windows master volume or deterministic recordings.");
            if let Some(audio) = &self.audio {
                audio.set_volume(self.prefs.volume);
                audio.set_boost_db(self.prefs.boost_db);
                audio.set_muted(self.prefs.mute);
                ui.small(audio.status());
                let level = f32::from(audio.metrics().current_peak) / 32768.0;
                ui.add(egui::ProgressBar::new(level).text("Live output level"));
            }
            if let Some(error) = &self.audio_error {
                ui.label(RichText::new(error).small().color(theme::AMBER));
            } else if self.audio.is_none() {
                ui.label(
                    RichText::new("Audio is unavailable")
                        .small()
                        .color(theme::AMBER),
                );
            }
            if theme::action(ui, "Reconnect audio device", false).clicked() {
                let rate = self.audio.as_ref().map_or(48000, AudioOutput::sample_rate);
                match AudioOutput::open_at_rate(8192, rate) {
                    Ok(audio) => {
                        audio.set_volume(self.prefs.volume);
                        audio.set_boost_db(self.prefs.boost_db);
                        audio.set_muted(self.prefs.mute);
                        audio.set_paused(self.audio_paused);
                        if self.send(Command::SetAudioOutput {
                            queue: Some(audio.queue()),
                            sample_rate: rate,
                        }) {
                            self.audio = Some(audio);
                            self.audio_error = None;
                        }
                    }
                    Err(error) => self.audio_error = Some(error),
                }
            }
        });
        self.hd_panel(ui);
    }
}

/// Shared columns keep both rails useful at every supported Tools width.
fn level_row(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    editable_db: bool,
) -> egui::Response {
    ui.horizontal(|ui| {
        let rail_width = (ui.available_width() - 104.0 - 68.0 - 12.0).max(120.0);
        let caption = ui
            .allocate_ui_with_layout(
                egui::vec2(104.0, theme::BUTTON_HEIGHT),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_min_width(104.0);
                    ui.add(egui::Label::new(label).halign(egui::Align::Min))
                },
            )
            .inner;
        ui.spacing_mut().slider_width = rail_width;
        let slider = ui
            .add(egui::Slider::new(&mut *value, range.clone()).show_value(false))
            .labelled_by(caption.id);
        if editable_db {
            ui.add_sized(
                [68.0, theme::BUTTON_HEIGHT],
                egui::DragValue::new(value)
                    .range(range)
                    .speed(0.1)
                    .fixed_decimals(1)
                    .suffix(" dB"),
            )
            .labelled_by(caption.id);
        } else {
            let text = format!("{:.0}%", *value * 100.0);
            let (rect, response) = ui
                .allocate_exact_size(egui::vec2(68.0, theme::BUTTON_HEIGHT), egui::Sense::hover());
            ui.painter().rect_filled(rect, 4, theme::CONTROL);
            ui.painter().rect_stroke(
                rect,
                4,
                egui::Stroke::new(1.0_f32, theme::LINE),
                egui::StrokeKind::Inside,
            );
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                &text,
                egui::FontId::monospace(12.0),
                theme::TEXT,
            );
            response
                .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, &text));
        }
        slider
    })
    .inner
}
