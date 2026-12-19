//! Native runtime acceptance uses imported Sony BIOS files and ordinary key
//! matrix input. Missing assets are failures; ROM/RAM are never patched.
use msx_session::{Command, SessionConfig, SessionHandle, Snapshot};
use sony_msx::audio::live::PcmQueue;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

mod scratch {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/support/temp_workspace.rs"
    ));
}
use scratch::TempWorkspace;

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}
struct Worker(SessionHandle);
impl std::ops::Deref for Worker {
    type Target = SessionHandle;
    fn deref(&self) -> &SessionHandle {
        &self.0
    }
}
impl std::ops::DerefMut for Worker {
    fn deref_mut(&mut self) -> &mut SessionHandle {
        &mut self.0
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let until = Instant::now() + Duration::from_secs(8);
        while !self.0.is_finished() && Instant::now() < until {
            let _ = self.0.send(Command::Shutdown { discard: true });
            std::thread::sleep(Duration::from_millis(2));
        }
        let _ = self.0.join_finished();
    }
}
fn wait(
    handle: &SessionHandle,
    timeout: Duration,
    predicate: impl Fn(&Snapshot) -> bool,
) -> Arc<Snapshot> {
    let deadline = Instant::now() + timeout;
    loop {
        let snapshot = handle.snapshot();
        if predicate(&snapshot) {
            return snapshot;
        }
        if Instant::now() >= deadline || handle.is_finished() {
            let _ = handle.send(Command::Shutdown { discard: true });
            panic!(
                "runtime condition timed out: status={},error={:?},bios={:?},cycles={},frames={},pc={:04x},screen={:?}",
                snapshot.status,
                snapshot.error,
                snapshot.bios_error,
                snapshot.cycles,
                snapshot.frames,
                snapshot.pc,
                snapshot.screen_text
            );
        }
        std::thread::sleep(Duration::from_millis(3));
    }
}

