//! Opt-in end-to-end library/session/Sony-BIOS review. No native UI or OS input.
//! Network is restricted to the seven reviewed missing archives below. Existing
//! user ROMs/sidecars, BIOS and FM-PAC are read only and copied into owned temp.
//! MSX_LIBRARY_BOOT_RETAIN=1 explicitly transfers the marked fixture directory
//! to the operator for subsequent native-app review and cleanup. Otherwise the
//! shared TempWorkspace guard removes fixtures on success and unwind.
//! MSX_LIBRARY_BOOT_BASE optionally selects an existing OS-temp parent.
//! MSX_LIBRARY_BOOT_SEED optionally reuses selected installed fixture sets;
//! when complete, neither catalog nor archive requests are repeated.
use msx_desktop::backend::library::{LibraryJobs, LibraryOutput, LibraryTask};
use msx_media_library::{
    Catalog, CatalogRelease, CatalogSource, InstalledSet, Language, MediaKind, scan_installed,
};
use msx_session::{Command, SessionConfig, SessionHandle, Snapshot};
use sony_msx::{
    devices::cartridge::{MapperKind, detection::DetectionDecision},
    diagnostics::{digest::sha256_hex, image::write_png},
    machine::BiosImages,
};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
mod scratch {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/support/temp_workspace.rs"
    ));
}

const MISSING: [(usize, &[&str]); 5] = [
    (0, &["Digital Invader - aburi6800 (2025).zip"]),
    (1, &["AntiAir (2024)(Inufuto).zip"]),
    (2, &["1942 - Capcom (1987) [GoodMSX] [9].zip"]),
    (3, &["Feedback (1988)(Tecno Soft)(ja).zip"]),
    (
        5,
        &[
            "F-1 Spirit 3D Special (1988)(Konami)(Disk 1 of 3)(Opening Disk).zip",
            "F-1 Spirit 3D Special (1988)(Konami)(Disk 2 of 3)(Game Disk A).zip",
            "F-1 Spirit 3D Special (1988)(Konami)(Disk 3 of 3)(Game Disk B).zip",
        ],
    ),
];

struct Fixture(Option<scratch::TempWorkspace>);
impl Fixture {
    fn root(&self) -> &Path {
        self.0.as_ref().unwrap().path()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if std::env::var_os("MSX_LIBRARY_BOOT_RETAIN").as_deref() == Some(std::ffi::OsStr::new("1"))
            && let Some(workspace) = self.0.take()
        {
            eprintln!("RETAINED_OWNED_FIXTURE={}", workspace.path().display());
            // Explicit ownership transfer: the operator requested these
            // exact marked files remain available after this test exits.
            std::mem::forget(workspace);
        }
    }
}

fn job(jobs: &mut LibraryJobs, task: LibraryTask) -> LibraryOutput {
    jobs.start(task).unwrap();
    let deadline = Instant::now() + Duration::from_secs(180);
    loop {
        if let Some(result) = jobs.poll() {
            return result.unwrap();
        }
        assert!(
            Instant::now() < deadline,
            "library job timed out: {:?}",
            jobs.progress()
        );
        thread::sleep(Duration::from_millis(5));
    }
}

fn release(catalog: &Catalog, index: usize, names: &[&str]) -> CatalogRelease {
    let source = CatalogSource::ALL[index];
    let first = catalog
        .entries
        .iter()
        .find(|entry| entry.source == source && entry.filename == names[0])
        .expect("reviewed catalog fixture exists");
    catalog
        .groups(&first.title, Some(source.machine), Some(source.kind))
        .into_iter()
        .flat_map(|group| group.releases)
        .find(|release| {
            release.complete
                && release.entries.len() == names.len()
                && release
                    .entries
                    .iter()
                    .all(|entry| names.contains(&entry.filename.as_str()))
        })
        .expect("the reviewed members form one complete release")
}

fn copied(source: &Path, target: &Path, originals: &mut Vec<(PathBuf, String)>) {
    let bytes = fs::read(source).unwrap();
    originals.push((source.to_owned(), sha256_hex(&bytes)));
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::write(target, bytes).unwrap();
}

