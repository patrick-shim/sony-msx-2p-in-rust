//! Authored catalog/firmware/media fixtures; these tests never use the network.
mod badges;
mod cache;
mod downloads;
mod interaction;
mod layout;
mod play;
mod selection;

use super::*;
use msx_media_library::{CatalogEntry, CatalogSource, Language};
use msx_session::Snapshot;
use std::{
    fs,
    time::{Duration, Instant},
};

mod scratch {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/support/temp_workspace.rs"
    ));
}
use scratch::TempWorkspace;

fn setup() -> (TempWorkspace, Context, StudioApp) {
    let scratch = TempWorkspace::new("library-ui");
    let ctx = Context::default();
    ctx.enable_accesskit();
    crate::backend::fonts::install(&ctx);
    let app = StudioApp::with_output(
        &ctx,
        scratch.path().to_owned(),
        None,
        Err("No audio in library UI tests".into()),
        false,
    );
    ctx.style_mut(|style| style.animation_time = 0.0);
    (scratch, ctx, app)
}

fn catalog() -> Catalog {
    let source = CatalogSource::new(MachineGeneration::Msx2, MediaKind::Rom);
    Catalog {
        entries: [
            "Example Game (1988)(Studio)(ja).zip",
            "Example Game (1988)(Studio)(en).zip",
            "Another Game (1989)(Studio).zip",
        ]
        .map(|name| CatalogEntry::from_filename(source, name).unwrap())
        .into(),
    }
}

fn synthetic_bios(workspace: &std::path::Path) {
    let directory = workspace.join("local/bios");
    fs::create_dir_all(&directory).unwrap();
    for (name, length) in [
        ("f1xvbios.rom", 32768),
        ("f1xvext.rom", 16384),
        ("f1xvdisk.rom", 16384),
        ("f1xvkdr.rom", 32768),
        ("f1xvkfn.rom", 262144),
        ("f1xvfirm.rom", 1048576),
        ("f1xvmus.rom", 16384),
    ] {
        fs::write(directory.join(name), vec![0; length]).unwrap();
    }
}

fn set(workspace: &std::path::Path, kind: MediaKind, paths: Vec<PathBuf>) -> InstalledSet {
    InstalledSet {
        paths,
        kind,
        generation: MachineGeneration::Msx2,
        title: "Authored test game".into(),
        directory: workspace.join("owned-release"),
        manifest: workspace.join("owned-release/.msx-media.json"),
        reused: false,
        manifest_sha256: "authored test fixture; no installed-file verification is bypassed".into(),
        language: Some("English".into()),
        variant: Some("Authored test version".into()),
        source_urls: Vec::new(),
    }
}

fn receipt(app: &mut StudioApp) -> Arc<Snapshot> {
    let id = app.library.pending_play.unwrap();
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        let next = app.session.as_ref().unwrap().snapshot();
        if next.command_results.iter().any(|result| result.id == id) {
            return next;
        }
        assert!(
            Instant::now() < deadline,
            "worker did not acknowledge library load: {:?}",
            next.error
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn finish_local_jobs(app: &mut StudioApp) {
    let deadline = Instant::now() + Duration::from_secs(4);
    while app.library.is_busy() {
        app.poll_library();
        assert!(
            Instant::now() < deadline,
            "local-only fixture should complete without any network wait"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn installed_release(
    workspace: &std::path::Path,
    release: &msx_media_library::CatalogRelease,
) -> InstalledSet {
    let mut local = set(
        workspace,
        release.entries[0].source.kind,
        vec![workspace.join("authored-media.rom")],
    );
    local.title = "Example Game".into();
    local.generation = release.entries[0].source.machine;
    local.language = Some(release.language.to_string());
    local.source_urls = release
        .entries
        .iter()
        .map(|entry| entry.download_url().unwrap())
        .collect();
    local
}
