//! The catalog and the Downloads tab share one virtualized, keyboard-accessible list.
use super::{DownloadState, MediaKind, art, status, theme};
use egui::{Align2, FontId, Rect, Sense, Stroke, Ui, WidgetInfo, WidgetType, pos2, vec2};

pub(super) fn list(
    ui: &mut Ui,
    id: &str,
    heading: String,
    height: f32,
    count: usize,
    mut render: impl FnMut(&mut Ui, usize),
) {
    ui.spacing_mut().item_spacing.y = 4.0;
    ui.label(egui::RichText::new(heading).size(12.0).color(theme::MUTED));
    ui.add_space(2.0);
    egui::ScrollArea::vertical()
        .id_salt(id)
        .max_height(height - 28.0)
        .show_rows(ui, ROW_HEIGHT, count, |ui, range| {
            for index in range {
                render(ui, index);
            }
        });
}

const ROW_HEIGHT: f32 = 56.0;

pub(super) fn entry(
    ui: &mut Ui,
    kind: MediaKind,
    title: &str,
    subtitle: &str,
    selected: bool,
    state: DownloadState,
) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::click());
    let accessible = format!("{title}\n{subtitle}\n{}", state.explanation());
    response.widget_info(|| {
        WidgetInfo::selected(WidgetType::Button, ui.is_enabled(), selected, &accessible)
    });
    if ui.is_rect_visible(rect) {
        let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        if selected {
            painter.rect_filled(rect, theme::CARD_RADIUS, theme::SELECTED);
            let stripe =
                Rect::from_center_size(rect.left_center() + vec2(2.0, 0.0), vec2(3.0, 32.0));
            painter.rect_filled(stripe, 2, theme::ACCENT);
        } else if response.hovered() {
            painter.rect_filled(rect, theme::CARD_RADIUS, theme::CARD);
        } else {
            painter.hline(
                rect.x_range(),
                rect.bottom() - 1.0,
                Stroke::new(1.0_f32, theme::LINE.gamma_multiply(0.65)),
            );
        }
        if response.has_focus() {
            painter.rect_stroke(
                rect,
                8,
                Stroke::new(1.0_f32, theme::ACCENT),
                egui::StrokeKind::Inside,
            );
        }
        let icon = Rect::from_center_size(rect.left_center() + vec2(28.0, 0.0), vec2(32.0, 32.0));
        art::media(&painter, icon, kind);
        let badge = painter.text(
            pos2(rect.right() - 12.0, rect.top() + 18.0),
            Align2::RIGHT_CENTER,
            state.label(),
            FontId::proportional(11.0),
            state.color(),
        );
        status::paint_mark(&painter, badge.left_center() - vec2(11.0, 0.0), state);
        // Lay out each line separately, so a long title never hides media identity.
        let x = icon.right() + 9.0;
        for (text, size, center, right, color) in [
            (title, 14.0, 18.0, badge.left() - 26.0, theme::TEXT),
            (
                subtitle,
                12.0,
                38.0,
                rect.right() - 6.0,
                if selected {
                    theme::SILVER
                } else {
                    theme::MUTED
                },
            ),
        ] {
            let mut job = egui::text::LayoutJob::simple_singleline(
                text.to_owned(),
                FontId::proportional(size),
                color,
            );
            job.wrap.max_width = (right - x).max(1.0);
            job.wrap.max_rows = 1;
            job.wrap.break_anywhere = true;
            let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
            painter.galley(
                pos2(x, rect.top() + center - galley.size().y * 0.5),
                galley,
                color,
            );
        }
    }
    response.on_hover_text(accessible).clicked()
}

pub(super) fn count(n: usize, unit: &str) -> String {
    if n == 1 {
        format!("1 {unit}")
    } else {
        format!("{n} {unit}s")
    }
}