fn copy_set(set: &InstalledSet, root: &Path, originals: &mut Vec<(PathBuf, String)>) {
    let family = if set.kind == MediaKind::Rom {
        "roms"
    } else {
        "disks"
    };
    let target = root.join(family).join(set.directory.file_name().unwrap());
    if target.is_dir() {
        assert_eq!(
            sha256_hex(&fs::read(target.join(".msx-media.json")).unwrap()),
            set.manifest_sha256
        );
        return;
    }
    copied(&set.manifest, &target.join(".msx-media.json"), originals);
    for path in &set.paths {
        copied(path, &target.join(path.file_name().unwrap()), originals);
    }
}

fn matches_selection(set: &InstalledSet, source: usize, names: &[&str]) -> bool {
    let urls: Vec<_> = names
        .iter()
        .map(|name| CatalogSource::ALL[source].download_url(name).unwrap())
        .collect();
    set.source_urls == urls
}

struct Worker(SessionHandle);
impl Worker {
    fn new(root: &Path) -> Self {
        let mut config = SessionConfig::for_workspace(root.to_owned());
        config.start_paused = true;
        config.speed_percent = 1600;
        config.startup_fmpac_rom = Some(root.join("roms/fmpac/fmpac.rom"));
        let worker = Self(SessionHandle::spawn(config).unwrap());
        worker.wait(|s| s.running || s.bios_error.is_some());
        worker
    }
    fn wait(&self, condition: impl Fn(&Snapshot) -> bool) -> Arc<Snapshot> {
        let deadline = Instant::now() + Duration::from_secs(90);
        loop {
            let state = self.0.snapshot();
            if condition(&state) {
                return state;
            }
            assert!(
                !self.0.is_finished() && Instant::now() < deadline,
                "worker timeout: status={} frame={} pc={:04x} error={:?}",
                state.status,
                state.frames,
                state.pc,
                state.error
            );
            thread::sleep(Duration::from_millis(2));
        }
    }
    fn successful(&self, command: Command) -> Arc<Snapshot> {
        let id = self.0.send_tracked(command).unwrap();
        let state = self.wait(|s| s.command_results.iter().any(|r| r.id == id));
        let outcome = state.command_results.iter().find(|r| r.id == id).unwrap();
        assert!(
            outcome.result.is_ok(),
            "command failed: {:?}",
            outcome.result
        );
        state
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(8);
        while !self.0.is_finished() && Instant::now() < deadline {
            let _ = self.0.send(Command::Shutdown { discard: true });
            thread::sleep(Duration::from_millis(2));
        }
        let _ = self.0.join_finished();
    }
}

fn preserve_fmpac(state: &Snapshot, path: &Path) {
    let cart = state.cartridges[1]
        .as_ref()
        .expect("FM-PAC stays in slot 2");
    assert_eq!(cart.kind, MapperKind::FmPac);
    assert_eq!(
        cart.path.canonicalize().unwrap(),
        path.canonicalize().unwrap()
    );
}

fn capture(output: &Path, name: &str, state: &Snapshot) -> String {
    let classification = if state.pending_cartridge_choice.is_some() {
        "mapper-choice-required"
    } else if state.error.is_some() {
        "fault"
    } else if state.screen_text.contains("MSX BASIC")
        && state.screen_text.lines().any(|line| line.trim() == "Ok")
    {
        "BASIC"
    } else if state
        .video
        .as_ref()
        .is_none_or(|frame| frame.pixels.iter().all(|&byte| byte == 0))
    {
        "black-or-no-frame"
    } else {
        "graphics-needs-title-gameplay-review"
    };
    if let Some(frame) = &state.video {
        let mut file = fs::File::create(output.join(format!("{name}.png"))).unwrap();
        write_png(&mut file, frame.width, frame.height, &frame.pixels).unwrap();
    }
    let cartridge = state.cartridges[0].as_ref().map(|cart| {
        format!(
            "{:?} {:?}",
            cart.kind,
            cart.detection.as_ref().map(|report| &report.decision)
        )
    });
    fs::write(output.join(format!("{name}.txt")), format!(
        "classification={classification}\nframe={} cycles={} pc={:04x} mode={} paused={}\nstatus={}\nerror={:?}\ncartridge={cartridge:?}\nchoice={:?}\ndisk={:?}\nqueue={:?}\nread_bytes={} written_bytes={}\nFM-PAC={:?}\ntext_layer:\n{}",
        state.frames, state.cycles, state.pc, state.mode, state.paused, state.status, state.error,
        state.pending_cartridge_choice, state.disk, state.disk_queue, state.devices.disk_read_bytes,
        state.devices.disk_written_bytes, state.cartridges[1], state.screen_text)).unwrap();
    classification.into()
}

