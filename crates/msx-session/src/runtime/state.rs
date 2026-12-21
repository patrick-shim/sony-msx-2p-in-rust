//! Worker-only snapshot persistence and transactional, branched restore.
use super::*;
use crate::saved_state::SavedSession;
use msx_disk_storage::WritePolicy;
use sony_msx::diagnostics::digest::sha256_hex;
use std::{fs::File, io::Read};

impl Runtime {
    fn state_file(&self, path: &Path) -> Result<PathBuf> {
        WritePolicy::states(&self.config.workspace)
            .and_then(|policy| policy.validate(&self.media.path(path)))
            .map_err(|e| e.to_string())
    }
    fn state_bytes(&self) -> Result<Vec<u8>> {
        let vm = self
            .machine
            .as_ref()
            .ok_or("Boot the machine before saving a state")?;
        let cassette = self.cassette_host.snapshot(vm);
        self.media
            .state_manifest(
                vm,
                &self.config.bios_directory,
                cassette.path.as_deref(),
                self.powered,
                self.config.speed_percent,
            )?
            .bytes()
    }
    fn write_state(&self, path: &Path, bytes: &[u8]) -> Result<PathBuf> {
        let policy = WritePolicy::states(&self.config.workspace).map_err(|e| e.to_string())?;
        let path = self.state_file(path)?;
        match File::open(&path) {
            Ok(file) => {
                if file.metadata().map_err(|e| e.to_string())?.len()
                    > sony_msx::state::MAX_STATE_BYTES as u64
                {
                    return Err("Existing state exceeds the size limit".into());
                }
                let mut baseline = Vec::new();
                file.take(sony_msx::state::MAX_STATE_BYTES as u64 + 1)
                    .read_to_end(&mut baseline)
                    .map_err(|e| e.to_string())?;
                policy
                    .replace_if_unchanged(&path, &baseline, bytes)
                    .map_err(|e| e.to_string())?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => policy
                .create_atomic_bytes(&path, bytes)
                .map_err(|e| e.to_string())?,
            Err(e) => return Err(e.to_string()),
        }
        Ok(path)
    }
    pub(super) fn save_state_file(&mut self, path: &Path) -> Result<()> {
        let bytes = self.state_bytes()?;
        let path = self.write_state(path, &bytes)?;
        self.state.last_state_path = Some(path.clone());
        self.state.status = format!("Whole-machine state saved to {}", path.display());
        self.activity(ActivityLevel::Info, self.state.status.clone());
        Ok(())
    }
    pub(super) fn load_state_file(&mut self, path: &Path) -> Result<()> {
        let path = self.media.path(path);
        let state = SavedSession::read(&path)?;
        let mut candidate = self.media.state_candidate(&state)?;
        if candidate.bus.audio.snapshot().sample_rate != self.config.sample_rate {
            return Err("State audio rate differs from the current output; reopen with the matching sample rate".into());
        }
        // Recovery is a whole-machine file, not a forced flush of an in-flight
        // floppy write. It preserves the departing timeline without altering
        // its ordinary disk or migrated battery files.
        let stem = self.media.capture_stem();
        let hash = sha256_hex(&state.machine);
        let id = format!("{}-{stem}", &hash[..12]);
        let recovery = if self.machine.is_some() {
            let bytes = self.state_bytes()?;
            let recovery = self
                .config
                .workspace
                .join("local/states")
                .join(format!("before-restore-{stem}.msxstate"));
            Some((recovery, bytes))
        } else {
            None
        };
        let mut preparation = crate::state_preparation::StatePreparation::default();
        let (media, branch) =
            match self
                .media
                .state_branch(&candidate, &state, &id, &mut preparation)
            {
                Ok(prepared) => prepared,
                Err(error) => return Err(preparation.abort(error)),
            };
        let recovery = if let Some((path, bytes)) = recovery {
            let result = WritePolicy::states(&self.config.workspace)
                .map_err(|e| e.to_string())
                .and_then(|policy| preparation.create(&policy, &path, &bytes));
            if let Err(error) = result {
                return Err(preparation.abort(error));
            }
            Some(path)
        } else {
            None
        };
        // All fallible preparation has completed. External input release is a
        // deliberate new host event after exact core restoration.
        preparation.commit();
        self.clear_pcm();
        candidate
            .bus
            .audio
            .set_live_queue(self.config.live_queue.clone());
        candidate
            .bus
            .vdp
            .set_enhanced_capture(self.config.enhanced_capture);
        self.machine = Some(candidate);
        self.media = media;
        self.config.bios_directory = PathBuf::from(&state.bios_directory);
        self.config.save_directory = branch.saves_directory.clone();
        // Playback speed is the current host preference shown by the desktop,
        // not emulated hardware. Do not silently change it during a rewind.
        let vm = self.machine.as_ref().expect("candidate installed");
        self.config.ram_bytes = vm.bus.ram.bytes().len();
        self.config.fdd_mode = vm.bus.fdc.mode();
        self.powered = state.powered;
        self.paused = true;
        self.step_frame = None;
        self.boot_control_until = None;
        self.epoch = self
            .shared
            .input_epoch
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);
        self.release_input();
        self.cassette_host =
            crate::cassette::CassetteHost::for_restored_path(state.cassette.map(PathBuf::from));
        self.cpu_trace = None;
        self.last_cpu_trace = None;
        self.state.trace_enabled = false;
        self.video = None;
        self.state.screen_text.clear();
        self.state.pending_cartridge_choice = None;
        self.pending_cartridge_play = false;
        self.state.state_branch = Some(branch.clone());
        self.state.last_state_path = Some(path);
        self.state.bios_error = None;
        self.state.startup_warning = None;
        self.stats_cycles = self.cycles();
        self.stats_frames = self.presented_frames;
        self.stats_time = Instant::now();
        self.pacer.set_speed(
            self.start.elapsed(),
            self.cycles(),
            self.config.speed_percent,
        );
        self.state.status = format!(
            "State restored; paused. Save branch: {}",
            branch.saves_directory.display()
        );
        if let Some(recovery) = recovery {
            self.activity(
                ActivityLevel::Info,
                format!("Previous session retained in {}", recovery.display()),
            );
        }
        self.activity(ActivityLevel::Info,format!("State restored into branch {}. Ordinary saves and source disks are unchanged. Physical input released; press Resume to continue.",branch.id));
        Ok(())
    }
    pub(super) fn quick_state_path(&self, slot: u8) -> Result<PathBuf> {
        if slot > 9 {
            return Err("Quick-state slot must be 0..9".into());
        }
        Ok(self
            .config
            .workspace
            .join("local/states")
            .join(format!("slot-{slot}.msxstate")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    mod scratch {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/support/temp_workspace.rs"
        ));
    }
    fn fixture(prefix: &str) -> (scratch::TempWorkspace, Runtime) {
        let guard = scratch::TempWorkspace::new(prefix);
        let mut config = SessionConfig::for_workspace(guard.path().to_owned());
        config.auto_boot = false;
        config.start_paused = true;
        config.live_queue = Some(sony_msx::audio::live::PcmQueue::new(32).unwrap());
        std::fs::create_dir_all(&config.bios_directory).unwrap();
        for (name, size) in BiosImages::FILES {
            std::fs::write(config.bios_directory.join(name), vec![0; size]).unwrap();
        }
        let shared = Arc::new(Shared {
            snapshot: std::sync::RwLock::new(Arc::new(Snapshot::initial(&config))),
            input_epoch: std::sync::atomic::AtomicU64::new(0),
            finished: std::sync::atomic::AtomicBool::new(false),
            next_command_id: std::sync::atomic::AtomicU64::new(1),
        });
        let mut runtime = Runtime::new(config, shared).unwrap();
        runtime.execute(Command::Boot).unwrap();
        (guard, runtime)
    }
    #[test]
    fn interactive_restore_releases_old_physical_sources_and_preserves_departing_timeline() {
        let (guard, mut runtime) = fixture("state-input");
        runtime.keys[2][6] = true;
        runtime.boot_control_until = Some(900);
        runtime.apply_keyboard();
        runtime
            .machine
            .as_mut()
            .unwrap()
            .bus
            .peripherals
            .set_joystick(
                0,
                JoystickState {
                    trigger_a: true,
                    ..Default::default()
                },
                0,
            );
        let path = guard.join("local/states/held.msxstate");
        runtime.save_state_file(&path).unwrap();
        assert_eq!(
            runtime.machine.as_ref().unwrap().bus.keyboard.row(2) & 0x40,
            0
        );
        for _ in 0..120 {
            runtime.machine.as_mut().unwrap().step();
        }
        let departing = runtime.cycles();
        runtime.config.live_queue.as_ref().unwrap().push(123);
        runtime.load_state_file(&path).unwrap();
        assert!(runtime.paused);
        assert!(runtime.boot_control_until.is_none() && runtime.script.is_none());
        let vm = runtime.machine.as_ref().unwrap();
        assert_eq!(vm.cycles(), 0);
        for row in 0..16 {
            assert_eq!(vm.bus.keyboard.row(row), 255);
        }
        assert_eq!(
            vm.bus
                .peripherals
                .joystick()
                .port(0)
                .unwrap()
                .pressed_mask(),
            0
        );
        assert_eq!(
            runtime.config.live_queue.as_ref().unwrap().metrics().queued,
            0
        );
        let directory = guard.join("local/states");
        let recovery = std::fs::read_dir(directory)
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| {
                p.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("before-restore-")
            })
            .unwrap();
        let saved = SavedSession::read(&recovery).unwrap();
        assert_eq!(
            runtime.media.state_candidate(&saved).unwrap().cycles(),
            departing
        );
    }
    #[test]
    fn dirty_disk_restore_writes_a_branch_and_undo_retains_the_departing_disk() {
        let (guard, mut runtime) = fixture("state-dirty-disk");
        let source = guard.join("local/disks/ordinary.dsk");
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        let baseline = msx_disk_image::DiskImage::from_bytes(vec![0; 737280]).unwrap();
        std::fs::write(&source, baseline.bytes()).unwrap();
        runtime
            .execute(Command::MountDisk {
                path: source.clone(),
                writable: true,
            })
            .unwrap();
        runtime
            .machine
            .as_mut()
            .unwrap()
            .bus
            .fdc
            .image_mut()
            .unwrap()
            .write_sector(0, 0, 2, &[0x5a; 512])
            .unwrap();
        let path = guard.join("local/states/disk.msxstate");
        runtime.save_state_file(&path).unwrap();
        runtime
            .machine
            .as_mut()
            .unwrap()
            .bus
            .fdc
            .image_mut()
            .unwrap()
            .write_sector(0, 0, 2, &[0x77; 512])
            .unwrap();
        runtime.load_state_file(&path).unwrap();
        let branch = runtime.state.state_branch.as_ref().unwrap();
        let copied = std::fs::read(branch.disks_directory.join("drive1.dsk")).unwrap();
        assert_eq!(&copied[512..1024], &[0x5a; 512]);
        assert_eq!(std::fs::read(&source).unwrap(), baseline.bytes());
        assert!(
            !runtime
                .machine
                .as_ref()
                .unwrap()
                .bus
                .fdc
                .drive()
                .write_protected()
        );
        runtime
            .machine
            .as_mut()
            .unwrap()
            .bus
            .fdc
            .image_mut()
            .unwrap()
            .write_sector(0, 0, 2, &[0x9a; 512])
            .unwrap();
        runtime.execute(Command::Save).unwrap();
        assert_eq!(std::fs::read(&source).unwrap(), baseline.bytes());
        assert_eq!(
            &std::fs::read(
                runtime
                    .media
                    .snapshots(runtime.machine.as_ref())
                    .0
                    .unwrap()
                    .path
            )
            .unwrap()[512..1024],
            &[0x9a; 512]
        );
        let recovery = std::fs::read_dir(guard.join("local/states"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("before-restore-")
            })
            .unwrap();
        let saved = SavedSession::read(&recovery).unwrap();
        let departing = runtime.media.state_candidate(&saved).unwrap();
        assert_eq!(
            departing
                .bus
                .fdc
                .image()
                .unwrap()
                .read_sector(0, 0, 2)
                .unwrap(),
            &[0x77; 512]
        );
    }
    #[test]
    fn undo_publication_failure_rolls_back_all_new_branch_files_then_clean_retry_succeeds() {
        fn inventory(root: &Path) -> Vec<PathBuf> {
            fn visit(path: &Path, root: &Path, out: &mut Vec<PathBuf>) {
                for entry in std::fs::read_dir(path).unwrap() {
                    let entry = entry.unwrap();
                    let path = entry.path();
                    out.push(path.strip_prefix(root).unwrap().to_owned());
                    if entry.file_type().unwrap().is_dir() {
                        visit(&path, root, out);
                    }
                }
            }
            let mut out = Vec::new();
            visit(root, root, &mut out);
            out.sort();
            out
        }
        let (guard, mut runtime) = fixture("state-undo-rollback");
        let path = guard.join("local/states/checkpoint.msxstate");
        runtime.save_state_file(&path).unwrap();
        std::fs::rename(guard.join("local/states"), guard.join("local/states-held")).unwrap();
        std::fs::write(guard.join("local/states"), b"owned blocker").unwrap();
        let path = guard.join("local/states-held/checkpoint.msxstate");
        let before = inventory(guard.path());
        let machine = runtime.machine.as_ref().unwrap().save_state().unwrap();
        assert!(runtime.load_state_file(&path).is_err());
        assert_eq!(
            inventory(guard.path()),
            before,
            "failed restore must not grow undo or partial branch files"
        );
        assert_eq!(
            runtime.machine.as_ref().unwrap().save_state().unwrap(),
            machine
        );
        std::fs::remove_file(guard.join("local/states")).unwrap();
        runtime.load_state_file(&path).unwrap();
        assert!(runtime.state.state_branch.is_some());
    }
    #[test]
    fn restore_preserves_current_host_speed_while_reinstating_exact_hardware() {
        let (guard, mut runtime) = fixture("state-host-speed");
        runtime.execute(Command::SetSpeed(400)).unwrap();
        let expected = runtime.machine.as_ref().unwrap().save_state().unwrap();
        let path = guard.join("local/states/speed.msxstate");
        runtime.save_state_file(&path).unwrap();
        runtime.execute(Command::SetSpeed(75)).unwrap();
        runtime.load_state_file(&path).unwrap();
        assert_eq!(runtime.config.speed_percent, 75);
        assert_eq!(
            runtime.machine.as_ref().unwrap().save_state().unwrap(),
            expected
        );
        let cycles = runtime.cycles();
        runtime.pacer.rebase(Duration::ZERO, cycles);
        assert_eq!(
            runtime.pacer.target(Duration::from_millis(10), cycles) - cycles,
            26_846
        );
    }
}
