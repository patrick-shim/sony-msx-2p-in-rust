//! State branches own fresh files. Historical bytes never rebind an ordinary
//! battery save or the user's writable disk to an older machine timeline.
use super::*;
use crate::{
    StateBranch,
    saved_state::{SavedSession, path_text},
};
use sony_msx::machine::BiosImages;
impl Media {
    pub(crate) fn state_manifest(
        &self,
        vm: &Machine,
        bios: &Path,
        cassette: Option<&Path>,
        powered: bool,
        speed: u16,
    ) -> Result<SavedSession> {
        let cartridges = std::array::from_fn(|i| {
            self.carts[i]
                .as_ref()
                .map(|cart| path_text(&cart.path))
                .transpose()
        });
        let [a, b] = cartridges;
        Ok(SavedSession {
            bios_directory: path_text(bios)?,
            cartridges: [a?, b?],
            disk_source: self
                .disk
                .as_ref()
                .map(|file| path_text(file.path()))
                .transpose()?,
            disk_writable: self.disk.as_ref().is_some_and(DiskFile::writable),
            disk_queue: self
                .disk_queue
                .entries()
                .iter()
                .map(|entry| Ok((path_text(&entry.path)?, entry.writable)))
                .collect::<Result<Vec<_>>>()?,
            cassette: cassette.map(path_text).transpose()?,
            powered,
            speed,
            machine: vm.save_state().map_err(error)?,
        })
    }
    pub(crate) fn state_candidate(&self, state: &SavedSession) -> Result<Machine> {
        let metadata = Machine::state_metadata(&state.machine).map_err(error)?;
        let bios = Path::new(&state.bios_directory);
        // Bound every immutable firmware read before the ordinary loader. The
        // loader also validates exact sizes after reading; no synthesized ROMs.
        let mut firmware = Vec::new();
        for (name, size) in BiosImages::FILES {
            let file = File::open(bios.join(name)).map_err(error)?;
            if file.metadata().map_err(error)?.len() != size as u64 {
                return Err(format!("State firmware {name} has the wrong length"));
            }
            let mut bytes = Vec::new();
            file.take(size as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(error)?;
            if bytes.len() != size {
                return Err(format!("State firmware {name} changed while opening"));
            }
            firmware.push(bytes);
        }
        let mut firmware = firmware.into_iter();
        let images = BiosImages {
            bios: firmware.next().expect("seven images"),
            extension: firmware.next().expect("seven images"),
            disk: firmware.next().expect("seven images"),
            kanji_driver: firmware.next().expect("seven images"),
            music: firmware.next().expect("seven images"),
            kanji_font: firmware.next().expect("seven images"),
            firmware: firmware.next().expect("seven images"),
        };
        let mut carts: [Option<(MapperKind, Vec<u8>)>; 2] = [None, None];
        for (i, cart) in carts.iter_mut().enumerate() {
            match (&metadata.cartridges[i], &state.cartridges[i]) {
                (None, None) => {}
                (Some(identity), Some(path)) => {
                    let kind: MapperKind = identity.mapper.parse().map_err(error)?;
                    let (_, bytes) = self.read_rom(Path::new(path), kind)?;
                    *cart = Some((kind, bytes));
                }
                _ => return Err("State cartridge manifest does not match its machine".into()),
            }
        }
        Machine::from_state(&state.machine, images, carts).map_err(error)
    }
    pub(crate) fn state_branch(
        &self,
        vm: &Machine,
        state: &SavedSession,
        id: &str,
        preparation: &mut crate::state_preparation::StatePreparation,
    ) -> Result<(Self, StateBranch)> {
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return Err("Invalid state branch name".into());
        }
        let branch = StateBranch {
            id: id.to_owned(),
            saves_directory: self
                .workspace
                .join("local/saves")
                .join(format!("state-{id}")),
            disks_directory: self
                .workspace
                .join("local/disks")
                .join(format!("state-{id}")),
        };
        let mut media = Self::new(&self.workspace, &branch.saves_directory)?;
        preparation.reserve_directory(&media.battery_policy, &branch.saves_directory)?;
        let mut bind =
            |path: &Path, format: PersistentFormat, bytes: &[u8]| -> Result<PersistentFile> {
                let encoded = format.encode(bytes).map_err(error)?;
                preparation.create(&media.battery_policy, path, &encoded)?;
                let (file, loaded) =
                    PersistentFile::open_with_format(path, format, true, &media.battery_policy)
                        .map_err(error)?;
                if loaded != bytes {
                    return Err("State branch changed while opening".into());
                }
                Ok(file)
            };
        for i in 0..2 {
            if let Some(cart) = vm.bus.cartridge(i as u8 + 1) {
                let path = state.cartridges[i]
                    .as_ref()
                    .ok_or("State cartridge path is missing")?;
                let file = if let Some(sram) = cart.sram() {
                    let format = if cart.kind() == MapperKind::FmPac {
                        PersistentFormat::FmPac
                    } else {
                        PersistentFormat::Raw {
                            length: sram.len(),
                            fill: 0xff,
                        }
                    };
                    Some(bind(
                        &branch.saves_directory.join(format!(
                            "cart{}-{}-{}.sram",
                            i + 1,
                            cart.kind(),
                            sha256_hex(cart.rom())
                        )),
                        format,
                        sram.bytes(),
                    )?)
                } else {
                    None
                };
                media.carts[i] = Some(CartBinding {
                    path: PathBuf::from(path),
                    kind: cart.kind(),
                    file,
                    detection: None,
                });
            }
        }
        let halnote = bind(
            &branch.saves_directory.join(format!(
                "halnote-{}.sram",
                sha256_hex(vm.bus.firmware.image())
            )),
            PersistentFormat::Raw {
                length: 16384,
                fill: 0,
            },
            vm.bus.firmware.sram().bytes(),
        )?;
        let chipset = bind(
            &branch.saves_directory.join("sony-hbf1xv-chipset.sram"),
            PersistentFormat::Raw {
                length: 16,
                fill: 0,
            },
            vm.bus.chipset.sram().bytes(),
        )?;
        let rtc_bytes = vm.bus.rtc.battery_bytes().to_vec();
        let rtc = bind(
            &branch.saves_directory.join("sony-hbf1xv-rtc.nvram"),
            PersistentFormat::Raw {
                length: 52,
                fill: 0,
            },
            &rtc_bytes,
        )?;
        media.stores = Some(MachineStores {
            halnote,
            chipset,
            rtc,
            rtc_baseline: rtc_bytes,
        });
        if let Some(image) = vm.bus.fdc.image() {
            preparation.reserve_directory(&media.disk_policy, &branch.disks_directory)?;
            let extension = if image.is_dmk() { "dmk" } else { "dsk" };
            let path = branch.disks_directory.join(format!("drive1.{extension}"));
            preparation.create(&media.disk_policy, &path, image.bytes())?;
            let (file, loaded) =
                DiskFile::open(&path, state.disk_writable, &media.disk_policy).map_err(error)?;
            if loaded.bytes() != image.bytes() {
                return Err("State disk branch changed while opening".into());
            }
            media.disk_identity = Some(path.clone());
            media.disk = Some(file);
        } else if state.disk_source.is_some() {
            return Err("State disk manifest does not match its machine".into());
        }
        // Unmounted queue members are read-only references, not embedded disk
        // versions. Require an explicit later writable import/unlock instead
        // of allowing a restored timeline to write an ordinary queued file.
        let mut entries = state
            .disk_queue
            .iter()
            .map(|(path, _)| DiskQueueEntry {
                path: PathBuf::from(path),
                writable: false,
            })
            .collect::<Vec<_>>();
        if let (Some(source), Some(target)) = (&state.disk_source, &media.disk_identity) {
            for entry in &mut entries {
                if same_path(&entry.path, Path::new(source)) {
                    entry.path = target.clone();
                    entry.writable = state.disk_writable;
                }
            }
        }
        media
            .disk_queue
            .replace(entries, media.disk_identity.as_deref(), state.disk_writable);
        Ok((media, branch))
    }
}
