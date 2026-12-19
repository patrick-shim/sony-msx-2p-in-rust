use super::*;
use msx_session::{CartridgeSnapshot, DiskSnapshot, VideoFrame};
use sony_msx::devices::cartridge::MapperKind;
use std::{path::PathBuf, sync::Arc};

mod scratch {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/support/temp_workspace.rs"
    ));
}
use scratch::TempWorkspace;

fn headless(populated: bool) -> (TempWorkspace, Context, StudioApp) {
    let scratch = TempWorkspace::new("console-layout");
    let directory = scratch.path().to_path_buf();
    let ctx = Context::default();
    ctx.enable_accesskit();
    let mut app = StudioApp::with_output(
        &ctx,
        directory,
        None,
        Err("No audio device in headless geometry test".into()),
        false,
    );
    let mut snapshot = (*app.session.as_ref().unwrap().snapshot()).clone();
    snapshot.running = populated;
    snapshot.powered = populated;
    snapshot.paused = populated;
    if populated {
        snapshot.disk = Some(DiskSnapshot {
            path: PathBuf::from("A very long floppy disk image filename.dsk"),
            dirty: true,
            write_protected: false,
            busy: false,
        });
        snapshot.video = Some(Arc::new(VideoFrame {
            number: 1,
            width: 256,
            height: 192,
            pixels: vec![0; 256 * 192 * 3].into(),
        }));
        for (index, kind) in [MapperKind::KonamiSccExtended, MapperKind::Ascii8Sram32]
            .into_iter()
            .enumerate()
        {
            snapshot.cartridges[index] = Some(CartridgeSnapshot {
                path: PathBuf::from("Long cartridge filename that must remain inside its bay.rom"),
                kind,
                dirty: true,
                save_path: None,
                detection: None,
            });
            app.mapper[index] = Some(kind);
        }
    }
    app.snapshot = Some(Arc::new(snapshot));
    app.prefs.mute = populated;
    app.prefs.volume = 1.0;
    app.prefs.keyboard_capture = populated;
    (scratch, ctx, app)
}

fn controls(output: &egui::FullOutput) -> Vec<(String, egui::Rect)> {
    output
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .filter_map(|(_, node)| {
            if !matches!(
                node.role(),
                egui::accesskit::Role::Button | egui::accesskit::Role::ComboBox
            ) {
                return None;
            }
            node.bounds().map(|rect| {
                (
                    node.label().unwrap_or("").to_owned(),
                    egui::Rect::from_min_max(
                        egui::pos2(rect.x0 as f32, rect.y0 as f32),
                        egui::pos2(rect.x1 as f32, rect.y1 as f32),
                    ),
                )
            })
        })
        .collect()
}

fn matching<'a>(controls: &'a [(String, egui::Rect)], labels: &[&str]) -> Vec<&'a egui::Rect> {
    let mut result: Vec<_> = controls
        .iter()
        .filter_map(|(label, rect)| labels.contains(&label.as_str()).then_some(rect))
        .collect();
    result.sort_by(|a, b| {
        a.left()
            .total_cmp(&b.left())
            .then(a.top().total_cmp(&b.top()))
    });
    result
}

mod layout;
mod status;
mod video;
