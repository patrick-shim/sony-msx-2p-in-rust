//! Independent worker checks with complete synthetic BIOS fixtures. All files
//! live in automatically cleaned OS-temp workspaces, with distinct save roots.
use msx_session::{Command, SendError, SessionConfig, SessionHandle, Snapshot};
use sony_msx::{audio::live::PcmQueue, machine::BiosImages};
use std::{
    fs,
    path::PathBuf,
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

struct Fixture {
    root: PathBuf,
    config: SessionConfig,
    _scratch: TempWorkspace,
}
impl Fixture {
    fn new(program: &[u8]) -> Self {
        let scratch = TempWorkspace::new("session-review");
        let root = scratch.join("artifacts/session-review");
        let bios = root.join("bios");
        fs::create_dir_all(&bios).unwrap();
        for (index, (name, length)) in BiosImages::FILES.into_iter().enumerate() {
            let mut bytes = vec![0; length];
            if index == 0 {
                bytes[..program.len()].copy_from_slice(program);
            }
            fs::write(bios.join(name), bytes).unwrap();
        }
        let mut config = SessionConfig::for_workspace(scratch.path().to_path_buf());
        config.bios_directory = bios;
        config.save_directory = root.join("saves");
        Self {
            root,
            config,
            _scratch: scratch,
        }
    }
    fn spawn(&self) -> Worker {
        Worker(SessionHandle::spawn(self.config.clone()).unwrap())
    }
}
struct Worker(SessionHandle);
impl Worker {
    fn wait(&self, reason: &str, condition: impl Fn(&Snapshot) -> bool) -> Arc<Snapshot> {
        let start = Instant::now();
        loop {
            let snapshot = self.0.snapshot();
            if condition(&snapshot) {
                return snapshot;
            }
            assert!(
                start.elapsed() < Duration::from_secs(8),
                "{reason}; latest status={}, error={:?}, pc={:04x}, frames={}",
                snapshot.status,
                snapshot.error,
                snapshot.pc,
                snapshot.frames
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    fn send(&self, command: Command) {
        self.0.send(command).unwrap();
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(8);
        while !self.0.is_finished() && Instant::now() < deadline {
            match self.0.send(Command::Shutdown { discard: true }) {
                Ok(()) | Err(SendError::Full) => {}
                Err(SendError::Closed) => break,
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = self.0.join_finished();
    }
}

#[test]
fn startup_asset_errors_are_observable_and_can_be_repaired_without_replacing_the_handle() {
    let f = Fixture::new(&[0x00, 0xc3, 0, 0]);
    let mut config = f.config.clone();
    config.bios_directory = f.root.join("missing-bios");
    let worker = Worker(SessionHandle::spawn(config).unwrap());
    worker.wait("missing assets must be reported", |s| {
        s.bios_error.is_some()
    });
    worker.send(Command::LoadBios {
        directory: f.config.bios_directory.clone(),
    });
    worker.wait("repair must boot the existing worker", |s| {
        s.running && s.bios_error.is_none()
    });
    // Recovery preserves the paused state entered on failure. Resume is an
    // explicit UI action rather than an unexpected restart during file repair.
    worker.send(Command::SetPaused(false));
    let ready = worker.wait("repaired machine resumes", |s| s.frames > 1);
    assert!(ready.cycles > 0 && ready.video.is_some());
}

#[test]
fn pause_step_and_immutable_video_snapshots_have_independent_owned_lifetimes() {
    let mut f = Fixture::new(&[0, 0xc3, 0, 0]);
    f.config.start_paused = true;
    let worker = f.spawn();
    let paused = worker.wait("paused startup", |s| s.running && s.paused);
    let cycles = paused.cycles;
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!(worker.0.snapshot().cycles, cycles);
    worker.send(Command::StepFrame);
    let stepped = worker.wait("one frame step", |s| s.frames > paused.frames && s.paused);
    let held = Arc::clone(stepped.video.as_ref().expect("frame step publishes video"));
    let bytes = held.pixels.to_vec();
    worker.send(Command::SetPaused(false));
    worker.wait("resume after frame step", |s| s.frames > stepped.frames + 2);
    assert_eq!(held.pixels.as_ref(), bytes);
    assert_eq!(held.number, stepped.video.as_ref().unwrap().number);
    worker.send(Command::SetPaused(true));
    worker.wait("pause after resume", |s| s.paused);
}

fn keyboard_program() -> Vec<u8> {
    let mut program = vec![0; 0x1010];
    // Mode0, keyboard input; row8 bit0 is SPACE. Distinct polling loops make
    // delivered input independently observable through the published CPU PC.
    program[..11].copy_from_slice(&[0x3e, 0x82, 0xd3, 0xab, 0x3e, 8, 0xd3, 0xaa, 0xc3, 0, 1]);
    program[0x100..0x10a].copy_from_slice(&[0xdb, 0xa9, 0xe6, 1, 0xca, 0, 0x10, 0xc3, 0, 1]);
    program[0x1000..0x100a].copy_from_slice(&[0xdb, 0xa9, 0xe6, 1, 0xc2, 0, 1, 0xc3, 0, 0x10]);
    program
}

#[test]
fn urgent_release_cancels_held_and_stale_queued_presses_even_with_backpressure() {
    let mut f = Fixture::new(&keyboard_program());
    f.config.command_capacity = 1;
    let worker = f.spawn();
    worker.wait("released SPACE loop", |s| {
        s.frames > 1 && (0x100..0x10a).contains(&s.pc)
    });
    worker.send(Command::Key {
        row: 8,
        column: 0,
        pressed: true,
    });
    worker.wait("pressed SPACE loop", |s| (0x1000..0x100a).contains(&s.pc));
    let start = Instant::now();
    let mut full = 0;
    for _ in 0..10_000 {
        if worker.0.send(Command::Key {
            row: 8,
            column: 0,
            pressed: true,
        }) == Err(SendError::Full)
        {
            full += 1;
        }
    }
    assert!(full > 0);
    assert!(start.elapsed() < Duration::from_secs(2));
    assert_eq!(worker.0.send(Command::ReleaseInput), Ok(()));
    let released = worker.wait("urgent release must supersede queued presses", |s| {
        (0x100..0x10a).contains(&s.pc)
    });
    worker.wait("later frames must not replay stale presses", |s| {
        s.frames > released.frames + 3 && (0x100..0x10a).contains(&s.pc)
    });
}

#[test]
fn unconsumed_pcm_stays_bounded_and_pause_invalidates_already_queued_audio() {
    let mut f = Fixture::new(&[0, 0xc3, 0, 0]);
    let queue = PcmQueue::new(17).unwrap();
    f.config.live_queue = Some(queue.clone());
    let worker = f.spawn();
    worker.wait("live audio production", |s| s.frames >= 4);
    let metrics = queue.metrics();
    assert_eq!(metrics.capacity, 17);
    assert!(metrics.queued <= 17);
    assert!(metrics.dropped > 0);
    let flushes = metrics.flushes;
    worker.send(Command::SetPaused(true));
    worker.wait("pause flushes audio", |s| s.paused);
    assert!(queue.metrics().flushes > flushes);
    assert_eq!(queue.metrics().queued, 0);
    let mut output = [7; 32];
    assert_eq!(queue.pull(&mut output), 0);
    assert_eq!(output, [0; 32]);
}

#[test]
fn malformed_disk_loading_keeps_the_previous_mounted_image() {
    let f = Fixture::new(&[0, 0xc3, 0, 0]);
    let good = f.root.join("good.dsk");
    let bad = f.root.join("bad.dsk");
    fs::write(&good, msx_disk_image::DiskImage::formatted_720k().bytes()).unwrap();
    fs::write(&bad, [1; 128]).unwrap();
    let worker = f.spawn();
    worker.wait("boot before mount", |s| s.running && s.frames > 0);
    worker.send(Command::MountDisk {
        path: good.clone(),
        writable: false,
    });
    worker.wait("mount good disk", |s| {
        s.disk.as_ref().is_some_and(|disk| disk.path == good)
    });
    worker.send(Command::MountDisk {
        path: bad,
        writable: false,
    });
    let failed = worker.wait("malformed disk error", |s| s.error.is_some());
    assert_eq!(failed.disk.as_ref().unwrap().path, good);
    assert!(failed.running);
}

#[test]
fn clean_shutdown_is_observable_and_closed_commands_never_block_or_restart_worker() {
    let f = Fixture::new(&[0, 0xc3, 0, 0]);
    let mut worker = f.spawn();
    worker.wait("boot before shutdown", |s| s.running && s.frames > 0);
    assert!(!worker.0.join_finished().unwrap());
    worker.send(Command::Shutdown { discard: false });
    worker.wait("clean shutdown completion", |s| s.shutdown_complete);
    let deadline = Instant::now() + Duration::from_secs(3);
    while !worker.0.is_finished() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(worker.0.join_finished().unwrap());
    assert_eq!(worker.0.send(Command::Boot), Err(SendError::Closed));
}

fn disk_writer_program() -> Vec<u8> {
    fn store(program: &mut Vec<u8>, address: u16, value: u8) {
        let [lo, hi] = address.to_le_bytes();
        program.extend([0x3e, value, 0x32, lo, hi]);
    }
    fn branch(program: &mut Vec<u8>, opcode: u8, target: usize) {
        let [lo, hi] = (target as u16).to_le_bytes();
        program.extend([opcode, lo, hi]);
    }
    let mut program = vec![0x3e, 0xcc, 0xd3, 0xa8];
    store(&mut program, 0xffff, 8); // Slot3 subslot2 supplies the Sony FDC window.
    for (address, value) in [(0x7ffd, 0x80), (0x7ff9, 0), (0x7ffa, 2)] {
        store(&mut program, address, value);
    }
    let ready = program.len();
    program.extend([0x3a, 0xf8, 0x7f, 0xe6, 0x80]);
    branch(&mut program, 0xc2, ready);
    store(&mut program, 0x7ff8, 0xa0);
    program.extend([0x21, 0, 0x20, 0x01, 0, 2]); // HL=ROM payload, BC=512.
    let request = program.len();
    program.extend([0x3a, 0xff, 0x7f, 0xe6, 0x80]);
    branch(&mut program, 0xc2, request);
    program.extend([0x7e, 0x32, 0xfb, 0x7f, 0x23, 0x0b, 0x78, 0xb1]);
    branch(&mut program, 0xc2, request);
    let complete = program.len();
    program.extend([0x3a, 0xff, 0x7f, 0xe6, 0x40]);
    branch(&mut program, 0xc2, complete);
    program.push(0x76);
    program.resize(0x2200, 0);
    program[0x2000..0x2200].fill(0x5a);
    program
}

#[test]
fn failed_save_and_close_preserves_dirty_guest_written_disk_until_conflict_is_repaired() {
    let f = Fixture::new(&disk_writer_program());
    let path = f.root.join("writable.dsk");
    let baseline = msx_disk_image::DiskImage::formatted_720k().bytes().to_vec();
    fs::write(&path, &baseline).unwrap();
    let worker = f.spawn();
    worker.wait("boot before writable mount", |s| s.running && s.frames > 0);
    worker.send(Command::MountDisk {
        path: path.clone(),
        writable: true,
    });
    worker.wait("Z80 writes a complete sector", |s| {
        s.disk.as_ref().is_some_and(|disk| disk.dirty && !disk.busy) && s.pc < 0x100
    });
    worker.send(Command::SetPaused(true));
    worker.wait("pause after guest write", |s| s.paused);
    let mut external = baseline.clone();
    external[1024] = 0xc7;
    fs::write(&path, &external).unwrap();
    worker.send(Command::Shutdown { discard: false });
    let failed = worker.wait("save conflict keeps close pending", |s| {
        s.error.is_some() && s.paused
    });
    assert!(!failed.shutdown_complete);
    assert!(!worker.0.is_finished());
    assert!(failed.disk.as_ref().unwrap().dirty);
    assert_eq!(fs::read(&path).unwrap(), external);
    fs::write(&path, &baseline).unwrap();
    worker.send(Command::Save);
    worker.wait("retry saves after baseline repair", |s| {
        s.disk.as_ref().is_some_and(|disk| !disk.dirty) && s.error.is_none()
    });
    let saved = msx_disk_image::DiskImage::from_bytes(fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved.read_sector(0, 0, 2).unwrap(), [0x5a; 512]);
    worker.send(Command::Shutdown { discard: false });
    worker.wait("successful retry can finish closing", |s| {
        s.shutdown_complete
    });
}

#[test]
fn blank_disk_creation_cannot_overwrite_an_existing_file_or_replace_the_current_mount_on_failure() {
    let f = Fixture::new(&[0, 0xc3, 0, 0]);
    let path = f.root.join("existing.dsk");
    let bytes = msx_disk_image::DiskImage::formatted_720k().bytes().to_vec();
    fs::write(&path, &bytes).unwrap();
    let worker = f.spawn();
    worker.wait("boot before disk creation", |s| s.running && s.frames > 0);
    worker.send(Command::MountDisk {
        path: path.clone(),
        writable: false,
    });
    worker.wait("mount existing file", |s| s.disk.is_some());
    worker.send(Command::NewDisk720K {
        path: Some(path.clone()),
    });
    let failed = worker.wait("create-new collision is reported", |s| s.error.is_some());
    assert_eq!(failed.disk.as_ref().unwrap().path, path);
    assert_eq!(fs::read(&path).unwrap(), bytes);
}
