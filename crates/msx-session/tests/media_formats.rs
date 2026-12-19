//! Public worker transactions preserve mounted media and clocks on failure.
use msx_cassette_image::CAS_MARKER;
use msx_disk_image::DiskImage;
use msx_session::{Command, SessionConfig, SessionHandle, Snapshot};
use sony_msx::machine::BiosImages;
use std::{
    fs,
    path::PathBuf,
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
struct Worker(SessionHandle, Option<scratch::TempWorkspace>);
impl Worker {
    fn new() -> Self {
        let scratch = scratch::TempWorkspace::new("media-formats");
        fs::create_dir_all(scratch.join("local/bios")).unwrap();
        for (name, length) in BiosImages::FILES {
            fs::write(scratch.join("local/bios").join(name), vec![0; length]).unwrap();
        }
        let mut config = SessionConfig::for_workspace(scratch.path().to_owned());
        config.start_paused = true;
        config.software_database = None;
        let worker = Self(SessionHandle::spawn(config).unwrap(), Some(scratch));
        worker.wait(|state| state.running && state.paused);
        worker
    }
    fn path(&self, relative: &str) -> PathBuf {
        self.1.as_ref().unwrap().join(relative)
    }
    fn wait(&self, condition: impl Fn(&Snapshot) -> bool) -> Arc<Snapshot> {
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            let state = self.0.snapshot();
            if condition(&state) {
                return state;
            }
            assert!(
                Instant::now() < deadline && !self.0.is_finished(),
                "{} {:?}",
                state.status,
                state.error
            );
            thread::sleep(Duration::from_millis(2));
        }
    }
    fn command(&self, command: Command) -> (Arc<Snapshot>, Result<(), String>) {
        let id = self.0.send_tracked(command).unwrap();
        let state = self.wait(|state| state.command_results.iter().any(|result| result.id == id));
        let result = state
            .command_results
            .iter()
            .find(|result| result.id == id)
            .unwrap()
            .result
            .clone();
        (state, result)
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let end = Instant::now() + Duration::from_secs(8);
        while !self.0.is_finished() && Instant::now() < end {
            let _ = self.0.send(Command::Shutdown { discard: true });
            thread::sleep(Duration::from_millis(2));
        }
        let joined = self.0.join_finished();
        if matches!(joined, Ok(false))
            && let Some(scratch) = self.1.take()
        {
            eprintln!(
                "Retained owned fixture for unjoined worker: {}",
                scratch.path().display()
            );
            std::mem::forget(scratch);
        }
        if !thread::panicking() {
            assert!(matches!(joined, Ok(true)), "{joined:?}");
        }
    }
}
#[test]
fn cassette_mount_decode_failure_rewind_recording_and_eject_are_acknowledged_without_reset() {
    let worker = Worker::new();
    let path = worker.path("input.cas");
    let mut bytes = CAS_MARKER.to_vec();
    bytes.extend_from_slice(&[0xd0; 10]);
    bytes.extend_from_slice(b"PROBE ");
    fs::write(&path, &bytes).unwrap();
    let before = worker.0.snapshot();
    let (mounted, result) = worker.command(Command::MountCassette {
        path: path.clone(),
        baud: 1200,
    });
    assert!(result.is_ok(), "{result:?}");
    let tape = mounted.cassette.as_ref().unwrap();
    assert_eq!(
        tape.path.as_deref(),
        Some(path.canonicalize().unwrap().as_path())
    );
    assert!(tape.duration_cycles > 0);
    assert_eq!((mounted.cycles, mounted.pc), (before.cycles, before.pc));
    let (failed, result) = worker.command(Command::MountCassette {
        path: path.clone(),
        baud: 1234,
    });
    assert!(result.is_err());
    assert_eq!(failed.cassette.as_ref().unwrap().path, tape.path);
    let bad = worker.path("invalid.wav");
    fs::write(&bad, b"not PCM").unwrap();
    let (failed, result) = worker.command(Command::MountCassette {
        path: bad,
        baud: 1200,
    });
    assert!(result.is_err());
    assert_eq!(
        failed.cassette.as_ref().unwrap().duration_cycles,
        tape.duration_cycles
    );
    assert!(worker.command(Command::RewindCassette).1.is_ok());
    let (started, result) = worker.command(Command::StartCassetteRecording);
    assert!(result.is_ok());
    assert!(started.cassette.as_ref().unwrap().recording);
    let (stopped, result) = worker.command(Command::StopCassetteRecording);
    assert!(result.is_ok());
    assert!(!stopped.cassette.as_ref().unwrap().recording);
    let output = worker.path("local/saves/tapes/empty.wav");
    assert!(
        worker
            .command(Command::SaveCassetteRecording {
                path: output.clone()
            })
            .1
            .is_err()
    );
    assert!(!output.exists());
    let (ejected, result) = worker.command(Command::EjectCassette);
    assert!(result.is_ok());
    assert!(ejected.cassette.as_ref().unwrap().path.is_none());
    assert_eq!(fs::read(path).unwrap(), bytes);
}
#[test]
fn protected_dmk_import_creates_an_unlocked_container_copy_and_retains_original() {
    let worker = Worker::new();
    let path = worker.path("source.dmk");
    let bytes = DiskImage::formatted_720k().to_dmk_bytes(true).unwrap();
    fs::write(&path, &bytes).unwrap();
    assert!(
        worker
            .command(Command::MountDisk {
                path: path.clone(),
                writable: false
            })
            .1
            .is_ok()
    );
    let before = worker.0.snapshot();
    let (state, result) = worker.command(Command::SetDiskWriteProtected(false));
    assert!(result.is_err());
    assert!(state.disk.as_ref().unwrap().write_protected);
    let (state, result) = worker.command(Command::ImportDisk {
        source: path.clone(),
        writable: true,
    });
    assert!(result.is_ok(), "{result:?}");
    let copy = state.disk.as_ref().unwrap();
    assert!(!copy.write_protected);
    assert_eq!(copy.path.extension().unwrap(), "dmk");
    assert_ne!(copy.path, path);
    assert!(
        !DiskImage::from_dmk(fs::read(&copy.path).unwrap())
            .unwrap()
            .image_write_protected()
    );
    assert_eq!((state.cycles, state.pc), (before.cycles, before.pc));
    assert_eq!(fs::read(path).unwrap(), bytes);
}