fn assert_game_frame(state: &Snapshot, title: &str) {
    assert!(state.error.is_none(), "{title}: {:?}", state.error);
    assert!(
        state.bios_error.is_none(),
        "{title}: {:?}",
        state.bios_error
    );
    assert!(
        state.pending_cartridge_choice.is_none(),
        "{title}: mapper choice"
    );
    assert!(
        !(state.screen_text.contains("MSX BASIC")
            && state.screen_text.lines().any(|line| line.trim() == "Ok")),
        "{title}: returned to BASIC"
    );
    let frame = state.video.as_ref().expect("a completed guest frame");
    assert!(frame.width >= 128 && frame.height >= 100);
    assert_eq!(frame.pixels.len(), frame.width * frame.height * 3);
    // Look inside the border: a uniform black/blue/backdrop screen is not a
    // successful boot. This only proves visible content, not title/gameplay.
    let mut colors = BTreeMap::<[u8; 3], usize>::new();
    let mut pixels = 0;
    for y in frame.height / 10..frame.height * 9 / 10 {
        for x in frame.width / 10..frame.width * 9 / 10 {
            let offset = (y * frame.width + x) * 3;
            let rgb = frame.pixels[offset..offset + 3].try_into().unwrap();
            *colors.entry(rgb).or_default() += 1;
            pixels += 1;
        }
    }
    let backdrop = colors.values().copied().max().unwrap();
    assert!(
        pixels - backdrop >= 64,
        "{title}: no meaningful interior pixels"
    );
}

fn expected_rom_mapper(path: &Path) -> MapperKind {
    // Reviewed exact assets, independent of the production detector's table.
    match sha256_hex(&fs::read(path).unwrap()).as_str() {
        "eff7c341f1181892fcda40c2d08838a7e4bdcdac838acf16de89825b736e39e0" => MapperKind::Normal,
        "d8442d2c08958f0bc9be7d2078e3cf07224e1ec3493ddce3215ed8df2bd37b1f"
        | "02cb912e63dec81cccc4e416211077a5189da66fd4c73d94247735aee9a44aa0" => MapperKind::Ascii8,
        "51475af0f566c37ede30981ade8ac638dca1d30b30690250f9c03ac37699d9e3" => MapperKind::Ascii16,
        hash => panic!("unreviewed ROM fixture: {hash}"),
    }
}

