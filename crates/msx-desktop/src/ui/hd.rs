//! MSX 3D Studio V9988 controls: HD asset packs, 2.5D lighting and tile
//! capture while playing. Presentation only; the machine runs unchanged.
use super::{app::StudioApp, theme};
use egui::RichText;
use msx_session::{Command, Snapshot};
use msx_v9988::{collect::Template, pack::Pack};
use std::{path::PathBuf, sync::Arc};

pub(super) struct Recorder {
    dir: PathBuf,
    template: Template,
    last: Option<u64>,
}

#[derive(Default)]
pub(super) struct HdPanel {
    pub enabled: bool,
    pub light: bool,
    pub pack: Option<Arc<Pack>>,
    pub recording: Option<Recorder>,
    pub status: Option<String>,
    /// Capture state last sent; sessions start with capture off.
    capture_sent: bool,
}

impl HdPanel {
    /// The worker captures only while a pack is shown or tiles are recorded.
    pub fn wants_capture(&self) -> bool {
        self.enabled && self.pack.is_some() || self.recording.is_some()
    }
    pub fn active_pack(&self) -> Option<&Arc<Pack>> {
        self.pack.as_ref().filter(|_| self.enabled)
    }
    pub fn observe(&mut self, snapshot: &Snapshot) {
        if let (Some(recorder), Some(frame)) = (&mut self.recording, &snapshot.enhanced)
            && recorder.last != Some(frame.number)
        {
            recorder.last = Some(frame.number);
            recorder.template.observe(frame);
        }
    }
    fn load_pack(&mut self, dir: PathBuf) {
        match Pack::load(&dir) {
            Ok(pack) => {
                self.status = Some(format!(
                    "Loaded {:?}: x{} scale, {} images",
                    pack.manifest.name,
                    pack.scale(),
                    pack.slots.len()
                ));
                self.light = pack.manifest.lighting.enabled;
                self.pack = Some(Arc::new(pack));
                self.enabled = true;
            }
            Err(error) => self.status = Some(format!("Pack not loaded: {error}")),
        }
    }
    fn start_recording(&mut self, dir: PathBuf) {
        let template = if dir.join("pack.json").exists() {
            Template::load(&dir)
        } else {
            let name = dir
                .file_name()
                .map_or("capture".into(), |n| n.to_string_lossy().into_owned());
            Ok(Template::new(&name, None))
        };
        match template {
            Ok(template) => {
                self.status = Some(format!("Recording tiles into {}", dir.display()));
                self.recording = Some(Recorder {
                    dir,
                    template,
                    last: None,
                });
            }
            Err(error) => self.status = Some(format!("Capture not started: {error}")),
        }
    }
    fn stop_recording(&mut self) {
        if let Some(recorder) = self.recording.take() {
            self.status = Some(match recorder.template.save(&recorder.dir) {
                Ok(_) => format!(
                    "Saved {} tiles and {} sprites to {}",
                    recorder.template.tile_count(),
                    recorder.template.sprite_count(),
                    recorder.dir.display()
                ),
                Err(error) => format!("Capture not saved: {error}"),
            });
        }
    }
}

impl StudioApp {
    /// Keep worker capture in step with the panel and collect recorded tiles.
    pub(super) fn sync_hd(&mut self) {
        if let Some(snapshot) = self.snapshot.clone() {
            self.hd.observe(&snapshot);
        }
        let wanted = self.hd.wants_capture();
        if self.hd.capture_sent != wanted && self.send(Command::SetEnhancedCapture(wanted)) {
            self.hd.capture_sent = wanted;
        }
    }

    pub(super) fn hd_panel(&mut self, ui: &mut egui::Ui) {
        theme::full_card(ui, |ui| {
            theme::section_title(ui, "V9988 HD · MSX 3D Studio");
            if self.gpu_format.is_none() {
                ui.small("HD packs need the GPU renderer.");
            }
            ui.horizontal(|ui| {
                ui.add_enabled_ui(self.hd.pack.is_some(), |ui| {
                    ui.checkbox(&mut self.hd.enabled, "Show HD pack");
                    let lighting = self.hd.pack.as_ref().is_some_and(|p| p.manifest.lighting.enabled);
                    ui.add_enabled(lighting, egui::Checkbox::new(&mut self.hd.light, "2.5D lighting"))
                        .on_hover_text("Uses the pack's height and emissive maps. Packs turn this on in pack.json.");
                });
            });
            ui.horizontal(|ui| {
                if ui.button("Load pack…").clicked()
                    && let Some(dir) = rfd::FileDialog::new()
                        .set_title("Choose a V9988 pack folder (with pack.json)")
                        .set_directory(&self.workspace)
                        .pick_folder()
                {
                    self.hd.load_pack(dir);
                }
                if self.hd.pack.is_some() && ui.button("Unload").clicked() {
                    self.hd.pack = None;
                    self.hd.enabled = false;
                    self.hd.status = None;
                }
            });
            match &self.hd.recording {
                Some(recorder) => {
                    ui.label(format!(
                        "Recording: {} tiles, {} sprites",
                        recorder.template.tile_count(),
                        recorder.template.sprite_count()
                    ));
                    if ui.button("Stop and save capture").clicked() {
                        self.hd.stop_recording();
                    }
                }
                None => {
                    if ui
                        .button("Record tiles…")
                        .on_hover_text("Collect every tile and sprite shown while you play into a template folder for drawing HD art. Existing templates are extended.")
                        .clicked()
                        && let Some(dir) = rfd::FileDialog::new()
                            .set_title("Choose a capture template folder")
                            .set_directory(&self.workspace)
                            .pick_folder()
                    {
                        self.hd.start_recording(dir);
                    }
                }
            }
            if let Some(status) = &self.hd.status {
                ui.label(RichText::new(status).small().color(theme::MUTED));
            }
        });
    }
}
