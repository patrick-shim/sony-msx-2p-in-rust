//! Opt-in visual review of the actual widgets through egui's official GPU
//! renderer, without a window, surface, event loop, or native input.
//!
//! Run `cargo test -p msx-desktop --lib render_studio_offscreen -- --ignored
//! --nocapture`. Default PNGs are guarded OS-temp scratch and disappear on exit.
//! Set MSX_STUDIO_REVIEW_DIR to an explicit OS-temp directory to retain a fresh
//! create-new review subdirectory. This diagnostic is not native UI acceptance.
use super::{tests::TempWorkspace, *};
use eframe::egui_wgpu::{Renderer, RendererOptions, ScreenDescriptor};
use egui::{RawInput, Vec2};
use msx_media_library::{
    Catalog, CatalogEntry, CatalogSource, InstalledSet, MachineGeneration, MediaKind,
};
use msx_session::{CartridgeSnapshot, DiskSnapshot};
use std::{
    fs,
    future::Future,
    io,
    pin::pin,
    sync::{Arc, mpsc},
    task::{Context as TaskContext, Poll, Wake, Waker},
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

#[path = "app/offscreen.rs"]
mod offscreen;
use offscreen::Offscreen;
pub(in crate::ui) use offscreen::wait;

fn retention_directory() -> io::Result<Option<PathBuf>> {
    let Some(path) = std::env::var_os("MSX_STUDIO_REVIEW_DIR").map(PathBuf::from) else {
        return Ok(None);
    };
    // Explicit retention is confined to OS temp, including resolved junctions.
    let temp = std::env::temp_dir().canonicalize()?;
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("review output needs a parent"))?
        .canonicalize()?;
    if !parent.starts_with(&temp) {
        return Err(io::Error::other(
            "review output parent must resolve inside OS temp",
        ));
    }
    match fs::create_dir(&path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    let path = path.canonicalize()?;
    if !path.starts_with(&temp) {
        return Err(io::Error::other(
            "review output must resolve inside OS temp",
        ));
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory = path.join(format!("review-{}-{stamp}", std::process::id()));
    fs::create_dir(&directory)?;
    Ok(Some(directory))
}

fn await_snapshot(app: &StudioApp, condition: impl Fn(&Snapshot) -> bool) -> Arc<Snapshot> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let state = app.session.as_ref().unwrap().snapshot();
        if condition(&state) {
            return state;
        }
        assert!(
            Instant::now() < deadline,
            "review worker timeout: status={}, frames={}, error={:?}",
            state.status,
            state.frames,
            state.error
        );
        thread::sleep(Duration::from_millis(2));
    }
}

fn write_capture(directory: &Path, name: &str, size: [u32; 2], rgb: &[u8]) {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(directory.join(format!("{name}.png")))
        .unwrap();
    sony_msx::diagnostics::image::write_png(&mut file, size[0] as usize, size[1] as usize, rgb)
        .unwrap();
}

/// Authored metadata in the source's real filename conventions. These names
/// are intentionally fictional; no URL is requested and no archive is mounted.
fn review_catalog() -> Catalog {
    let mut entries = Vec::new();
    for (source, names) in [
        (0, vec!["Arcade Flight (1985)(Review Studio)(en).zip"]),
        (1, vec!["Arcade Flight (1985)(Review Studio)(en).zip"]),
        (2, vec!["Castle Voyage (1987)(Review Studio)(ja).zip"]),
        (
            3,
            vec![
                "Adventure Chronicle (1989)(Review Studio)(en)(Disk 1 of 3)(Opening Disk).zip",
                "Adventure Chronicle (1989)(Review Studio)(en)(Disk 2 of 3)(Game Disk A).zip",
                "Adventure Chronicle (1989)(Review Studio)(en)(Disk 3 of 3)(Game Disk B).zip",
                "Adventure Chronicle (1989)(Review Studio)(ja)(Disk 1 of 3)(Opening Disk).zip",
                "Adventure Chronicle (1989)(Review Studio)(ja)(Disk 2 of 3)(Game Disk A).zip",
                "Adventure Chronicle (1989)(Review Studio)(ja)(Disk 3 of 3)(Game Disk B).zip",
            ],
        ),
        (4, vec!["Crystal Flight (2025)(Review Studio)(en).zip"]),
        (5, vec!["Crystal Flight (2025)(Review Studio)(en).zip"]),
    ] {
        for filename in names {
            entries
                .push(CatalogEntry::from_filename(CatalogSource::ALL[source], filename).unwrap());
        }
    }
    Catalog { entries }
}

