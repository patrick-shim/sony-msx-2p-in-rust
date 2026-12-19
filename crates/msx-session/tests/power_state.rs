//! POWER is independent of pause/worker lifetime and commits saves before Off.
use msx_session::{Command, DeviceIndicators, SendError, SessionConfig, SessionHandle, Snapshot};
use sony_msx::{audio::live::PcmQueue, devices::cartridge::MapperKind, machine::BiosImages};
use std::{
    fs,
    io::Write,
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

struct Worker {
    handle: SessionHandle,
    root: PathBuf,
    queue: PcmQueue,
    _scratch: TempWorkspace,
}
impl Worker {
    fn new(program: &[u8]) -> Self {
        let scratch = TempWorkspace::new("power-state");
        let root = scratch.path().to_path_buf();
        fs::create_dir_all(root.join("local/bios")).unwrap();
        for (index, (name, length)) in BiosImages::FILES.into_iter().enumerate() {
            let mut bytes = vec![0; length];
            if index == 0 {
                bytes[..program.len()].copy_from_slice(program);
            }
            create(&root.join("local/bios").join(name), &bytes);
        }
        let queue = PcmQueue::new(32).unwrap();
        let mut config = SessionConfig::for_workspace(root.clone());
        config.start_paused = true;
        config.live_queue = Some(queue.clone());
        let worker = Self {
            handle: SessionHandle::spawn(config).unwrap(),
            root,
            queue,
            _scratch: scratch,
        };
        worker.wait(|s| s.powered && s.running && s.paused);
        worker
    }
    fn wait(&self, test: impl Fn(&Snapshot) -> bool) -> Arc<Snapshot> {
        let until = Instant::now() + Duration::from_secs(8);
        loop {
            let s = self.handle.snapshot();
            if test(&s) {
                return s;
            }
            assert!(
                Instant::now() < until,
                "status={} error={:?} PC={:04x}",
                s.status,
                s.error,
                s.pc
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    fn command(&self, command: Command) -> Arc<Snapshot> {
        let before = self.handle.snapshot().metrics.commands_processed;
        self.handle.send(command).unwrap();
        self.wait(|s| s.metrics.commands_processed > before && !s.busy)
    }
    fn step(&self) -> Arc<Snapshot> {
        let before = self.handle.snapshot().frames;
        self.handle.send(Command::StepFrame).unwrap();
        self.wait(|s| s.frames > before && s.paused)
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let until = Instant::now() + Duration::from_secs(5);
        while !self.handle.is_finished() && Instant::now() < until {
            match self.handle.send(Command::Shutdown { discard: true }) {
                Ok(()) | Err(SendError::Full) => {}
                Err(SendError::Closed) => break,
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let _ = self.handle.join_finished();
    }
}
fn create(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .unwrap()
        .write_all(bytes)
        .unwrap();
}
fn store(program: &mut Vec<u8>, address: u16, value: u8) {
    program.extend([0x3e, value, 0x32]);
    program.extend(address.to_le_bytes());
}
fn branch(program: &mut Vec<u8>, opcode: u8, target: usize) {
    program.push(opcode);
    program.extend((target as u16).to_le_bytes());
}

#[test]
fn power_off_blanks_outputs_freezes_step_and_keeps_worker_alive_then_boot_cold_starts() {
    // Mode0 outputs C6 low: actual CAPS lamp on, then a CPU loop.
    let worker = Worker::new(&[0x3e, 0x82, 0xd3, 0xab, 0x3e, 0, 0xd3, 0xaa, 0xc3, 8, 0]);
    for _ in 0..4 {
        worker.step();
    }
    let before = worker.handle.snapshot();
    assert!(before.devices.caps_led);
    let old_frame = before.video.clone().unwrap();
    let old_pixels = old_frame.pixels.to_vec();
    worker.queue.push(321);
    let flushes = worker.queue.metrics().flushes;
    let off = worker.command(Command::PowerOff);
    assert!(!off.powered && !off.running && !off.shutdown_complete);
    assert!(off.video.is_none() && off.screen_text.is_empty());
    assert_eq!(off.devices, DeviceIndicators::default());
    assert_eq!(
        (off.cycles, off.frames, off.pc),
        (before.cycles, before.frames, before.pc)
    );
    assert_eq!(
        (off.metrics.emulated_hz, off.metrics.presentation_fps),
        (0.0, 0.0)
    );
    assert_eq!(worker.queue.metrics().queued, 0);
    assert!(worker.queue.metrics().flushes > flushes);
    assert!(!worker.handle.is_finished());
    worker.command(Command::SetPaused(false));
    let rejected = worker.command(Command::StepFrame);
    assert!(rejected.error.as_ref().unwrap().contains("POWER On"));
    worker.command(Command::Key {
        row: 8,
        column: 0,
        pressed: true,
    });
    std::thread::sleep(Duration::from_millis(30));
    let idle = worker.handle.snapshot();
    assert_eq!(
        (idle.cycles, idle.frames, idle.pc),
        (off.cycles, off.frames, off.pc)
    );
    assert_eq!(old_frame.pixels.as_ref(), old_pixels);
    let on = worker.command(Command::Boot);
    assert!(on.powered && on.running && !on.paused && on.error.is_none());
    assert!(on.cycles < before.cycles && on.frames < before.frames);
    worker.command(Command::SetPaused(true));
    let reset = worker.command(Command::PowerReset);
    assert!(reset.powered && reset.paused);
    assert_eq!((reset.cycles, reset.frames, reset.pc), (0, 0, 0));
}

#[test]
fn power_off_saves_battery_and_cold_on_retains_cartridge_disk_and_memory_profile() {
    let mut program = vec![0x3e, 0xc4, 0xd3, 0xa8];
    for (address, value) in [(0x5ffe, 0x4d), (0x5fff, 0x69), (0x4000, 0x5a), (0x5ffe, 0)] {
        store(&mut program, address, value);
    }
    program.push(0x76);
    let worker = Worker::new(&program);
    worker.command(Command::SetRamBytes(131072));
    let disk = worker.root.join("local/disks/retained.dsk");
    let disk_bytes = msx_disk_image::DiskImage::formatted_720k().bytes().to_vec();
    create(&disk, &disk_bytes);
    worker.command(Command::MountDisk {
        path: disk.clone(),
        writable: true,
    });
    let rom = worker.root.join("fm.rom");
    create(&rom, &vec![0xff; 16384]);
    worker.command(Command::MountCartridge {
        slot: 1,
        path: rom.clone(),
        kind: MapperKind::FmPac,
    });
    let dirty = worker.step();
    assert!(dirty.cartridges[0].as_ref().unwrap().dirty);
    let save = dirty.cartridges[0]
        .as_ref()
        .unwrap()
        .save_path
        .clone()
        .unwrap();
    let off = worker.command(Command::PowerOff);
    assert!(!off.powered && !off.cartridges[0].as_ref().unwrap().dirty);
    assert_eq!(fs::read(&save).unwrap()[16], 0x5a);
    assert_eq!(
        off.disk.as_ref().unwrap().path.canonicalize().unwrap(),
        disk
    );
    assert!(!off.disk.as_ref().unwrap().write_protected);
    assert_eq!(fs::read(&disk).unwrap(), disk_bytes);
    worker.command(Command::Boot);
    worker.wait(|s| s.powered && s.devices.cpu_halted && s.frames > 1);
    let restored = worker.command(Command::SetPaused(true));
    assert_eq!(restored.ram_bytes, 131072);
    assert_eq!(
        restored.disk.as_ref().unwrap().path.canonicalize().unwrap(),
        disk
    );
    assert_eq!(
        restored.cartridges[0]
            .as_ref()
            .unwrap()
            .path
            .canonicalize()
            .unwrap(),
        rom
    );
    assert!(
        !restored.cartridges[0].as_ref().unwrap().dirty,
        "writing the same guest SRAM value after cold boot stays clean"
    );
}

#[test]
fn failed_power_off_preserves_dirty_battery_clock_transport_video_and_pcm_until_retry() {
    let mut program = vec![0x3e, 0xc4, 0xd3, 0xa8];
    for (address, value) in [(0x5ffe, 0x4d), (0x5fff, 0x69), (0x4000, 0x5a), (0x5ffe, 0)] {
        store(&mut program, address, value);
    }
    program.push(0x76);
    let worker = Worker::new(&program);
    let rom = worker.root.join("fm.rom");
    create(&rom, &vec![0xff; 16384]);
    worker.command(Command::MountCartridge {
        slot: 1,
        path: rom,
        kind: MapperKind::FmPac,
    });
    let before = worker.step();
    let save = before.cartridges[0]
        .as_ref()
        .unwrap()
        .save_path
        .clone()
        .unwrap();
    let mut external = b"PAC2 BACKUP DATA".to_vec();
    external.resize(8206, 0);
    create(&save, &external);
    worker.queue.push(731);
    let pcm = worker.queue.metrics();
    let failed = worker.command(Command::PowerOff);
    assert!(failed.error.is_some() && failed.powered && failed.running && failed.paused);
    assert_eq!(
        (failed.cycles, failed.frames, failed.pc),
        (before.cycles, before.frames, before.pc)
    );
    assert!(failed.cartridges[0].as_ref().unwrap().dirty);
    assert_eq!(
        failed.video.as_ref().unwrap().number,
        before.video.as_ref().unwrap().number
    );
    assert_eq!(worker.queue.metrics().queued, pcm.queued);
    assert_eq!(worker.queue.metrics().flushes, pcm.flushes);
    assert_eq!(fs::read(&save).unwrap(), external);
    fs::remove_file(&save).unwrap(); // Exactly our concurrently-created test file.
    let off = worker.command(Command::PowerOff);
    assert!(!off.powered && off.error.is_none());
    assert_eq!(fs::read(save).unwrap()[16], 0x5a);
}

#[test]
fn busy_disk_rejects_power_off_without_aborting_or_stepping_and_bad_bios_keeps_power_off() {
    let mut program = vec![0x3e, 0xcc, 0xd3, 0xa8];
    for (address, value) in [(0xffff, 8), (0x7ffd, 0x80), (0x7ffb, 79), (0x7ff8, 0x10)] {
        store(&mut program, address, value);
    }
    program.push(0x76);
    let worker = Worker::new(&program);
    let before = worker.step();
    assert!(before.devices.disk_busy);
    worker.queue.push(123);
    let pcm = worker.queue.metrics();
    let rejected = worker.command(Command::PowerOff);
    assert!(
        rejected
            .error
            .as_ref()
            .unwrap()
            .contains("operation in progress")
    );
    assert!(rejected.powered && rejected.paused && rejected.devices.disk_busy);
    assert_eq!(
        (rejected.cycles, rejected.frames, rejected.pc),
        (before.cycles, before.frames, before.pc)
    );
    assert_eq!(worker.queue.metrics().flushes, pcm.flushes);
    // A cold reset cancels this synthetic seek; Off then succeeds normally.
    worker.command(Command::PowerReset);
    let off = worker.command(Command::PowerOff);
    assert!(!off.powered);
    let bios = worker.root.join("local/bios").join(BiosImages::FILES[1].0);
    let held = bios.with_extension("held");
    fs::rename(&bios, &held).unwrap();
    let failed = worker.command(Command::Boot);
    assert!(!failed.powered && !failed.running && failed.error.is_some());
    assert_eq!(failed.cycles, off.cycles);
    assert!(failed.video.is_none());
    fs::rename(&held, &bios).unwrap();
    let retry = worker.command(Command::Boot);
    assert!(retry.powered && !retry.paused);
}

#[test]
fn guest_disk_write_conflict_keeps_power_on_until_repaired_and_power_off_flushes_exact_sector() {
    let mut program = vec![0x3e, 0xcc, 0xd3, 0xa8];
    for (address, value) in [(0xffff, 8), (0x7ffd, 0x80), (0x7ff9, 0), (0x7ffa, 2)] {
        store(&mut program, address, value);
    }
    let ready = program.len();
    program.extend([0x3a, 0xf8, 0x7f, 0xe6, 0x80]);
    branch(&mut program, 0xc2, ready);
    store(&mut program, 0x7ff8, 0xa0);
    program.extend([0x21, 0, 0x20, 0x01, 0, 2]);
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
    program[0x2000..].fill(0x5a);
    let worker = Worker::new(&program);
    let disk = worker.root.join("local/disks/written.dsk");
    let baseline = msx_disk_image::DiskImage::formatted_720k().bytes().to_vec();
    create(&disk, &baseline);
    worker.command(Command::MountDisk {
        path: disk.clone(),
        writable: true,
    });
    let mut written = None;
    for _ in 0..40 {
        let s = worker.step();
        if s.devices.cpu_halted && s.disk.as_ref().is_some_and(|d| d.dirty && !d.busy) {
            written = Some(s);
            break;
        }
    }
    let before = written.expect("guest must complete the WD2793 sector write");
    assert_eq!(before.devices.disk_written_bytes, 512);
    let mut external = baseline.clone();
    external[1024] = 0xc7;
    fs::write(&disk, &external).unwrap();
    let failed = worker.command(Command::PowerOff);
    assert!(failed.powered && failed.error.is_some() && failed.disk.as_ref().unwrap().dirty);
    assert_eq!(
        (failed.cycles, failed.frames, failed.pc),
        (before.cycles, before.frames, before.pc)
    );
    assert_eq!(fs::read(&disk).unwrap(), external);
    fs::write(&disk, &baseline).unwrap();
    let off = worker.command(Command::PowerOff);
    assert!(!off.powered && !off.disk.as_ref().unwrap().dirty && off.error.is_none());
    let saved = msx_disk_image::DiskImage::from_bytes(fs::read(&disk).unwrap()).unwrap();
    assert_eq!(saved.read_sector(0, 0, 2).unwrap(), [0x5a; 512]);
    assert_eq!(saved.read_sector(0, 0, 3).unwrap(), &baseline[1024..1536]);
    worker.command(Command::Boot);
    assert!(worker.handle.snapshot().disk.is_some());
}
