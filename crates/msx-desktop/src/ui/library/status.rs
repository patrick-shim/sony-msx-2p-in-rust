//! Player-facing download statuses and saved catalog timestamps.
use super::theme;
use egui::{Color32, Pos2, Stroke};
use msx_media_library::{CatalogOrigin, CatalogSnapshot};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DownloadState {
    Downloaded,
    OtherVersion,
    NotDownloaded,
}
impl DownloadState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Downloaded => "Downloaded",
            Self::OtherVersion => "Other version downloaded",
            Self::NotDownloaded => "Not downloaded",
        }
    }
    pub fn explanation(self) -> &'static str {
        match self {
            Self::Downloaded => {
                "Downloaded: this exact release is available locally. Play verifies its files before loading."
            }
            Self::OtherVersion => {
                "Another version is downloaded. The version shown here is not downloaded."
            }
            Self::NotDownloaded => {
                "Not downloaded. Choose Download & Play to save this version and start the game."
            }
        }
    }
    pub fn color(self) -> Color32 {
        match self {
            Self::Downloaded => theme::ACCENT,
            Self::OtherVersion => theme::SILVER,
            Self::NotDownloaded => theme::MUTED,
        }
    }
}

/// Painted shapes avoid depending on platform checkmark/cloud font coverage.
pub(super) fn paint_mark(painter: &egui::Painter, center: Pos2, state: DownloadState) {
    let stroke = Stroke::new(1.3_f32, state.color());
    if state == DownloadState::Downloaded {
        painter.circle_stroke(center, 6.0, stroke);
        painter.line_segment(
            [
                center + egui::vec2(-3.0, 0.0),
                center + egui::vec2(-0.5, 2.5),
            ],
            stroke,
        );
        painter.line_segment(
            [
                center + egui::vec2(-0.5, 2.5),
                center + egui::vec2(3.5, -2.0),
            ],
            stroke,
        );
    } else if state == DownloadState::OtherVersion {
        painter.circle_stroke(center, 6.0, stroke);
        painter.circle_filled(center, 2.5, state.color());
    } else {
        painter.add(egui::Shape::line(
            vec![
                center + egui::vec2(-5.0, 3.0),
                center + egui::vec2(-7.0, 1.0),
                center + egui::vec2(-6.0, -2.0),
                center + egui::vec2(-3.5, -3.0),
                center + egui::vec2(-2.0, -5.0),
                center + egui::vec2(1.5, -5.0),
                center + egui::vec2(4.0, -2.0),
                center + egui::vec2(6.0, -1.0),
                center + egui::vec2(6.0, 2.0),
                center + egui::vec2(4.5, 3.0),
                center + egui::vec2(-5.0, 3.0),
            ],
            stroke,
        ));
    }
}
pub(super) fn badge(ui: &mut egui::Ui, state: DownloadState) -> egui::Response {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(15.0, 16.0), egui::Sense::hover());
        paint_mark(ui.painter(), rect.center(), state);
        ui.label(
            egui::RichText::new(state.label())
                .color(state.color())
                .strong(),
        )
    })
    .inner
    .on_hover_text(state.explanation())
}

#[derive(Clone)]
pub(super) struct CatalogInfo {
    pub fetched_at: u64,
    pub origin: CatalogOrigin,
    pub warning: Option<String>,
    pub retained_current: bool,
}
impl From<&CatalogSnapshot> for CatalogInfo {
    fn from(snapshot: &CatalogSnapshot) -> Self {
        Self {
            fetched_at: snapshot.fetched_at_unix_secs,
            origin: snapshot.origin,
            warning: snapshot.warning.clone(),
            retained_current: false,
        }
    }
}
impl CatalogInfo {
    pub fn brief(&self, now: u64) -> String {
        let source = match self.origin {
            CatalogOrigin::Cache => "Saved catalog",
            CatalogOrigin::Network => "Updated online",
            CatalogOrigin::StaleCache if self.retained_current => {
                "Keeping current catalog · offline"
            }
            CatalogOrigin::StaleCache => "Using saved catalog · offline",
        };
        let age = if self.fetched_at > now.saturating_add(60) {
            "clock ahead".to_owned()
        } else {
            age_label(now.saturating_sub(self.fetched_at))
        };
        format!("{source} · {age}")
    }
    pub fn summary(&self, now: u64) -> String {
        format!(
            "{} · Updated {} UTC",
            self.brief(now),
            utc_date(self.fetched_at)
        )
    }
    pub fn details(&self, now: u64) -> String {
        let mut text = format!(
            "{}\nSaved catalogs are checked when All games opens. A catalog younger than 7 days is read locally. Refresh online checks File-Hunter for new releases. Games are downloaded only on request.",
            self.summary(now)
        );
        if let Some(warning) = &self.warning {
            text.push('\n');
            text.push_str(warning);
        }
        text
    }
}
fn age_label(seconds: u64) -> String {
    match seconds {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min old", seconds / 60),
        3600..=86399 => format!("{} h old", seconds / 3600),
        _ => format!("{} d old", seconds / 86400),
    }
}
fn utc_date(seconds: u64) -> String {
    let seconds = seconds.min(253_402_300_799); // Display years 1970..9999 only.
    let z = (seconds / 86400) as i64 + 719468;
    let era = z / 146097;
    let day = z - era * 146097;
    let year = (day - day / 1460 + day / 36524 - day / 146096) / 365;
    let doy = day - (365 * year + year / 4 - year / 100);
    let mp = (5 * doy + 2) / 153;
    let date = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    let year = year + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{date:02} {:02}:{:02}",
        seconds % 86400 / 3600,
        seconds % 3600 / 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cache_age_and_utc_display_have_bounded_exact_transitions() {
        assert_eq!(age_label(59), "just now");
        assert_eq!(age_label(60), "1 min old");
        assert_eq!(age_label(3600), "1 h old");
        assert_eq!(age_label(86400), "1 d old");
        assert_eq!(utc_date(0), "1970-01-01 00:00");
        assert_eq!(utc_date(951782400), "2000-02-29 00:00");
        assert_eq!(utc_date(u64::MAX), "9999-12-31 23:59");
        let info = CatalogInfo {
            fetched_at: 100,
            origin: CatalogOrigin::StaleCache,
            warning: Some("Connection unavailable".into()),
            retained_current: false,
        };
        assert!(info.summary(120).contains("Using saved catalog · offline"));
        assert!(info.details(120).contains("Connection unavailable"));
        assert!(!info.summary(120).contains("expired"));
    }
}