#[test]
fn sony_bios_boots_in_worker_types_basic_and_captures_without_resetting_for_audio_retry() {
    let root = workspace();
    for (filename, size) in sony_msx::machine::BiosImages::FILES {
        let path = root.join("local/bios").join(filename);
        assert_eq!(
            std::fs::metadata(&path)
                .expect("import local Sony BIOS assets before native runtime tests")
                .len(),
            size as u64
        );
    }
    let scratch = TempWorkspace::new("session-native-basic");
    let directory = scratch.join("artifacts/native-capture");
    let mut config = SessionConfig::for_workspace(scratch.path().to_path_buf());
    config.bios_directory = root.join("local/bios");
    config.speed_percent = 1600;
    let queue = PcmQueue::new(512).unwrap();
    config.live_queue = Some(queue.clone());
    let mut handle = Worker(SessionHandle::spawn(config).unwrap());
    let basic = wait(&handle, Duration::from_secs(15), |snapshot| {
        snapshot.screen_text.contains("BASIC")
            && snapshot.screen_text.lines().any(|line| line.trim() == "Ok")
    });
    assert!(basic.running && !basic.shutdown_complete);
    let video = basic.video.as_ref().expect("completed native video frame");
    assert_eq!(video.pixels.len(), video.width * video.height * 3);
    assert!([256, 512].contains(&video.width));
    assert!([192, 212, 384, 424].contains(&video.height));
    handle.send(Command::TypeText("PRINT 2+2".into())).unwrap();
    let printed = wait(&handle, Duration::from_secs(10), |snapshot| {
        !snapshot.typing && snapshot.screen_text.lines().any(|line| line.trim() == "4")
    });
    assert!(
        printed
            .screen_text
            .to_ascii_uppercase()
            .contains("PRINT 2+2")
    );
    assert!(queue.metrics().produced > 0);
    assert!(queue.metrics().queued <= 512);

    handle.send(Command::SetPaused(true)).unwrap();
    let paused = wait(&handle, Duration::from_secs(2), |snapshot| {
        snapshot.paused && !snapshot.typing
    });
    let fresh = PcmQueue::new(1024).unwrap();
    let revision = paused.revision;
    handle
        .send(Command::SetAudioOutput {
            queue: Some(fresh.clone()),
            sample_rate: 48000,
        })
        .unwrap();
    let reconnected = wait(&handle, Duration::from_secs(2), |snapshot| {
        snapshot.revision > revision
            && snapshot
                .metrics
                .pcm
                .is_some_and(|metrics| metrics.capacity == 1024)
    });
    assert_eq!(reconnected.cycles, paused.cycles);
    assert_eq!(reconnected.frames, paused.frames);
    assert!(Arc::ptr_eq(
        reconnected.video.as_ref().unwrap(),
        paused.video.as_ref().unwrap()
    ));
    assert_eq!(queue.metrics().queued, 0);
    assert_eq!(fresh.metrics().queued, 0);
    let revision = reconnected.revision;
    handle
        .send(Command::SetAudioOutput {
            queue: None,
            sample_rate: 44100,
        })
        .unwrap();
    let rejected = wait(&handle, Duration::from_secs(2), |snapshot| {
        snapshot.revision > revision && snapshot.error.is_some()
    });
    assert_eq!(rejected.cycles, paused.cycles);
    assert!(rejected.error.as_ref().unwrap().contains("new session"));

    handle.send(Command::SetTrace(true)).unwrap();
    wait(&handle, Duration::from_secs(2), |snapshot| {
        snapshot.trace_enabled
    });
    handle.send(Command::StepFrame).unwrap();
    wait(&handle, Duration::from_secs(2), |snapshot| {
        snapshot.frames > paused.frames && snapshot.paused
    });
    let capture_directory = directory.join("capture");
    handle
        .send(Command::Capture {
            directory: capture_directory.clone(),
        })
        .unwrap();
    wait(&handle, Duration::from_secs(2), |snapshot| {
        snapshot.status.starts_with("Capture written:") && !snapshot.busy
    });
    let files: Vec<_> = std::fs::read_dir(&capture_directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    let png = files
        .iter()
        .find(|path| path.extension().is_some_and(|extension| extension == "png"))
        .unwrap();
    assert!(
        std::fs::read(png)
            .unwrap()
            .starts_with(b"\x89PNG\r\n\x1a\n")
    );
    let cpu = files
        .iter()
        .find(|path| path.extension().is_some_and(|extension| extension == "tsv"))
        .unwrap();
    assert!(
        std::fs::read_to_string(cpu)
            .unwrap()
            .contains("kind\tsequence\tcycle")
    );
    handle.send(Command::Shutdown { discard: false }).unwrap();
    wait(&handle, Duration::from_secs(2), |snapshot| {
        snapshot.shutdown_complete
    });
    let deadline = Instant::now() + Duration::from_secs(2);
    while !handle.join_finished().unwrap() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn consecutive_physical_key_edges_reach_the_sony_bios_once_and_preserve_shift_order() {
    let scratch = TempWorkspace::new("session-native-physical-taps");
    let mut config = SessionConfig::for_workspace(scratch.path().to_path_buf());
    config.bios_directory = workspace().join("local/bios");
    config.speed_percent = 1600;
    let mut handle = Worker(SessionHandle::spawn(config).unwrap());
    let basic = wait(&handle, Duration::from_secs(15), |snapshot| {
        snapshot.screen_text.contains("BASIC")
            && snapshot.screen_text.lines().any(|line| line.trim() == "Ok")
    });
    assert!(
        !basic.devices.caps_led,
        "fresh Sony BASIC starts with CAPS released"
    );
    handle.send(Command::SetSpeed(100)).unwrap();
    let key = |row, column, pressed| {
        handle
            .send(Command::Key {
                row,
                column,
                pressed,
            })
            .unwrap();
    };
    // A native GUI frame can contain both down and up. Repeated down events
    // from the host must not turn this into repeated guest characters.
    key(2, 6, true);
    key(2, 6, true);
    key(2, 6, true);
    key(2, 6, false);
    let first = wait(&handle, Duration::from_secs(5), |snapshot| {
        snapshot.screen_text.lines().any(|line| line.trim() == "a")
    });
    let settled = wait(&handle, Duration::from_secs(5), |snapshot| {
        snapshot.frames >= first.frames + 12
    });
    assert!(settled.screen_text.lines().any(|line| line.trim() == "a"));
    assert!(!settled.screen_text.lines().any(|line| line.trim() == "aa"));

    // All these edges may arrive in one worker batch. Shift+A must complete
    // before an unshifted B, without leaving the modifier down.
    key(6, 0, true);
    key(2, 6, true);
    key(2, 6, false);
    key(6, 0, false);
    key(2, 7, true);
    key(2, 7, false);
    wait(&handle, Duration::from_secs(5), |snapshot| {
        snapshot
            .screen_text
            .lines()
            .any(|line| line.trim() == "aAb")
    });
    // A quick repress needs a visible released interval too, or the BIOS
    // sees a single sustained key. Keep both taps in the bounded edge queue.
    for pressed in [true, false, true, false] {
        key(3, 0, pressed);
    }
    let twice = wait(&handle, Duration::from_secs(5), |snapshot| {
        snapshot
            .screen_text
            .lines()
            .any(|line| line.trim() == "aAbcc")
    });
    let settled = wait(&handle, Duration::from_secs(5), |snapshot| {
        snapshot.frames >= twice.frames + 12
    });
    assert!(
        settled
            .screen_text
            .lines()
            .any(|line| line.trim() == "aAbcc")
    );
    handle.send(Command::Shutdown { discard: false }).unwrap();
    wait(&handle, Duration::from_secs(2), |snapshot| {
        snapshot.shutdown_complete
    });
    let deadline = Instant::now() + Duration::from_secs(2);
    while !handle.join_finished().unwrap() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(1));
    }
}
