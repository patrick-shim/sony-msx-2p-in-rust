use super::{StudioApp, theme};
use egui::RichText;

impl StudioApp {
    pub(super) fn activity_panel(&mut self, ui: &mut egui::Ui) {
        if let Some(notice) = self.notice.clone() {
            theme::full_card(ui, |ui| {
                theme::section_title(ui, "Current message");
                ui.add(egui::Label::new(RichText::new(notice).color(theme::RED_TEXT)).wrap());
                if theme::action(ui, "Dismiss current error", false).clicked() {
                    self.notice = None;
                }
            });
        }
        theme::full_card(ui, |ui| {
            theme::section_title(ui, "Session activity");
            let activity = self
                .snapshot
                .as_ref()
                .map(|snapshot| snapshot.activity.as_slice())
                .unwrap_or_default();
            if activity.is_empty() {
                theme::muted(ui, "No recorded events in this session.");
            }
            for event in activity.iter().rev() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!("{:>10}", event.cycle))
                            .monospace()
                            .small()
                            .color(theme::MUTED),
                    );
                    ui.label(&event.message);
                });
                ui.separator();
            }
        });
        if !self.prefs.recents.is_empty() {
            theme::full_card(ui, |ui| {
                theme::section_title(ui, "Recent media");
                ui.small("Hover for the full path. Opening a cartridge restarts the MSX.");
                for path in self.prefs.recents.clone() {
                    if theme::button(
                        ui,
                        &crate::ui::app::file_name(&path),
                        ui.available_width(),
                        true,
                        false,
                    )
                    .on_hover_text(path.display().to_string())
                    .clicked()
                    {
                        if path.extension().is_some_and(|extension| {
                            extension.eq_ignore_ascii_case("dsk")
                                || extension.eq_ignore_ascii_case("dmk")
                        }) {
                            self.open_disk(path);
                        } else {
                            self.open_cartridge(1, path);
                        }
                    }
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        sync::Arc,
        time::{Duration, Instant},
    };
    mod scratch {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/support/temp_workspace.rs"
        ));
    }

    #[test]
    fn clicking_a_recent_dmk_reopens_a_disk_instead_of_starting_rom_detection() {
        let guard = scratch::TempWorkspace::new("recent-dmk-ui");
        let path = guard.join("Reopen.DMK");
        let image = sony_msx::disk::DiskImage::formatted_720k();
        fs::write(&path, image.to_dmk_bytes(true).unwrap()).unwrap();
        let ctx = egui::Context::default();
        let mut app = StudioApp::with_output(
            &ctx,
            guard.path().to_owned(),
            None,
            Err("Headless".into()),
            false,
        );
        let bios = guard.join("local/bios");
        fs::create_dir_all(&bios).unwrap();
        for (name, size) in sony_msx::machine::BiosImages::FILES {
            let mut bytes = vec![0; size];
            bytes[0] = 0x76; // HALT: the test needs a live worker, not a boot UI.
            fs::write(bios.join(name), bytes).unwrap();
        }
        app.send(msx_session::Command::Boot);
        let boot_deadline = Instant::now() + Duration::from_secs(3);
        while !app.session.as_ref().unwrap().snapshot().running {
            assert!(
                Instant::now() < boot_deadline,
                "Synthetic worker did not boot"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        app.send(msx_session::Command::SetPaused(true));
        app.snapshot = Some(app.session.as_ref().unwrap().snapshot());
        app.prefs.recents = vec![path.clone()];
        let paint = |app: &mut StudioApp, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(600.0, 500.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| app.activity_panel(ui));
                },
            )
        };
        let output = paint(&mut app, vec![]);
        let center = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::epaint::Shape::Text(text) if text.galley.text() == "Reopen.DMK" => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap();
        let _ = paint(
            &mut app,
            vec![
                egui::Event::PointerMoved(center),
                egui::Event::PointerButton {
                    pos: center,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let _ = paint(
            &mut app,
            vec![egui::Event::PointerButton {
                pos: center,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let state = app.session.as_ref().unwrap().snapshot();
            if let Some(disk) = &state.disk {
                assert_eq!(disk.path, path.canonicalize().unwrap());
                assert!(state.pending_cartridge_choice.is_none());
                app.snapshot = Some(Arc::clone(&state));
                break;
            }
            assert!(
                Instant::now() < deadline,
                "DMK was not mounted as a disk: {:?}",
                state.error
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}
