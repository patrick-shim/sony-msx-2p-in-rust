//! Worker-only media transactions. Candidates are validated before saving or
//! replacing a live device. Failed commits retain both mounted bytes and dirty
//! flags, and independent stores are all attempted.
use crate::disk_queue::{DiskQueue, DiskQueueEntry, DiskQueueSnapshot, MAX_DISK_QUEUE, same_path};
use crate::{CartridgeSnapshot, DiskSnapshot};
use msx_disk_image::DiskImage;
use msx_disk_storage::{DiskFile, PersistentFile, PersistentFormat, WritePolicy};
use sony_msx::{
    devices::{
        cartridge::{
            Cartridge, MapperKind,
            detection::{DetectionReport, detect_rom},
        },
        sram::Sram,
    },
    diagnostics::digest::sha256_hex,
    machine::Machine,
};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};
mod state;
pub(crate) type Result<T> = std::result::Result<T, String>;
fn error(error: impl std::fmt::Display) -> String {
    error.to_string()
}
struct CartBinding {
    path: PathBuf,
    kind: MapperKind,
    file: Option<PersistentFile>,
    detection: Option<DetectionReport>,
}
pub(crate) struct PreparedCartridge {
    slot: u8,
    cart: Cartridge,
    binding: CartBinding,
}
pub(crate) struct CartridgeBoot {
    slot: u8,
    binding: CartBinding,
}
pub(crate) struct StartupCartridge {
    binding: CartBinding,
}
pub(crate) struct DiskBoot {
    entries: Vec<DiskQueueEntry>,
    first: PreparedDisk,
}
struct MachineStores {
    halnote: PersistentFile,
    chipset: PersistentFile,
    rtc: PersistentFile,
    rtc_baseline: Vec<u8>,
}
struct PreparedDisk {
    file: DiskFile,
    image: DiskImage,
    identity: PathBuf,
}
pub(crate) struct Media {
    pub workspace: PathBuf,
    saves: PathBuf,
    disk_policy: WritePolicy,
    battery_policy: WritePolicy,
    disk: Option<DiskFile>,
    disk_identity: Option<PathBuf>,
    disk_queue: DiskQueue,
    carts: [Option<CartBinding>; 2],
    stores: Option<MachineStores>,
    serial: u64,
    stamp: u128,
}
impl Media {
    pub fn new(workspace: &Path, saves: &Path) -> Result<Self> {
        let workspace = workspace.canonicalize().map_err(error)?;
        let disk_policy = WritePolicy::new(&workspace).map_err(error)?;
        let battery_policy = WritePolicy::battery(&workspace).map_err(error)?;
        // Windows canonicalize may add a verbatim prefix. Use the policy's
        // normalized spelling for subsequent containment comparisons too.
        let workspace = disk_policy
            .validate(Path::new("artifacts/.session-policy-probe"))
            .map_err(error)?
            .parent()
            .and_then(Path::parent)
            .expect("artifact probe has workspace parent")
            .to_owned();
        let saves = battery_policy
            .validate(&saves.join(".policy-probe"))
            .map_err(error)?
            .parent()
            .expect("validated path has parent")
            .to_owned();
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(error)?
            .as_nanos();
        Ok(Self {
            workspace,
            saves,
            disk_policy,
            battery_policy,
            disk: None,
            disk_identity: None,
            disk_queue: DiskQueue::default(),
            carts: [None, None],
            stores: None,
            serial: 0,
            stamp,
        })
    }
    pub fn path(&self, path: &Path) -> PathBuf {
        if path.is_absolute() {
            path.to_owned()
        } else {
            self.workspace.join(path)
        }
    }
    fn read_rom(&self, path: &Path, kind: MapperKind) -> Result<(PathBuf, Vec<u8>)> {
        let (path, bytes) = self.read_rom_bounded(path, kind.max_rom_size())?;
        kind.validate_size(bytes.len()).map_err(error)?;
        Ok((path, bytes))
    }
    /// Read a candidate once for analysis and installation, with a hard limit
    /// before allocation. No filename, extension, or old cartridge affects it.
    pub fn read_auto_rom(&self, path: &Path) -> Result<(PathBuf, Vec<u8>)> {
        let limit = MapperKind::ALL
            .into_iter()
            .map(MapperKind::max_rom_size)
            .max()
            .expect("supported mapper list is nonempty");
        self.read_rom_bounded(path, limit)
    }
    fn read_rom_bounded(&self, path: &Path, limit: usize) -> Result<(PathBuf, Vec<u8>)> {
        let path = self.path(path);
        let file = File::open(&path).map_err(error)?;
        let size = file.metadata().map_err(error)?.len();
        if size == 0 || size > limit as u64 {
            return Err(format!("ROM length must be 1..{limit} bytes"));
        }
        let mut bytes = Vec::new();
        file.take(size + 1).read_to_end(&mut bytes).map_err(error)?;
        if bytes.len() as u64 != size {
            return Err("ROM changed length while opening".into());
        }
        Ok((path, bytes))
    }
    fn stores_for(&self, machine: &mut Machine) -> Result<MachineStores> {
        let identity = sha256_hex(machine.bus.firmware.image());
        let (halnote, bytes) = PersistentFile::open(
            &self.saves.join(format!("halnote-{identity}.sram")),
            16384,
            0,
            true,
            &self.battery_policy,
        )
        .map_err(error)?;
        machine
            .bus
            .firmware
            .sram_mut()
            .load_bytes(&bytes)
            .map_err(error)?;
        let (chipset, bytes) = PersistentFile::open(
            &self.saves.join("sony-hbf1xv-chipset.sram"),
            16,
            0,
            true,
            &self.battery_policy,
        )
        .map_err(error)?;
        machine
            .bus
            .chipset
            .sram_mut()
            .load_bytes(&bytes)
            .map_err(error)?;
        let (rtc, bytes) = PersistentFile::open(
            &self.saves.join("sony-hbf1xv-rtc.nvram"),
            52,
            0,
            true,
            &self.battery_policy,
        )
        .map_err(error)?;
        if rtc.existed() {
            machine.bus.rtc.load_battery(&bytes, 0).map_err(error)?;
        }
        Ok(MachineStores {
            halnote,
            chipset,
            rtc,
            rtc_baseline: machine.bus.rtc.battery_bytes().to_vec(),
        })
    }
    /// Compose a reset candidate before replacing the live machine. The worker
    /// has already validated its BIOS, RAM and audio configuration.
    pub fn populate_reset(
        &mut self,
        old: Option<&mut Machine>,
        candidate: &mut Machine,
    ) -> Result<()> {
        if let Some(old) = old {
            if old.bus.fdc.snapshot().busy {
                old.bus.fdc.write(0, 0xd0, old.cycles());
            }
            self.flush(old)?;
            for slot in 1..=2 {
                if let Some(previous) = old.bus.cartridge(slot) {
                    let mut cart =
                        Cartridge::new(previous.kind(), previous.rom().to_vec()).map_err(error)?;
                    if let Some(bytes) = previous.sram().map(Sram::bytes) {
                        cart.sram_mut()
                            .expect("same kind owns SRAM")
                            .load_bytes(bytes)
                            .map_err(error)?;
                    }
                    candidate.bus.insert_cartridge(slot, cart).map_err(error)?;
                }
            }
            if let Some(image) = old.bus.fdc.image() {
                candidate
                    .bus
                    .fdc
                    .insert(image.clone(), old.bus.fdc.drive().write_protected(), 0)
                    .map_err(error)?;
            }
        }
        let stores = self.stores_for(candidate)?;
        self.stores = Some(stores);
        Ok(())
    }
    fn flush_sram(file: &mut PersistentFile, sram: &mut Sram) -> Result<usize> {
        if !sram.dirty() {
            return Ok(0);
        }
        let version = sram.version();
        let changed = file.commit(sram.bytes()).map_err(error)?;
        sram.mark_clean_if_version(version);
        Ok(usize::from(changed))
    }
    fn flush_cart(&mut self, machine: &mut Machine, slot: u8) -> Result<usize> {
        let index = usize::from(slot - 1);
        let Some(binding) = &mut self.carts[index] else {
            return Ok(0);
        };
        let Some(file) = &mut binding.file else {
            return Ok(0);
        };
        let Some(sram) = machine
            .bus
            .cartridge_mut(slot)
            .and_then(Cartridge::sram_mut)
        else {
            return Err(format!(
                "cartridge {slot} disappeared before its battery save"
            ));
        };
        Self::flush_sram(file, sram)
    }
    fn flush_disk(&mut self, machine: &mut Machine) -> Result<usize> {
        match (&mut self.disk, machine.bus.fdc.image_mut()) {
            (Some(file), Some(image)) => file.flush(image).map(usize::from).map_err(error),
            _ => Ok(0),
        }
    }
    pub fn flush(&mut self, machine: &mut Machine) -> Result<usize> {
        let mut saved = 0;
        let mut errors = Vec::new();
        for result in [
            self.flush_disk(machine),
            self.flush_cart(machine, 1),
            self.flush_cart(machine, 2),
        ] {
            match result {
                Ok(count) => saved += count,
                Err(message) => errors.push(message),
            }
        }
        if let Some(stores) = &mut self.stores {
            for result in [
                Self::flush_sram(&mut stores.halnote, machine.bus.firmware.sram_mut()),
                Self::flush_sram(&mut stores.chipset, machine.bus.chipset.sram_mut()),
            ] {
                match result {
                    Ok(count) => saved += count,
                    Err(message) => errors.push(message),
                }
            }
            machine.bus.rtc.advance_to(machine.cycles());
            let bytes = machine.bus.rtc.battery_bytes().to_vec();
            if bytes != stores.rtc_baseline {
                match stores.rtc.commit(&bytes) {
                    Ok(changed) => {
                        saved += usize::from(changed);
                        stores.rtc_baseline = bytes;
                    }
                    Err(failure) => errors.push(error(failure)),
                }
            }
        }
        if errors.is_empty() {
            Ok(saved)
        } else {
            Err(errors.join("; "))
        }
    }
    pub fn mount_disk(&mut self, machine: &mut Machine, path: &Path, writable: bool) -> Result<()> {
        let prepared = self.prepare_disk(path, writable)?;
        self.commit_disk(machine, prepared)
    }
    fn prepare_disk(&self, path: &Path, writable: bool) -> Result<PreparedDisk> {
        let (file, image) =
            DiskFile::open(&self.path(path), writable, &self.disk_policy).map_err(|failure| {
                format!(
                    "{failure}. External disks can be imported into local/disks for writable use."
                )
            })?;
        let identity = file.path().canonicalize().map_err(error)?;
        Ok(PreparedDisk {
            file,
            image,
            identity,
        })
    }
    fn commit_disk(&mut self, machine: &mut Machine, mut prepared: PreparedDisk) -> Result<()> {
        if machine.bus.fdc.snapshot().busy {
            return Err(
                "Disk controller is busy. If paused, choose Resume; wait for activity to stop, then retry the disk exchange"
                    .into(),
            );
        }
        self.flush_disk(machine)?;
        if self
            .disk_identity
            .as_ref()
            .is_some_and(|old| same_path(old, &prepared.identity))
        {
            let refreshed = self.prepare_disk(prepared.file.path(), prepared.file.writable())?;
            if !same_path(&prepared.identity, &refreshed.identity) {
                return Err(
                    "Disk path changed while preparing the exchange; mounted disk retained".into(),
                );
            }
            prepared = refreshed;
        }
        let writable = prepared.file.writable();
        machine
            .bus
            .fdc
            .insert(prepared.image, !writable, machine.cycles())
            .map_err(error)?;
        self.disk_identity = Some(prepared.identity);
        self.disk = Some(prepared.file);
        self.disk_queue
            .observe(self.disk_identity.as_deref(), writable);
        Ok(())
    }
    fn validate_queue(
        &self,
        paths: &[PathBuf],
    ) -> Result<(Vec<DiskQueueEntry>, Option<PreparedDisk>)> {
        if paths.len() > MAX_DISK_QUEUE {
            return Err(format!(
                "A disk queue may contain at most {MAX_DISK_QUEUE} images"
            ));
        }
        let mut entries: Vec<DiskQueueEntry> = Vec::with_capacity(paths.len());
        let mut first = None;
        for path in paths {
            let prepared = self.prepare_disk(path, false)?;
            if entries
                .iter()
                .any(|entry| same_path(&entry.path, &prepared.identity))
            {
                return Err(format!(
                    "Disk queue contains the same resolved path twice: {}",
                    path.display()
                ));
            }
            entries.push(DiskQueueEntry {
                path: prepared.identity.clone(),
                writable: false,
            });
            if first.is_none() {
                first = Some(prepared);
            }
        }
        Ok((entries, first))
    }
    pub fn disk_queue(&self) -> DiskQueueSnapshot {
        self.disk_queue.snapshot()
    }
    pub fn clear_disk_queue(&mut self) {
        self.disk_queue = DiskQueue::default();
    }
    pub fn set_disk_queue(&mut self, machine: &mut Machine, paths: &[PathBuf]) -> Result<()> {
        let (entries, first) = self.validate_queue(paths)?;
        if let Some(first) = first {
            self.commit_disk(machine, first)?;
        }
        self.disk_queue.replace(
            entries,
            self.disk_identity.as_deref(),
            !machine.bus.fdc.drive().write_protected(),
        );
        Ok(())
    }
    /// Build the complete picker-boot candidate before any outgoing save.
    /// Slot 1 is deliberately absent; slot 2 is a separate user/device choice.
    pub fn prepare_disk_boot(
        &self,
        old: &Machine,
        candidate: &mut Machine,
        paths: &[PathBuf],
    ) -> Result<DiskBoot> {
        if paths.is_empty() {
            return Err("Choose at least one disk to load and boot".into());
        }
        if old.bus.fdc.snapshot().busy {
            return Err("Disk operation in progress. If paused, choose Resume; wait for the drive activity LED to stop, then load the disks again.".into());
        }
        let (entries, first) = self.validate_queue(paths)?;
        let first = first.expect("nonempty validated disk queue");
        if let Some(previous) = old.bus.cartridge(2) {
            let mut cart =
                Cartridge::new(previous.kind(), previous.rom().to_vec()).map_err(error)?;
            if let Some(bytes) = previous.sram().map(Sram::bytes) {
                cart.sram_mut()
                    .expect("same kind owns SRAM")
                    .load_bytes(bytes)
                    .map_err(error)?;
            }
            candidate.bus.insert_cartridge(2, cart).map_err(error)?;
        }
        candidate
            .bus
            .fdc
            .insert(first.image.clone(), true, 0)
            .map_err(error)?;
        self.stores_for(candidate)?;
        Ok(DiskBoot { entries, first })
    }
    pub fn commit_disk_boot(
        &mut self,
        old: &mut Machine,
        candidate: &mut Machine,
        prepared: DiskBoot,
    ) -> Result<()> {
        self.flush(old)?;
        // The selected first path may be the outgoing dirty disk. Reopen only
        // after saving so the cold boot uses its accepted latest bytes.
        let first = self.prepare_disk(prepared.first.file.path(), false)?;
        if !same_path(&first.identity, &prepared.first.identity) {
            return Err("Boot disk path changed while preparing the load; current machine and media retained".into());
        }
        let stores = self.stores_for(candidate)?;
        candidate
            .bus
            .fdc
            .insert(first.image, true, 0)
            .map_err(error)?;
        // Everything fallible has completed. Commit host bindings together;
        // the caller installs the already prepared Machine immediately after.
        self.disk_identity = Some(first.identity);
        self.disk = Some(first.file);
        self.disk_queue
            .replace(prepared.entries, self.disk_identity.as_deref(), false);
        self.carts[0] = None;
        self.stores = Some(stores);
        Ok(())
    }
    pub fn edit_disk_queue(&mut self, machine: Option<&Machine>, paths: &[PathBuf]) -> Result<()> {
        let (mut entries, _) = self.validate_queue(paths)?;
        for entry in &mut entries {
            if let Some(previous) = self
                .disk_queue
                .entries()
                .iter()
                .find(|old| same_path(&old.path, &entry.path))
            {
                entry.writable = previous.writable;
            }
        }
        let writable = machine.is_some_and(|vm| !vm.bus.fdc.drive().write_protected());
        self.disk_queue
            .replace(entries, self.disk_identity.as_deref(), writable);
        Ok(())
    }
    pub fn cycle_disk(&mut self, machine: &mut Machine, delta: i8) -> Result<()> {
        let next = self.disk_queue.candidate(delta)?;
        let prepared = self.prepare_disk(&next.path, next.writable)?;
        // Queue entries name the resolved image accepted earlier. A replaced
        // symlink/junction must not redirect a cycle to some unqueued image.
        // Reject before flush, so even dirty state is unchanged on failure.
        if !same_path(&next.path, &prepared.identity) {
            return Err("Queued disk path now resolves to a different image; update the disk queue before retrying. Mounted disk retained.".into());
        }
        self.commit_disk(machine, prepared)
    }
    pub fn eject_disk(&mut self, machine: &mut Machine, discard: bool) -> Result<()> {
        if machine.bus.fdc.snapshot().busy {
            if !discard {
                return Err("Disk controller is busy; the mounted disk was retained".into());
            }
            machine.bus.fdc.write(0, 0xd0, machine.cycles());
        }
        if discard {
            if let Some(image) = machine.bus.fdc.image_mut() {
                image.mark_clean();
            }
        } else {
            self.flush_disk(machine)?;
        }
        machine.bus.fdc.eject(machine.cycles()).map_err(error)?;
        self.disk = None;
        self.disk_identity = None;
        self.disk_queue.observe(None, false);
        Ok(())
    }
    pub fn set_disk_protected(&mut self, machine: &mut Machine, protected: bool) -> Result<()> {
        if !protected
            && machine
                .bus
                .fdc
                .image()
                .is_some_and(DiskImage::image_write_protected)
        {
            return Err("DMK image header is write protected; create a writable copy to preserve the original image".into());
        }
        let Some(old) = &self.disk else {
            return Err("No disk is mounted".into());
        };
        if !protected {
            let identity = old.path().canonicalize().map_err(error)?;
            if self
                .disk_identity
                .as_ref()
                .is_none_or(|accepted| !same_path(accepted, &identity))
            {
                return Err("Mounted disk path now resolves to a different image; remount it explicitly before enabling writes. Current protection and disk retained.".into());
            }
        }
        if !protected && !old.writable() {
            let (file, fresh) =
                DiskFile::open(old.path(), true, &self.disk_policy).map_err(|failure| {
                    format!("{failure}. Import a workspace copy to enable disk writes.")
                })?;
            let identity = file.path().canonicalize().map_err(error)?;
            if self
                .disk_identity
                .as_ref()
                .is_none_or(|accepted| !same_path(accepted, &identity))
            {
                return Err("Disk path changed while preparing write enable; current protection and disk retained.".into());
            }
            if machine
                .bus
                .fdc
                .image()
                .is_none_or(|image| image.bytes() != fresh.bytes())
            {
                return Err("Disk changed outside this session; write enable was refused".into());
            }
            self.disk = Some(file);
        }
        machine
            .bus
            .fdc
            .set_write_protected(protected, machine.cycles());
        self.disk_queue
            .observe(self.disk_identity.as_deref(), !protected);
        Ok(())
    }
    fn unique_disk_path(&mut self, label: &str) -> PathBuf {
        self.serial = self.serial.wrapping_add(1);
        self.workspace.join("local/disks").join(format!(
            "{label}-{}-{}-{}.dsk",
            std::process::id(),
            self.stamp,
            self.serial
        ))
    }
    pub fn import_disk(
        &mut self,
        machine: &mut Machine,
        source: &Path,
        writable: bool,
    ) -> Result<PathBuf> {
        let (source_file, mut image) =
            DiskFile::open(source, false, &self.disk_policy).map_err(error)?;
        let source_identity = source_file.path().canonicalize().map_err(error)?;
        if machine.bus.fdc.snapshot().busy {
            return Err("Disk controller is busy; the mounted disk was retained".into());
        }
        let same_mount = self.disk.as_ref().is_some_and(|mounted| {
            match (
                mounted.path().canonicalize(),
                source_file.path().canonicalize(),
            ) {
                (Ok(left), Ok(right)) if cfg!(windows) => left
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&right.to_string_lossy()),
                (Ok(left), Ok(right)) => left == right,
                _ => mounted.path() == source_file.path(),
            }
        });
        if same_mount && let Some(current) = machine.bus.fdc.image() {
            // A writable copy of the inserted disk includes current guest
            // changes, rather than the older bytes that were last persisted.
            image = current.clone();
        }
        self.flush_disk(machine)?;
        let mut path = self.unique_disk_path("import");
        if image.is_dmk() {
            path.set_extension("dmk");
        }
        if writable {
            image.set_image_write_protected(false);
        }
        self.disk_policy
            .create_image(&path, &image)
            .map_err(error)?;
        self.mount_disk(machine, &path, writable)?;
        self.disk_queue.imported(
            &source_identity,
            DiskQueueEntry {
                path: self
                    .disk_identity
                    .as_ref()
                    .expect("mounted imported copy")
                    .clone(),
                writable,
            },
        );
        Ok(path)
    }
    pub fn new_disk(&mut self, machine: &mut Machine, path: Option<&Path>) -> Result<PathBuf> {
        let path = path
            .map(Path::to_owned)
            .unwrap_or_else(|| self.unique_disk_path("blank"));
        if machine.bus.fdc.snapshot().busy {
            return Err("Disk controller is busy. If paused, choose Resume; wait for activity to stop, then retry creating the disk".into());
        }
        // Reject invalid/occupied destinations before saving anything, then
        // save the outgoing disk before reserving a new filename. A failed
        // save must leave a named creation retryable after the cause is fixed.
        let path = self.disk_policy.validate(&path).map_err(error)?;
        if path.exists() {
            return Err(format!(
                "Disk destination already exists: {}",
                path.display()
            ));
        }
        self.flush_disk(machine)?;
        self.disk_policy
            .create_image(&path, &DiskImage::formatted_720k())
            .map_err(error)?;
        self.mount_disk(machine, &path, true)?;
        Ok(self.disk.as_ref().expect("mounted disk").path().to_owned())
    }
    pub fn prepare_cart(
        &self,
        slot: u8,
        path: &Path,
        kind: MapperKind,
    ) -> Result<PreparedCartridge> {
        if !(1..=2).contains(&slot) {
            return Err("Cartridge slot must be 1 or 2".into());
        }
        let (path, bytes) = self.read_rom(path, kind)?;
        self.prepare_cart_bytes(slot, path, kind, bytes, None)
    }
    /// Optional built-in startup device, prepared without touching live slot
    /// bindings. The standard 64K FM-PAC identifier prevents a plausible-size
    /// unrelated ROM from silently becoming the default expansion.
    pub fn prepare_startup_fmpac(
        &self,
        candidate: &mut Machine,
        path: &Path,
    ) -> Result<StartupCartridge> {
        let (path, bytes) = self.read_rom(path, MapperKind::FmPac)?;
        if bytes.len() != 65536
            || bytes.get(..2) != Some(b"AB")
            || bytes.get(0x18..0x20) != Some(b"PAC2OPLL")
        {
            return Err(
                "Startup FM-PAC must be a 64 KiB ROM with AB/PAC2OPLL identification".into(),
            );
        }
        let report = detect_rom(&bytes);
        let prepared = self.prepare_cart_bytes(2, path, MapperKind::FmPac, bytes, Some(report))?;
        candidate
            .bus
            .insert_cartridge(2, prepared.cart)
            .map_err(error)?;
        Ok(StartupCartridge {
            binding: prepared.binding,
        })
    }
    pub fn commit_startup_fmpac(&mut self, prepared: StartupCartridge) {
        self.carts[1] = Some(prepared.binding);
    }
    pub fn prepare_cart_bytes(
        &self,
        slot: u8,
        path: PathBuf,
        kind: MapperKind,
        bytes: Vec<u8>,
        detection: Option<DetectionReport>,
    ) -> Result<PreparedCartridge> {
        if !(1..=2).contains(&slot) {
            return Err("Cartridge slot must be 1 or 2".into());
        }
        let mut cart = Cartridge::new(kind, bytes).map_err(error)?;
        let file = if let Some(sram) = cart.sram() {
            let target = self
                .saves
                .join(format!("cart{slot}-{kind}-{}.sram", sha256_hex(cart.rom())));
            let format = if kind == MapperKind::FmPac {
                PersistentFormat::FmPac
            } else {
                PersistentFormat::Raw {
                    length: sram.len(),
                    fill: sram.bytes()[0],
                }
            };
            let (file, bytes) =
                PersistentFile::open_with_format(&target, format, true, &self.battery_policy)
                    .map_err(error)?;
            cart.sram_mut()
                .expect("SRAM kind")
                .load_bytes(&bytes)
                .map_err(error)?;
            Some(file)
        } else {
            None
        };
        Ok(PreparedCartridge {
            slot,
            cart,
            binding: CartBinding {
                path,
                kind,
                file,
                detection,
            },
        })
    }
    /// Populate and validate every candidate device before writing old saves.
    /// The old controller is deliberately untouched, including its IRQ lines.
    pub fn prepare_cart_reboot(
        &self,
        old: &Machine,
        candidate: &mut Machine,
        replacement: PreparedCartridge,
    ) -> Result<CartridgeBoot> {
        if old.bus.fdc.snapshot().busy {
            return Err("Disk operation in progress; wait for the drive activity LED to stop, then insert the ROM again.".into());
        }
        for slot in 1..=2 {
            if slot != replacement.slot
                && let Some(previous) = old.bus.cartridge(slot)
            {
                let mut cart =
                    Cartridge::new(previous.kind(), previous.rom().to_vec()).map_err(error)?;
                if let Some(bytes) = previous.sram().map(Sram::bytes) {
                    cart.sram_mut()
                        .expect("same kind owns SRAM")
                        .load_bytes(bytes)
                        .map_err(error)?;
                }
                candidate.bus.insert_cartridge(slot, cart).map_err(error)?;
            }
        }
        candidate
            .bus
            .insert_cartridge(replacement.slot, replacement.cart)
            .map_err(error)?;
        if let Some(image) = old.bus.fdc.image() {
            candidate
                .bus
                .fdc
                .insert(image.clone(), old.bus.fdc.drive().write_protected(), 0)
                .map_err(error)?;
        }
        // Validate all target battery formats now. These read-only handles are
        // refreshed after successful old saves, so their baselines cannot go stale.
        self.stores_for(candidate)?;
        Ok(CartridgeBoot {
            slot: replacement.slot,
            binding: replacement.binding,
        })
    }
    /// A failed save or refreshed-file read leaves the old Machine and slot
    /// bindings installed. Successful independent saves remain acknowledged.
    pub fn commit_cart_reboot(
        &mut self,
        old: &mut Machine,
        candidate: &mut Machine,
        mut replacement: CartridgeBoot,
    ) -> Result<()> {
        self.flush(old)?;
        if let Some(file) = &replacement.binding.file {
            let (fresh, bytes) = PersistentFile::open_with_format(
                file.path(),
                file.format(),
                true,
                &self.battery_policy,
            )
            .map_err(error)?;
            candidate
                .bus
                .cartridge_mut(replacement.slot)
                .expect("prepared replacement cartridge")
                .sram_mut()
                .expect("same SRAM kind")
                .load_bytes(&bytes)
                .map_err(error)?;
            replacement.binding.file = Some(fresh);
        }
        let stores = self.stores_for(candidate)?;
        // Refresh clean flags after the flush. Candidate validation happened
        // while these same bytes were still dirty in the old owned image.
        if let Some(image) = old.bus.fdc.image() {
            *candidate
                .bus
                .fdc
                .image_mut()
                .expect("prepared mounted disk") = image.clone();
        }
        self.carts[usize::from(replacement.slot - 1)] = Some(replacement.binding);
        self.stores = Some(stores);
        Ok(())
    }
    pub fn eject_cart(&mut self, machine: &mut Machine, slot: u8, discard: bool) -> Result<()> {
        if !(1..=2).contains(&slot) {
            return Err("Cartridge slot must be 1 or 2".into());
        }
        if discard {
            if let Some(sram) = machine
                .bus
                .cartridge_mut(slot)
                .and_then(Cartridge::sram_mut)
            {
                sram.mark_clean();
            }
        } else {
            self.flush_cart(machine, slot)?;
        }
        machine.bus.unload_cartridge(slot).map_err(error)?;
        self.carts[usize::from(slot - 1)] = None;
        Ok(())
    }
    pub fn snapshots(
        &self,
        machine: Option<&Machine>,
    ) -> (Option<DiskSnapshot>, [Option<CartridgeSnapshot>; 2]) {
        let disk = self.disk.as_ref().and_then(|file| {
            machine.map(|vm| DiskSnapshot {
                path: file.path().to_owned(),
                dirty: vm.bus.fdc.image().is_some_and(DiskImage::is_dirty),
                write_protected: vm.bus.fdc.drive().write_protected(),
                busy: vm.bus.fdc.snapshot().busy,
            })
        });
        let carts = core::array::from_fn(|index| {
            self.carts[index].as_ref().map(|binding| CartridgeSnapshot {
                path: binding.path.clone(),
                kind: binding.kind,
                dirty: machine
                    .and_then(|vm| vm.bus.cartridge(index as u8 + 1))
                    .and_then(Cartridge::sram)
                    .is_some_and(Sram::dirty),
                save_path: binding.file.as_ref().map(|file| file.path().to_owned()),
                detection: binding.detection.clone(),
            })
        });
        (disk, carts)
    }
    pub fn artifact(&mut self, directory: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf> {
        let path = self
            .disk_policy
            .validate(&directory.join(name))
            .map_err(error)?;
        if !path.starts_with(self.workspace.join("artifacts")) {
            return Err("Captures must stay under workspace artifacts/".into());
        }
        self.disk_policy.create_bytes(&path, bytes).map_err(error)?;
        Ok(path)
    }
    pub fn capture_stem(&mut self) -> String {
        self.serial = self.serial.wrapping_add(1);
        format!("capture-{}-{}", self.stamp, self.serial)
    }
    pub fn recover(&mut self, machine: &Machine) -> Result<()> {
        let mut results = Vec::new();
        if let Some(image) = machine.bus.fdc.image().filter(|image| image.is_dirty()) {
            let mut path = self.unique_disk_path("recovery");
            if image.is_dmk() {
                path.set_extension("dmk");
            }
            results.push(self.disk_policy.create_image(&path, image).map_err(error));
        }
        for slot in 1..=2 {
            if let Some(sram) = machine
                .bus
                .cartridge(slot)
                .and_then(Cartridge::sram)
                .filter(|sram| sram.dirty())
            {
                let bytes =
                    if machine.bus.cartridge(slot).expect("present").kind() == MapperKind::FmPac {
                        PersistentFormat::FmPac
                            .encode(sram.bytes())
                            .map_err(error)?
                    } else {
                        sram.bytes().to_vec()
                    };
                let stem = self.capture_stem();
                results.push(
                    self.artifact(
                        Path::new("artifacts/session-recovery"),
                        &format!("{stem}-cart{slot}.sram"),
                        &bytes,
                    )
                    .map(|_| ()),
                );
            }
        }
        for (name, bytes) in [
            ("halnote", machine.bus.firmware.sram().bytes()),
            ("chipset", machine.bus.chipset.sram().bytes()),
            ("rtc", machine.bus.rtc.battery_bytes().as_slice()),
        ] {
            let stem = self.capture_stem();
            results.push(
                self.artifact(
                    Path::new("artifacts/session-recovery"),
                    &format!("{stem}-{name}.bin"),
                    bytes,
                )
                .map(|_| ()),
            );
        }
        let errors: Vec<_> = results
            .into_iter()
            .filter_map(std::result::Result::err)
            .collect();
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }
}
