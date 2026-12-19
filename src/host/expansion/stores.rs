//! A host transaction never owns a hardware reference. Save acknowledgements
//! happen only after a complete successful commit of the corresponding bytes.
use msx_disk_storage::{PersistentFile, PersistentFormat, WritePolicy};
use sony_msx::{
    devices::{
        cartridge::{Cartridge, MapperKind},
        sram::Sram,
    },
    diagnostics::digest::sha256_hex,
    machine::Machine,
};
use std::{
    io,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy)]
enum Target {
    Cartridge(u8),
    Halnote,
    Chipset,
    Rtc,
}
struct Binding {
    target: Target,
    file: PersistentFile,
    baseline: Vec<u8>,
}
pub struct StoreSession {
    policy: WritePolicy,
    bindings: Vec<Binding>,
}
impl StoreSession {
    pub fn new() -> io::Result<Self> {
        Ok(Self {
            policy: WritePolicy::battery(Path::new(env!("CARGO_MANIFEST_DIR")))?,
            bindings: Vec::new(),
        })
    }
    fn unique_path(&self, file: &PersistentFile) -> io::Result<()> {
        if self.bindings.iter().any(|binding| {
            if cfg!(windows) {
                binding
                    .file
                    .path()
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&file.path().to_string_lossy())
            } else {
                binding.file.path() == file.path()
            }
        }) {
            return Err(io::Error::other(
                "independent battery stores cannot share one save-file destination",
            ));
        }
        Ok(())
    }
    pub fn bind_cartridge(
        &mut self,
        slot: u8,
        cart: &mut Cartridge,
        directory: Option<&Path>,
        explicit: Option<&Path>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        if cart.sram().is_none() {
            if explicit.is_some() {
                return Err(io::Error::other("the selected cartridge has no battery SRAM").into());
            }
            return Ok(());
        }
        let identity = sha256_hex(cart.rom());
        let path = explicit.map(Path::to_owned).unwrap_or_else(|| {
            directory
                .unwrap_or(Path::new("local/saves"))
                .join(format!("cart{slot}-{}-{identity}.sram", cart.kind()))
        });
        let sram = cart.sram().expect("SRAM kind");
        let format = if cart.kind() == MapperKind::FmPac {
            PersistentFormat::FmPac
        } else {
            PersistentFormat::Raw {
                length: sram.len(),
                fill: sram.bytes()[0],
            }
        };
        let (file, bytes) = PersistentFile::open_with_format(&path, format, true, &self.policy)?;
        self.unique_path(&file)?;
        cart.sram_mut().expect("SRAM kind").load_bytes(&bytes)?;
        eprintln!(
            "cartridge {slot} SRAM: {}; existing={}",
            file.path().display(),
            file.existed()
        );
        self.bindings.push(Binding {
            target: Target::Cartridge(slot),
            file,
            baseline: bytes,
        });
        Ok(())
    }
    fn bind_sram(
        &mut self,
        target: Target,
        sram: &mut Sram,
        path: &Path,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let (file, bytes) =
            PersistentFile::open(path, sram.len(), sram.bytes()[0], true, &self.policy)?;
        self.unique_path(&file)?;
        sram.load_bytes(&bytes)?;
        self.bindings.push(Binding {
            target,
            file,
            baseline: bytes,
        });
        Ok(())
    }
    pub fn bind_machine(
        &mut self,
        machine: &mut Machine,
        directory: &Path,
    ) -> Result<(), Box<dyn std::error::Error>> {
        // Validate even if no device changes later. Opening a missing save is
        // read-only and creates neither its directories nor an empty file.
        self.policy
            .validate(&directory.join(".save-policy-probe"))?;
        let identity = sha256_hex(machine.bus.firmware.image());
        self.bind_sram(
            Target::Halnote,
            machine.bus.firmware.sram_mut(),
            &directory.join(format!("halnote-{identity}.sram")),
        )?;
        self.bind_sram(
            Target::Chipset,
            machine.bus.chipset.sram_mut(),
            &directory.join("sony-hbf1xv-chipset.sram"),
        )?;
        let (file, bytes) = PersistentFile::open(
            &directory.join("sony-hbf1xv-rtc.nvram"),
            52,
            0,
            true,
            &self.policy,
        )?;
        self.unique_path(&file)?;
        if file.existed() {
            let now = machine.cycles();
            machine.bus.rtc.load_battery(&bytes, now)?;
        }
        self.bindings.push(Binding {
            target: Target::Rtc,
            file,
            baseline: machine.bus.rtc.battery_bytes().to_vec(),
        });
        Ok(())
    }
    /// Attempt every independent store; a failed target cannot suppress saves
    /// for other devices. The original target and dirty revisions survive.
    pub fn flush(&mut self, machine: &mut Machine) -> io::Result<usize> {
        let now = machine.cycles();
        machine.bus.rtc.advance_to(now);
        let mut saved = 0;
        let mut errors = Vec::new();
        for binding in &mut self.bindings {
            let (bytes, version, dirty) = match binding.target {
                Target::Cartridge(slot) => {
                    let Some(sram) = machine.bus.cartridge(slot).and_then(Cartridge::sram) else {
                        errors.push(format!(
                            "cartridge {slot} removed before its save transaction completed"
                        ));
                        continue;
                    };
                    (sram.bytes().to_vec(), sram.version(), sram.dirty())
                }
                Target::Halnote => {
                    let sram = machine.bus.firmware.sram();
                    (sram.bytes().to_vec(), sram.version(), sram.dirty())
                }
                Target::Chipset => {
                    let sram = machine.bus.chipset.sram();
                    (sram.bytes().to_vec(), sram.version(), sram.dirty())
                }
                Target::Rtc => {
                    let bytes = machine.bus.rtc.battery_bytes().to_vec();
                    let dirty = bytes != binding.baseline;
                    (bytes, 0, dirty)
                }
            };
            if !dirty {
                continue;
            }
            match binding.file.commit(&bytes) {
                Ok(changed) => {
                    saved += usize::from(changed);
                    binding.baseline = bytes;
                    let sram = match binding.target {
                        Target::Cartridge(slot) => machine
                            .bus
                            .cartridge_mut(slot)
                            .and_then(Cartridge::sram_mut),
                        Target::Halnote => Some(machine.bus.firmware.sram_mut()),
                        Target::Chipset => Some(machine.bus.chipset.sram_mut()),
                        Target::Rtc => None,
                    };
                    if let Some(sram) = sram {
                        sram.mark_clean_if_version(version);
                    }
                    if changed {
                        eprintln!("battery: committed {}", binding.file.path().display());
                    }
                }
                Err(error) => {
                    let encoded = binding.file.encode(&bytes);
                    let recovery = encoded.and_then(|encoded| {
                        Self::recover(&self.policy, &encoded, machine.cycles())
                    });
                    errors.push(match recovery {
                        Ok(path) => format!(
                            "{}: {error}; dirty bytes preserved at {}",
                            binding.file.path().display(),
                            path.display()
                        ),
                        Err(recovery) => format!(
                            "{}: {error}; recovery failed: {recovery}",
                            binding.file.path().display()
                        ),
                    });
                }
            }
        }
        if errors.is_empty() {
            Ok(saved)
        } else {
            Err(io::Error::other(errors.join("; ")))
        }
    }
    fn recover(policy: &WritePolicy, bytes: &[u8], cycle: u64) -> io::Result<PathBuf> {
        for sequence in 0..128 {
            let path = PathBuf::from(format!(
                "artifacts/sram-recovery/{}-{cycle}-{sequence}.sram",
                std::process::id()
            ));
            match policy.create_bytes(&path, bytes) {
                Ok(()) => return policy.validate(&path),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::other("SRAM recovery filenames exhausted"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sony_msx::machine::BiosImages;
    mod scratch {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/support/temp_workspace.rs"
        ));
    }
    use scratch::TempWorkspace;
    fn report_external_edit_failure(
        policy: &WritePolicy,
        path: &Path,
        expected: &[u8],
        outside: &[u8],
        original: io::Error,
    ) -> ! {
        eprintln!(
            "external-edit fixture failure: path={} error={original:?}",
            path.display()
        );
        eprintln!("target metadata={:?}", std::fs::metadata(path));
        if let Some(parent) = path.parent() {
            eprintln!("parent metadata={:?}", std::fs::metadata(parent));
            if let Ok(entries) = std::fs::read_dir(parent) {
                for entry in entries.flatten().take(8) {
                    eprintln!(
                        "sibling={} metadata={:?}",
                        entry.path().display(),
                        entry.metadata()
                    );
                }
            }
        }
        let current = std::fs::read(path);
        eprintln!(
            "before retry: target_matches_baseline={} matches_proposed={}",
            current.as_ref().is_ok_and(|bytes| bytes == expected),
            current.as_ref().is_ok_and(|bytes| bytes == outside)
        );
        for delay in [0, 50, 250] {
            std::thread::sleep(std::time::Duration::from_millis(delay));
            let retry = policy.replace_if_unchanged(path, expected, outside);
            eprintln!("diagnostic retry after{delay}ms: {retry:?}");
            if retry.is_ok() {
                break;
            }
        }
        // Diagnostics never turn the original failure into a passing test.
        panic!("external-edit replacement failed before diagnostic retries: {original:?}");
    }
    fn fixture() -> (TempWorkspace, StoreSession, PathBuf) {
        let scratch = TempWorkspace::new("store-session");
        let stores = StoreSession {
            policy: WritePolicy::battery(scratch.path()).unwrap(),
            bindings: Vec::new(),
        };
        let directory = scratch.join("local/saves/missing");
        (scratch, stores, directory)
    }
    #[test]
    fn conflicting_store_preserves_dirty_recovery_and_does_not_suppress_another_device_commit() {
        let bios = BiosImages {
            bios: vec![0; 32768],
            extension: vec![0; 16384],
            disk: vec![0; 16384],
            kanji_driver: vec![0; 32768],
            music: vec![0; 16384],
            kanji_font: vec![0; 262144],
            firmware: vec![0; 1048576],
        };
        let mut machine = Machine::new(bios).unwrap();
        let (_scratch, mut stores, directory) = fixture();
        stores.bind_machine(&mut machine, &directory).unwrap();
        assert!(!directory.exists(), "opening missing saves must be pure");
        machine.bus.firmware.sram_mut().write(1, 0x51);
        machine.bus.chipset.sram_mut().write(2, 0x62);
        assert_eq!(stores.flush(&mut machine).unwrap(), 2);
        let firmware_path = stores
            .bindings
            .iter()
            .find(|binding| matches!(binding.target, Target::Halnote))
            .unwrap()
            .file
            .path()
            .to_owned();
        let previous = std::fs::read(&firmware_path).unwrap();
        let mut outside = previous.clone();
        outside[5] = 0xaa;
        if let Err(error) = stores
            .policy
            .replace_if_unchanged(&firmware_path, &previous, &outside)
        {
            report_external_edit_failure(
                &stores.policy,
                &firmware_path,
                &previous,
                &outside,
                error,
            );
        }
        machine.bus.firmware.sram_mut().write(1, 0x73);
        machine.bus.chipset.sram_mut().write(2, 0x84);
        let error = stores.flush(&mut machine).unwrap_err().to_string();
        assert_eq!(std::fs::read(&firmware_path).unwrap(), outside);
        assert!(machine.bus.firmware.sram().dirty());
        assert!(!machine.bus.chipset.sram().dirty());
        assert_eq!(
            std::fs::read(directory.join("sony-hbf1xv-chipset.sram")).unwrap()[2],
            0x84
        );
        let path = error
            .split("dirty bytes preserved at ")
            .nth(1)
            .expect("recovery path");
        assert_eq!(
            std::fs::read(path).unwrap(),
            machine.bus.firmware.sram().bytes()
        );
    }
    #[test]
    fn distinct_cartridges_cannot_alias_one_battery_destination() {
        let (_scratch, mut stores, directory) = fixture();
        let path = directory.join("shared.sram");
        let mut first = Cartridge::new(MapperKind::FmPac, vec![0; 16384]).unwrap();
        let mut second = Cartridge::new(MapperKind::FmPac, vec![1; 16384]).unwrap();
        stores
            .bind_cartridge(1, &mut first, None, Some(&path))
            .unwrap();
        assert!(
            stores
                .bind_cartridge(2, &mut second, None, Some(&path))
                .is_err()
        );
        assert!(!directory.exists());
    }
}