fn run_case(root: &Path, output: &Path, index: usize, set: &InstalledSet) -> String {
    let worker = Worker::new(root);
    let fmpac = root.join("roms/fmpac/fmpac.rom");
    preserve_fmpac(&worker.0.snapshot(), &fmpac);
    let command = if set.kind == MediaKind::Rom {
        assert_eq!(set.paths.len(), 1);
        Command::PlayCartridgeAuto {
            path: set.paths[0].clone(),
        }
    } else {
        Command::BootDiskQueue {
            paths: set.paths.clone(),
        }
    };
    let mut state = worker.successful(command);
    preserve_fmpac(&state, &fmpac);
    if state.pending_cartridge_choice.is_some() {
        capture(output, &format!("{index:02}-mapper-choice"), &state);
    }
    assert!(
        state.pending_cartridge_choice.is_none(),
        "{} must select its verified profile automatically",
        set.title
    );
    assert!(state.error.is_none(), "{}: {:?}", set.title, state.error);
    if set.kind == MediaKind::Rom {
        let expected = expected_rom_mapper(&set.paths[0]);
        let cartridge = state.cartridges[0]
            .as_ref()
            .expect("ROM installed in slot 1");
        assert_eq!(cartridge.kind, expected);
        assert_eq!(
            cartridge.detection.as_ref().unwrap().decision,
            DetectionDecision::Automatic(expected)
        );
    }
    assert!(
        !state.paused,
        "Library Play resumes after successful commit"
    );
    let mut last_key = 0u64;
    let limit = if set.kind == MediaKind::Disk {
        7200
    } else {
        4200
    };
    let mut first_capture = false;
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        state = worker.0.snapshot();
        preserve_fmpac(&state, &fmpac);
        if !first_capture && state.frames >= 1800 {
            capture(output, &format!("{index:02}-before-input"), &state);
            first_capture = true;
        }
        if state.frames >= limit || state.error.is_some() {
            break;
        }
        if state.frames >= 1800 && state.frames >= last_key + 300 {
            let return_key = (state.frames / 300).is_multiple_of(2);
            worker.successful(Command::PulseKey {
                row: if return_key { 7 } else { 8 },
                column: if return_key { 7 } else { 0 },
                frames: 5,
            });
            last_key = state.frames;
        }
        assert!(
            Instant::now() < deadline,
            "game frame budget timed out: {} {}",
            set.title,
            state.frames
        );
        thread::sleep(Duration::from_millis(2));
    }
    state = worker.successful(Command::SetPaused(true));
    let class = capture(output, &format!("{index:02}-final"), &state);
    assert_game_frame(&state, &set.title);
    let mut cycle = String::from("not applicable");
    if set.kind == MediaKind::Disk && set.paths.len() > 1 {
        let before = state.clone();
        assert_eq!(before.disk_queue.active_index, Some(0));
        let count = set.paths.len();
        for (step, delta) in std::iter::repeat_n(1i8, count)
            .chain(std::iter::repeat_n(-1i8, count))
            .enumerate()
        {
            let next = worker.successful(Command::CycleDisk { delta });
            assert_eq!(
                (next.pc, next.cycles, next.frames),
                (before.pc, before.cycles, before.frames),
                "cycling never resets or advances the paused CPU"
            );
            assert!(next.paused && next.powered);
            preserve_fmpac(&next, &fmpac);
            let expected = if step < count {
                (step + 1) % count
            } else {
                (count - (step - count + 1) % count) % count
            };
            assert_eq!(next.disk_queue.active_index, Some(expected));
            assert_eq!(next.disk_queue.entries, before.disk_queue.entries);
            assert_eq!(
                next.disk.as_ref().unwrap().path.canonicalize().unwrap(),
                set.paths[expected].canonicalize().unwrap()
            );
            capture(output, &format!("{index:02}-cycle-{:02}", step + 1), &next);
        }
        cycle = "all data disks cycled forward/backward with wrap; CPU unchanged (data gameplay not claimed)".into();
    }
    format!(
        "{index:02} | {} {} | {} | language={:?} | automatic | {class} | frames={} pc={:04x} reads={} | FM-PAC preserved | {cycle}",
        set.generation,
        set.kind,
        set.title,
        set.language,
        state.frames,
        state.pc,
        state.devices.disk_read_bytes
    )
}