fn review_installed(root: &Path) -> Vec<InstalledSet> {
    [
        (
            MachineGeneration::Msx2,
            MediaKind::Disk,
            "Adventure Chronicle",
            "English",
            vec![
                "Adventure - Opening.dsk",
                "Adventure - Game A.dsk",
                "Adventure - Game B.dsk",
            ],
        ),
        (
            MachineGeneration::Msx,
            MediaKind::Rom,
            "Arcade Flight",
            "English",
            vec!["Arcade Flight.rom"],
        ),
        (
            MachineGeneration::Msx,
            MediaKind::Disk,
            "Arcade Flight",
            "English",
            vec!["Arcade Flight.dsk"],
        ),
        (
            MachineGeneration::Msx2,
            MediaKind::Rom,
            "Castle Voyage",
            "Japanese",
            vec!["Castle Voyage.rom"],
        ),
        (
            MachineGeneration::Msx2Plus,
            MediaKind::Rom,
            "Crystal Flight",
            "English",
            vec!["Crystal Flight.rom"],
        ),
        (
            MachineGeneration::Msx2Plus,
            MediaKind::Disk,
            "Crystal Flight",
            "English",
            vec!["Crystal Flight.dsk"],
        ),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (generation, kind, title, language, names))| {
        let directory = root
            .join(if kind == MediaKind::Rom {
                "roms"
            } else {
                "disks"
            })
            .join(format!("authored-review-fixture-{index}"));
        InstalledSet {
            paths: names.into_iter().map(|name| directory.join(name)).collect(),
            kind,
            generation,
            title: title.into(),
            language: Some(language.into()),
            variant: Some("Authored review fixture v1.2".into()),
            source_urls: vec!["https://example.invalid/authored-layout-fixture".into()],
            manifest: directory.join(".msx-media.json"),
            directory,
            manifest_sha256: "a".repeat(64),
            reused: true,
        }
    })
    .collect()
}

