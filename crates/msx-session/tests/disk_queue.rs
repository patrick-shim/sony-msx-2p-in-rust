//! Queue exchanges use real media transactions, never CPU resets or discard.
use msx_session::{Command, FddMode, MAX_DISK_QUEUE, SessionConfig, SessionHandle, Snapshot};
use sony_msx::machine::BiosImages;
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
    _scratch: TempWorkspace,
}
impl Worker {
    fn new(program: &[u8]) -> Self {
        let scratch = TempWorkspace::new("disk-queue");
        let root = scratch.path().to_owned();
        for (index, (name, size)) in BiosImages::FILES.into_iter().enumerate() {
            let mut bytes = vec![0; size];
            if index == 0 {
                bytes[..program.len()].copy_from_slice(program);
            }
            create(&root.join("local/bios").join(name), &bytes);
        }
        let mut config = SessionConfig::for_workspace(root.clone());
        config.start_paused = true;
        let worker = Self {
            handle: SessionHandle::spawn(config).unwrap(),
            root,
            _scratch: scratch,
        };
        worker.wait(|s| s.running && s.paused);
        worker
    }
    fn wait(&self, test: impl Fn(&Snapshot) -> bool) -> Arc<Snapshot> {
        let end = Instant::now() + Duration::from_secs(8);
        loop {
            let s = self.handle.snapshot();
            if test(&s) {
                return s;
            }
            assert!(
                Instant::now() < end,
                "{} {:?} pc={:04x}",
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
    fn frame(&self) -> Arc<Snapshot> {
        let before = self.handle.snapshot().frames;
        self.handle.send(Command::StepFrame).unwrap();
        self.wait(|s| s.paused && s.frames > before)
    }
    fn disk(&self, name: &str, tag: u8) -> PathBuf {
        let path = self.root.join(name);
        let mut bytes = msx_disk_image::DiskImage::formatted_720k().bytes().to_vec();
        bytes[1024..1536].fill(tag);
        create(&path, &bytes);
        path.canonicalize().unwrap()
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let end = Instant::now() + Duration::from_secs(5);
        while !self.handle.is_finished() && Instant::now() < end {
            let _ = self.handle.send(Command::Shutdown { discard: true });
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
fn assert_unchanged(before: &Snapshot, after: &Snapshot) {
    assert_eq!(
        (before.cycles, before.frames, before.pc),
        (after.cycles, after.frames, after.pc)
    );
    assert_eq!(before.disk_queue, after.disk_queue);
    assert_eq!(
        before
            .disk
            .as_ref()
            .map(|d| (&d.path, d.dirty, d.write_protected)),
        after
            .disk
            .as_ref()
            .map(|d| (&d.path, d.dirty, d.write_protected))
    );
}
fn mounted(snapshot: &Snapshot) -> PathBuf {
    snapshot.disk.as_ref().unwrap().path.canonicalize().unwrap()
}

#[test]
fn ordered_wrap_edit_and_outside_mount_selection_keep_cpu_and_fdd_configuration() {
    let worker = Worker::new(&[0, 0xc3, 0, 0]);
    let paths: Vec<_> = (0..3)
        .map(|i| worker.disk(&format!("originals/{i}.dsk"), i))
        .collect();
    worker.command(Command::SetFddMode(FddMode::Turbo));
    let before = worker.frame();
    let loaded = worker.command(Command::SetDiskQueue {
        paths: paths.clone(),
    });
    assert!(loaded.error.is_none() && loaded.disk.as_ref().unwrap().write_protected);
    assert_eq!(
        (loaded.cycles, loaded.frames, loaded.pc),
        (before.cycles, before.frames, before.pc)
    );
    assert_eq!(loaded.disk_queue.active_index, Some(0));
    assert_eq!(mounted(&loaded), paths[0]);
    assert!(loaded.disk_queue.entries.iter().all(|e| !e.writable));
    for (delta, index) in [(-1, 2), (1, 0), (1, 1), (1, 2), (1, 0)] {
        let s = worker.command(Command::CycleDisk { delta });
        assert_eq!(s.disk_queue.active_index, Some(index));
        assert_eq!(mounted(&s), paths[index]);
        assert_eq!(
            (s.cycles, s.frames, s.pc),
            (before.cycles, before.frames, before.pc)
        );
        assert_eq!(s.fdd_mode, FddMode::Turbo);
    }
    let old = worker.handle.snapshot();
    let edited = worker.command(Command::EditDiskQueue {
        paths: vec![paths[2].clone(), paths[1].clone(), paths[0].clone()],
    });
    assert_eq!(edited.disk_queue.active_index, Some(2));
    assert_eq!(mounted(&edited), paths[0]);
    assert_eq!(
        old.disk_queue.active_index,
        Some(0),
        "old immutable snapshot retains its queue"
    );
    let removed = worker.command(Command::EditDiskQueue {
        paths: paths[1..].to_vec(),
    });
    assert_eq!(removed.disk_queue.active_index, None);
    assert_eq!(mounted(&removed), paths[0]);
    assert_eq!(
        mounted(&worker.command(Command::CycleDisk { delta: -1 })),
        paths[2]
    );
    worker.command(Command::MountDisk {
        path: paths[0].clone(),
        writable: false,
    });
    assert_eq!(worker.handle.snapshot().disk_queue.active_index, None);
    assert_eq!(
        mounted(&worker.command(Command::CycleDisk { delta: 1 })),
        paths[1]
    );
    let clear = worker.command(Command::SetDiskQueue { paths: Vec::new() });
    assert!(clear.disk_queue.entries.is_empty());
    assert_eq!(mounted(&clear), paths[1]);
    let invalid = worker.command(Command::CycleDisk { delta: 1 });
    assert!(invalid.error.is_some());
    assert_unchanged(&clear, &invalid);
}

#[test]
fn all_candidates_limits_and_duplicates_validate_before_mount_or_queue_commit() {
    let worker = Worker::new(&[0, 0xc3, 0, 0]);
    let a = worker.disk("originals/a.dsk", 1);
    let b = worker.disk("originals/b.dsk", 2);
    worker.command(Command::SetDiskQueue {
        paths: vec![a.clone(), b.clone()],
    });
    worker.frame();
    let before = worker.handle.snapshot();
    let bad = worker.root.join("bad.dsk");
    create(&bad, &[3; 12]);
    for paths in [
        vec![b.clone(), bad],
        vec![b.clone(), worker.root.join("missing.dsk")],
        vec![a.clone(), a.parent().unwrap().join("./a.dsk")],
        vec![a.clone(); MAX_DISK_QUEUE + 1],
    ] {
        let failed = worker.command(Command::SetDiskQueue {
            paths: paths.clone(),
        });
        assert!(failed.error.is_some());
        assert_unchanged(&before, &failed);
        let failed = worker.command(Command::EditDiskQueue { paths });
        assert!(failed.error.is_some());
        assert_unchanged(&before, &failed);
    }
    let invalid = worker.command(Command::CycleDisk { delta: 0 });
    assert!(invalid.error.is_some());
    assert_unchanged(&before, &invalid);
    fs::remove_file(&b).unwrap(); // Exactly our synthetic candidate, not mounted.
    let missing = worker.command(Command::CycleDisk { delta: 1 });
    assert!(missing.error.is_some());
    assert_unchanged(&before, &missing);
}

#[test]
fn imported_copy_replaces_queued_original_and_eject_new_manual_mount_never_claim_false_index() {
    let worker = Worker::new(&[0, 0xc3, 0, 0]);
    let a = worker.disk("originals/a.dsk", 1);
    let b = worker.disk("originals/b.dsk", 2);
    let source = fs::read(&a).unwrap();
    worker.command(Command::SetDiskQueue {
        paths: vec![a.clone(), b.clone()],
    });
    let imported = worker.command(Command::ImportDisk {
        source: a.clone(),
        writable: true,
    });
    let copy = mounted(&imported);
    assert_ne!(copy, a);
    assert_eq!(imported.disk_queue.entries[0].path, copy);
    assert!(imported.disk_queue.entries[0].writable);
    assert_eq!(imported.disk_queue.active_index, Some(0));
    worker.command(Command::CycleDisk { delta: 1 });
    let back = worker.command(Command::CycleDisk { delta: -1 });
    assert_eq!(mounted(&back), copy);
    assert!(!back.disk.as_ref().unwrap().write_protected);
    worker.command(Command::SetDiskWriteProtected(true));
    worker.command(Command::CycleDisk { delta: 1 });
    let back = worker.command(Command::CycleDisk { delta: -1 });
    assert!(back.disk.as_ref().unwrap().write_protected);
    worker.command(Command::EditDiskQueue {
        paths: vec![b.clone(), copy.clone()],
    });
    assert_eq!(worker.handle.snapshot().disk_queue.active_index, Some(1));
    let ejected = worker.command(Command::EjectDisk { discard: false });
    assert!(ejected.disk.is_none());
    assert_eq!(ejected.disk_queue.active_index, None);
    assert_eq!(
        mounted(&worker.command(Command::CycleDisk { delta: -1 })),
        copy
    );
    let fresh = worker.command(Command::NewDisk720K { path: None });
    assert_eq!(fresh.disk_queue.active_index, None);
    assert_eq!(fresh.disk_queue.entries.len(), 2);
    let manual = worker.command(Command::MountDisk {
        path: b.clone(),
        writable: false,
    });
    assert_eq!(manual.disk_queue.active_index, Some(0));
    let off = worker.command(Command::PowerOff);
    assert_eq!(off.disk_queue.active_index, Some(0));
    let on = worker.command(Command::Boot);
    assert_eq!(on.disk_queue, off.disk_queue);
    assert_eq!(mounted(&on), b);
    assert_eq!(
        fs::read(a).unwrap(),
        source,
        "original import remains unchanged"
    );
}

fn store(program: &mut Vec<u8>, address: u16, value: u8) {
    program.extend([0x3e, value, 0x32]);
    program.extend(address.to_le_bytes());
}
fn branch(program: &mut Vec<u8>, opcode: u8, target: usize) {
    program.push(opcode);
    program.extend((target as u16).to_le_bytes());
}
fn writer() -> Vec<u8> {
    let mut p = vec![0x3e, 0xcc, 0xd3, 0xa8];
    for (a, v) in [(0xffff, 8), (0x7ffd, 0x80), (0x7ff9, 0), (0x7ffa, 2)] {
        store(&mut p, a, v);
    }
    let ready = p.len();
    p.extend([0x3a, 0xf8, 0x7f, 0xe6, 0x80]);
    branch(&mut p, 0xc2, ready);
    store(&mut p, 0x7ff8, 0xa0);
    p.extend([0x21, 0, 0x20, 0x01, 0, 2]);
    let request = p.len();
    p.extend([0x3a, 0xff, 0x7f, 0xe6, 0x80]);
    branch(&mut p, 0xc2, request);
    p.extend([0x7e, 0x32, 0xfb, 0x7f, 0x23, 0x0b, 0x78, 0xb1]);
    branch(&mut p, 0xc2, request);
    let done = p.len();
    p.extend([0x3a, 0xff, 0x7f, 0xe6, 0x40]);
    branch(&mut p, 0xc2, done);
    p.push(0x76);
    p.resize(0x2200, 0);
    p[0x2000..].fill(0x5a);
    p
}

#[test]
fn guest_dirty_disk_is_saved_before_cycle_and_conflicts_or_bad_candidates_retain_mount_and_index() {
    let worker = Worker::new(&writer());
    let a = worker.disk("local/disks/a.dsk", 1);
    let b = worker.disk("originals/b.dsk", 2);
    let baseline = fs::read(&a).unwrap();
    worker.command(Command::SetDiskQueue {
        paths: vec![a.clone(), b.clone()],
    });
    worker.command(Command::SetDiskWriteProtected(false));
    let mut dirty = None;
    for _ in 0..40 {
        let s = worker.frame();
        if s.devices.cpu_halted && s.disk.as_ref().is_some_and(|d| d.dirty && !d.busy) {
            dirty = Some(s);
            break;
        }
    }
    let before = dirty.expect("guest completed sector write");
    assert_eq!(before.devices.disk_written_bytes, 512);
    let bad = worker.root.join("bad.dsk");
    create(&bad, &[0; 11]);
    let rejected = worker.command(Command::SetDiskQueue {
        paths: vec![b.clone(), bad],
    });
    assert!(rejected.error.is_some());
    assert_unchanged(&before, &rejected);
    assert_eq!(
        fs::read(&a).unwrap(),
        baseline,
        "later invalid candidate must not flush the old disk"
    );
    let mut external = baseline.clone();
    external[1024] = 0xc7;
    fs::write(&a, &external).unwrap();
    let conflict = worker.command(Command::CycleDisk { delta: 1 });
    assert!(conflict.error.is_some());
    assert_unchanged(&before, &conflict);
    assert_eq!(fs::read(&a).unwrap(), external);
    let failed_set = worker.command(Command::SetDiskQueue {
        paths: vec![b.clone()],
    });
    assert!(failed_set.error.is_some());
    assert_unchanged(&before, &failed_set);
    fs::write(&a, &baseline).unwrap();
    let cycled = worker.command(Command::CycleDisk { delta: 1 });
    assert!(cycled.error.is_none());
    assert_eq!(mounted(&cycled), b);
    assert_eq!(cycled.disk_queue.active_index, Some(1));
    assert_eq!(
        (cycled.cycles, cycled.frames, cycled.pc),
        (before.cycles, before.frames, before.pc)
    );
    let saved = msx_disk_image::DiskImage::from_bytes(fs::read(&a).unwrap()).unwrap();
    assert_eq!(saved.read_sector(0, 0, 2).unwrap(), [0x5a; 512]);
    let back = worker.command(Command::CycleDisk { delta: -1 });
    assert_eq!(mounted(&back), a);
    assert!(!back.disk.as_ref().unwrap().dirty && !back.disk.as_ref().unwrap().write_protected);
}

#[test]
fn busy_controller_rejects_exchange_without_aborting_but_editing_order_remains_safe() {
    let mut p = vec![0x3e, 0xcc, 0xd3, 0xa8];
    for (a, v) in [(0xffff, 8), (0x7ffd, 0x80), (0x7ffb, 79), (0x7ff8, 0x10)] {
        store(&mut p, a, v);
    }
    p.push(0x76);
    let worker = Worker::new(&p);
    let a = worker.disk("originals/a.dsk", 1);
    let b = worker.disk("originals/b.dsk", 2);
    worker.command(Command::SetDiskQueue {
        paths: vec![a.clone(), b.clone()],
    });
    let before = worker.frame();
    assert!(before.devices.disk_busy);
    for command in [
        Command::CycleDisk { delta: 1 },
        Command::SetDiskQueue {
            paths: vec![b.clone()],
        },
    ] {
        let failed = worker.command(command);
        assert!(failed.error.as_ref().unwrap().contains("busy"));
        assert_unchanged(&before, &failed);
        assert!(failed.devices.disk_busy);
    }
    let edited = worker.command(Command::EditDiskQueue {
        paths: vec![b, a.clone()],
    });
    assert!(edited.error.is_none());
    assert!(edited.devices.disk_busy);
    assert_eq!(edited.disk_queue.active_index, Some(1));
    assert_eq!(mounted(&edited), a);
    assert_eq!(
        (edited.cycles, edited.frames, edited.pc),
        (before.cycles, before.frames, before.pc)
    );
}

#[cfg(windows)]
fn directory_link(link: &Path, target: &Path) {
    let output=std::process::Command::new("powershell.exe")
        .args(["-NoLogo","-NoProfile","-NonInteractive","-Command",
            "$ErrorActionPreference='Stop'; New-Item -ItemType Junction -Path $env:MSX_QUEUE_LINK -Target $env:MSX_QUEUE_TARGET | Out-Null"])
        .env("MSX_QUEUE_LINK",scratch::shell_path(link)).env("MSX_QUEUE_TARGET",scratch::shell_path(target)).output().unwrap();
    assert!(
        output.status.success(),
        "junction fixture failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(link.canonicalize().unwrap(), target.canonicalize().unwrap());
}
#[cfg(unix)]
fn directory_link(link: &Path, target: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[test]
fn retargeted_identical_image_cannot_silently_become_the_write_enabled_mount() {
    let worker = Worker::new(&[0x76]);
    let original = worker.disk("local/disks/mounted/disk.dsk", 2);
    let replacement = worker.disk("local/disks/other/disk.dsk", 2);
    let spare = worker.disk("local/disks/spare.dsk", 3);
    assert_eq!(
        fs::read(&original).unwrap(),
        fs::read(&replacement).unwrap()
    );
    worker.command(Command::SetDiskQueue {
        paths: vec![original.clone(), spare],
    });
    let before = worker.handle.snapshot();
    assert!(before.disk.as_ref().unwrap().write_protected);
    let directory = original.parent().unwrap();
    let parked = worker.root.join("local/disks/original-mounted");
    assert!(directory.starts_with(&worker.root) && parked.starts_with(&worker.root));
    fs::rename(directory, &parked).unwrap();
    directory_link(directory, replacement.parent().unwrap());

    let rejected = worker.command(Command::SetDiskWriteProtected(false));
    assert!(
        rejected.error.is_some(),
        "matching bytes must not authorize a different write target"
    );
    assert_unchanged(&before, &rejected);
    assert_eq!(
        (before.powered, before.paused),
        (rejected.powered, rejected.paused)
    );
    assert!(!worker.handle.is_finished());

    // Remove only this test's directory link, then put its original directory
    // entry back. Never recurse into the linked target.
    #[cfg(windows)]
    fs::remove_dir(directory).unwrap();
    #[cfg(unix)]
    fs::remove_file(directory).unwrap();
    fs::rename(&parked, directory).unwrap();
    let accepted = worker.command(Command::SetDiskWriteProtected(false));
    assert!(accepted.error.is_none());
    assert!(!accepted.disk.as_ref().unwrap().write_protected);
    assert_eq!(accepted.disk_queue.active_index, Some(0));
    assert!(accepted.disk_queue.entries[0].writable);
    assert_eq!(mounted(&accepted), original);
    assert_eq!(
        (accepted.cycles, accepted.frames, accepted.pc),
        (before.cycles, before.frames, before.pc)
    );
}

#[test]
fn retargeted_queued_directory_is_rejected_before_dirty_save_or_mount_and_worker_stays_live() {
    let worker = Worker::new(&writer());
    let a = worker.disk("local/disks/a.dsk", 1);
    let b = worker.disk("queued/disk.dsk", 2);
    let c = worker.disk("replacement/disk.dsk", 3);
    let original = fs::read(&a).unwrap();
    let replacement = fs::read(&c).unwrap();
    worker.command(Command::SetDiskQueue {
        paths: vec![a.clone(), b.clone()],
    });
    worker.command(Command::SetDiskWriteProtected(false));
    let mut before = None;
    for _ in 0..40 {
        let state = worker.frame();
        if state.devices.cpu_halted && state.disk.as_ref().is_some_and(|d| d.dirty && !d.busy) {
            before = Some(state);
            break;
        }
    }
    let before = before.expect("guest completed sector write before external retarget");
    let directory = b.parent().unwrap();
    let parked = worker.root.join("queued-original");
    assert!(directory.starts_with(&worker.root) && parked.parent() == Some(worker.root.as_path()));
    assert!(!parked.exists());
    fs::rename(directory, &parked).unwrap();
    directory_link(directory, c.parent().unwrap());
    assert_eq!(
        fs::read(&b).unwrap(),
        replacement,
        "the queued path now reaches another valid disk"
    );
    let failed = worker.command(Command::CycleDisk { delta: 1 });
    assert!(failed.error.as_ref().unwrap().contains("resolves"));
    assert_unchanged(&before, &failed);
    assert!(failed.powered && failed.disk.as_ref().unwrap().dirty);
    assert_eq!(
        fs::read(&a).unwrap(),
        original,
        "retarget rejection must precede saving old dirty bytes"
    );
    assert_eq!(fs::read(&c).unwrap(), replacement);
    assert!(!worker.handle.is_finished());
}