#[test]
#[ignore = "Explicit seven-archive real BIOS/game review; no native window/input; retain opt-in"]
fn selected_library_games_boot_with_real_bios_and_fmpac_preserved() {
    let temporary = std::env::temp_dir().canonicalize().unwrap();
    let explicit_base = std::env::var_os("MSX_LIBRARY_BOOT_BASE").map(PathBuf::from);
    let base = explicit_base
        .as_ref()
        .map(|path| {
            path.canonicalize()
                .expect("explicit base must already exist")
        })
        .unwrap_or_else(|| temporary.clone());
    assert!(
        base.starts_with(&temporary),
        "acceptance fixture must stay inside OS temp"
    );
    let fixture = Fixture(Some(if explicit_base.is_some() {
        scratch::TempWorkspace::in_artifacts(&base, "library-real-boot")
    } else {
        scratch::TempWorkspace::new("library-real-boot")
    }));
    let root = fixture.root();
    fs::write(root.join("FIXTURE-OWNERSHIP.txt"), "Owned acceptance fixture, not user saves. Retention is explicitly requested by MSX_LIBRARY_BOOT_RETAIN=1; the operator cleans this exact marked directory after native-app review. No ZIP downloads are retained.\n").unwrap();
    let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let mut originals = Vec::new();
    for (name, _) in BiosImages::FILES {
        copied(
            &project.join("local/bios").join(name),
            &root.join("local/bios").join(name),
            &mut originals,
        );
    }
    copied(
        &project.join("roms/fmpac/fmpac.rom"),
        &root.join("roms/fmpac/fmpac.rom"),
        &mut originals,
    );
    for set in scan_installed(&project)
        .unwrap()
        .sets
        .into_iter()
        .filter(|set| set.title.contains("Lode") || set.title == "R-Type")
    {
        copy_set(&set, root, &mut originals);
    }
    // The native UI may have already installed this exact planned archive.
    // Copy only that reviewed set; never request its ZIP a second time.
    if let Some(seed) = std::env::var_os("MSX_LIBRARY_BOOT_SEED").map(PathBuf::from) {
        for set in scan_installed(&seed)
            .unwrap()
            .sets
            .into_iter()
            .filter(|set| {
                MISSING
                    .iter()
                    .any(|(source, names)| matches_selection(set, *source, names))
            })
        {
            copy_set(&set, root, &mut originals);
        }
    }
    let output = root.join("validation-results");
    fs::create_dir(&output).unwrap();
    println!(
        "LIBRARY_FIXTURE={}\nLIBRARY_BOOT_OUTPUT={}",
        root.display(),
        output.display()
    );
    let mut jobs = LibraryJobs::new(root.to_owned());
    let LibraryOutput::InstalledList(scan) = job(&mut jobs, LibraryTask::Scan) else {
        panic!("scan result")
    };
    assert_eq!(
        scan.sets
            .iter()
            .filter(|set| set.title.contains("Lode") || set.title == "R-Type")
            .count(),
        2,
        "the two user-installed copies are present"
    );
    assert!(scan.warnings.is_empty());
    let mut cases = scan.sets;
    let missing: Vec<_> = MISSING
        .iter()
        .filter(|(source, names)| {
            !cases
                .iter()
                .any(|set| matches_selection(set, *source, names))
        })
        .collect();
    let mut english_groups = None;
    let mut archives_requested = 0;
    if !missing.is_empty() {
        let LibraryOutput::Catalog(snapshot) = job(&mut jobs, LibraryTask::Catalog) else {
            panic!("catalog result")
        };
        let catalog = snapshot.catalog;
        let mut english = 0;
        for group in catalog.groups("", None, None) {
            let available: Vec<_> = group.releases.iter().filter(|r| r.complete).collect();
            if available.iter().any(|r| r.language == Language::English) {
                assert_eq!(
                    group.preferred_release().unwrap().language,
                    Language::English
                );
                english += 1;
            } else if available.iter().any(|r| r.language == Language::Japanese) {
                assert_eq!(
                    group.preferred_release().unwrap().language,
                    Language::Japanese
                );
            }
        }
        english_groups = Some(english);
        for (index, names) in missing {
            let selected = release(&catalog, *index, names);
            archives_requested += selected.entries.len();
            let LibraryOutput::Installed(set) = job(&mut jobs, LibraryTask::Install(selected))
            else {
                panic!("install result")
            };
            cases.push(set);
        }
    }
    assert_eq!(cases.len(), 7);
    let mut report = vec![format!(
        "{archives_requested} unique reviewed archives requested; existing user-ROM copies and seeded releases reused. English-first complete groups checked: {english_groups:?} (None means fully offline fixture reuse). Native FDD, stock 64 KiB, host speed 1600%; guest input only. All exact ROMs must select automatically; faults, BASIC, mapper prompts and blank completed frames fail. Graphics screenshots still require manual title/gameplay classification.\nFixture: {}\n",
        root.display()
    )];
    for (index, set) in cases.iter().enumerate() {
        let LibraryOutput::Verified(verified) = job(&mut jobs, LibraryTask::Verify(set.clone()))
        else {
            panic!("verify result")
        };
        assert_eq!(verified.paths, set.paths);
        for path in &verified.paths {
            report.push(format!(
                "MEDIA | {} | {}",
                path.display(),
                sha256_hex(&fs::read(path).unwrap())
            ));
        }
        let result = run_case(root, &output, index + 1, &verified);
        println!("{result}");
        report.push(result);
        fs::write(output.join("REPORT.txt"), report.join("\n")).unwrap();
    }
    for (path, before) in &originals {
        assert_eq!(
            sha256_hex(&fs::read(path).unwrap()),
            *before,
            "original changed: {}",
            path.display()
        );
    }
    fs::write(
        output.join("source-audit.tsv"),
        originals
            .iter()
            .map(|(path, hash)| format!("{}\t{}\tunchanged", path.display(), hash))
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .unwrap();
    println!(
        "ORIGINAL_ASSET_HASHES_UNCHANGED={}\nLIBRARY_BOOT_OUTPUT={}",
        originals.len(),
        output.display()
    );
}
