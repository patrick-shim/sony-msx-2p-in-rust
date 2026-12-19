use super::*;

impl StudioApp {
    pub fn pick(&mut self, kind: &str) {
        self.prefs.keyboard_capture = false;
        self.release_input();
        let resume = self
            .snapshot
            .as_ref()
            .is_some_and(|s| s.running && !s.paused);
        if resume {
            self.send(Command::SetPaused(true));
        }
        if let Some(audio) = &self.audio {
            audio.set_paused(true);
        }
        self.audio_paused = true;
        let dialog = rfd::FileDialog::new().set_directory(&self.workspace);
        match kind {
            "bios" => {
                if let Some(path) = dialog
                    .set_title("Choose the folder containing the Sony BIOS ROMs")
                    .pick_folder()
                {
                    self.select_bios_directory(path);
                }
            }
            "disk" => {
                if let Some(path) = dialog.add_filter("Disk image", &["dsk", "dmk"]).pick_file() {
                    self.open_disk(path);
                }
            }
            "disk-queue" => {
                if let Some(paths) = dialog
                    .set_title("Queue MSX disk images")
                    .add_filter("Disk image", &["dsk", "dmk"])
                    .pick_files()
                {
                    self.replace_disk_queue(paths);
                }
            }
            "cart1" | "cart2" => {
                if let Some(path) = dialog
                    .add_filter("Cartridge ROM", &["rom", "mx1", "mx2", "bin"])
                    .pick_file()
                {
                    self.open_cartridge(if kind == "cart1" { 1 } else { 2 }, path);
                }
            }
            _ => (),
        }
        if resume {
            self.send(Command::SetPaused(false));
        }
        if let Some(audio) = &self.audio {
            audio.clear();
        }
    }
    pub(super) fn select_bios_directory(&mut self, directory: PathBuf) -> bool {
        // The worker prepares a candidate before replacing the live machine.
        // Persist only its acknowledged directory, never a pending selection
        // that may fail validation or saving outgoing media.
        self.send(Command::LoadBios { directory })
    }
    pub fn open_disk(&mut self, path: PathBuf) {
        self.release_input();
        self.send(Command::MountDisk {
            path,
            writable: false,
        });
    }
    pub fn open_cartridge(&mut self, slot: u8, path: PathBuf) {
        self.release_input();
        let kind = self.mapper[usize::from(slot - 1)];
        let command = match kind {
            Some(kind) => Command::MountCartridge {
                slot,
                path: path.clone(),
                kind,
            },
            None => Command::MountCartridgeAuto {
                slot,
                path: path.clone(),
            },
        };
        self.send(command);
    }
    pub fn capture(&mut self) {
        self.send(Command::Capture {
            directory: self.workspace.join("artifacts/desktop"),
        });
    }
}