#[test]
#[ignore = "opt-in GPU visual review; no native window or input"]
fn render_studio_offscreen() {
    let scratch = TempWorkspace::new("studio-offscreen-review");
    let ctx = Context::default();
    crate::backend::fonts::install(&ctx);
    let mut app = StudioApp::with_output(
        &ctx,
        scratch.path().to_owned(),
        None,
        Err("Audio device deliberately disabled for offscreen review".into()),
        false,
    );
    app.snapshot = Some(app.session.as_ref().unwrap().snapshot());
    let mut gpu = Offscreen::new();
    app.gpu_format = Some(wgpu::TextureFormat::Rgba8Unorm);
    let retained = retention_directory().unwrap();
    let mut capture = |app: &mut StudioApp, name: &str, size| {
        let rgb = gpu.capture(&ctx, app, size);
        write_capture(scratch.path(), name, size, &rgb);
        if let Some(directory) = &retained {
            write_capture(directory, name, size, &rgb);
        }
        println!("captured {name}: {}x{}", size[0], size[1]);
    };
    capture(&mut app, "off-1400x900", [1400, 900]);
    capture(&mut app, "off-900x600", [900, 600]);

    let bios = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../local/bios")
        .canonicalize()
        .unwrap();
    assert!(app.send(Command::SetSpeed(1600)));
    assert!(app.select_bios_directory(bios.clone()));
    let deadline = Instant::now() + Duration::from_secs(45);
    loop {
        let state = app.session.as_ref().unwrap().snapshot();
        if state.screen_text.contains("BASIC")
            && state.screen_text.lines().any(|line| line.trim() == "Ok")
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "real Sony BASIC did not boot: {:?}",
            state.error
        );
        thread::sleep(Duration::from_millis(10));
    }
    assert!(app.send(Command::SetPaused(true)));
    let paused = await_snapshot(&app, |s| s.paused);
    assert!(app.send(Command::StepFrame));
    let first = await_snapshot(&app, |s| s.frames > paused.frames);
    assert!(app.send(Command::StepFrame));
    let basic = await_snapshot(&app, |s| s.frames > first.frames && s.video.is_some());
    app.accept_snapshot(&ctx, basic.clone());
    capture(&mut app, "basic-1400x900", [1400, 900]);

    // Real complete guest pixels; media entries below are labelled layout-only
    // snapshot fixtures, never mounted game images or compatibility evidence.
    let mut layout = (*basic).clone();
    layout.disk = Some(DiskSnapshot {
        path: scratch.join("Adventure - Disk 1.dsk"),
        dirty: true,
        write_protected: false,
        busy: false,
    });
    layout.devices.disk_present = true;
    layout.devices.disk_selected = true;
    layout.devices.disk_motor = false;
    layout.cartridges[0] = Some(CartridgeSnapshot {
        path: scratch.join("Music cartridge.rom"),
        kind: MapperKind::FmPac,
        dirty: false,
        save_path: Some(scratch.join("music-cartridge.sram")),
        detection: None,
    });
    layout.cartridges[1] = Some(CartridgeSnapshot {
        path: scratch.join("Arcade cartridge.rom"),
        kind: MapperKind::KonamiScc,
        dirty: false,
        save_path: None,
        detection: None,
    });
    layout.status = "Paused for offscreen visual review".into();
    layout.cassette = Some(msx_session::TapeSnapshot {
        path: Some(scratch.join("Authored cassette layout fixture.cas")),
        position_cycles: 180_000,
        duration_cycles: 600_000,
        motor_on: true,
        recording: false,
        recorded_edges: 2048,
        dropped: 0,
    });
    layout.state_branch = Some(msx_session::StateBranch {
        id: "authored-review-branch".into(),
        saves_directory: scratch.join("local/saves/authored-review-branch"),
        disks_directory: scratch.join("local/disks/authored-review-branch"),
    });
    layout.last_state_path = Some(scratch.join("local/states/authored-review.msxstate"));
    app.snapshot = Some(Arc::new(layout));
    for (name, size) in [
        ("basic-media-1400x900", [1400, 900]),
        ("basic-media-1280x820", [1280, 820]),
        ("basic-media-900x600", [900, 600]),
    ] {
        capture(&mut app, name, size);
    }
    app.tools_open = true;
    for (tab, label) in [
        (super::super::controls::ToolTab::Input, "input"),
        (
            super::super::controls::ToolTab::PictureSound,
            "picture-sound",
        ),
        (super::super::controls::ToolTab::Diagnostics, "diagnostics"),
        (super::super::controls::ToolTab::Session, "state-tape"),
    ] {
        app.tools_tab = tab;
        for size in [[1400, 900], [900, 600]] {
            capture(
                &mut app,
                &format!("tools-{label}-{}x{}", size[0], size[1]),
                size,
            );
        }
    }
    app.tools_open = false;
    app.open_disk_queue_editor();
    app.disk_queue_editor = Some(vec![
        scratch.join("Adventure - Disk 1.dsk"),
        scratch.join("Adventure - Disk 2.dsk"),
        scratch.join("A long descriptive user save disk name.dsk"),
    ]);
    app.disk_queue_transaction.submitted(Err(
        "Review fixture: the second image is unavailable. The draft is preserved.".into(),
    ));
    capture(&mut app, "queue-error-900x600", [900, 600]);
    app.cancel_disk_queue_editor();
    app.confirmation = Some(Confirmation::Reset);
    app.confirmation_transaction.submitted(Err(
        "Review fixture: the save destination changed. Keep working or repair it and retry.".into(),
    ));
    capture(&mut app, "confirmation-error-900x600", [900, 600]);
    // Add Library review states after the original fourteen captures so none
    // of their renderer, fixture or settling behavior changes.
    app.confirmation = None;
    app.confirmation_transaction = Default::default();
    let catalog = review_catalog();
    let mut downloads = review_installed(scratch.path());
    downloads.retain(|set| {
        set.title == "Adventure Chronicle"
            || set.kind == MediaKind::Rom && set.title != "Castle Voyage"
    });
    let groups = catalog.groups("", None, None);
    for set in &mut downloads {
        if set.title == "Adventure Chronicle" {
            set.language = Some("Japanese".into());
        }
        let group = groups
            .iter()
            .find(|group| {
                group.title == set.title
                    && group.machine == set.generation
                    && group.kind == set.kind
            })
            .unwrap();
        let release = group
            .releases
            .iter()
            .find(|release| Some(release.language.to_string()) == set.language)
            .unwrap();
        set.source_urls = release
            .entries
            .iter()
            .map(|entry| entry.download_url().unwrap())
            .collect();
    }
    app.library.set_review_downloads(downloads.clone());
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    app.library
        .set_review_catalog_snapshot(msx_media_library::CatalogSnapshot {
            catalog: catalog.clone(),
            fetched_at_unix_secs: now - 3600,
            origin: msx_media_library::CatalogOrigin::Cache,
            warning: None,
        });
    for size in [[1400, 900], [900, 600]] {
        capture(
            &mut app,
            &format!("library-browse-{}x{}", size[0], size[1]),
            size,
        );
    }
    app.library.set_review_catalog_snapshot(msx_media_library::CatalogSnapshot{catalog,fetched_at_unix_secs:now-9*86400,origin:msx_media_library::CatalogOrigin::StaleCache,warning:Some("Review fixture: connection unavailable. The saved catalog and downloaded games remain available.".into())});
    for size in [[1400, 900], [900, 600]] {
        capture(
            &mut app,
            &format!("library-saved-offline-{}x{}", size[0], size[1]),
            size,
        );
    }
    app.library.set_review_installed(downloads);
    for size in [[1400, 900], [900, 600]] {
        capture(
            &mut app,
            &format!("library-installed-{}x{}", size[0], size[1]),
            size,
        );
    }
    if let Some(directory) = retained {
        fs::write(directory.join("REVIEW.txt"), format!("Official egui_wgpu offscreen rendering. No native window/input.\nAdapter: {}\nBASIC pixels: real Sony BIOS from {}.\nMedia bays/error messages: explicitly authored layout fixtures, not mounted games.\nState/tape metadata: authored branch, path, motor, progress and recording counters; no state/tape loaded or recorded by this visual fixture.\nLibrary Browse/Installed: fictional authored metadata using File-Hunter filename conventions; complete English/Japanese three-disk alternatives and all six generation/media source categories. Installed paths, fictional File-Hunter source URLs, timestamps, offline warnings and sidecar digests are display fixtures; no files scanned, downloaded or played. Downloaded status matches exact authored release URL sets: the Japanese Adventure is downloaded while selected English is not; other rows include downloaded and absent releases.\nHeadless audio deliberately disabled. DPI=1.\n", gpu.adapter, bios.display())).unwrap();
        println!("REVIEW_OUTPUT={}", directory.display());
    }
}

#[cfg(test)]
#[path = "app/uhd_tests.rs"]
mod uhd_tests;
