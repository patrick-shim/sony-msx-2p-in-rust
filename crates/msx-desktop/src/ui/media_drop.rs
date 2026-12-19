//! Validate a complete native drop before submitting any media operation.
//! Filesystem/content validation remains the worker's responsibility.
use super::app::StudioApp;
use egui::DroppedFile;
use msx_session::MAX_DISK_QUEUE;
use std::path::PathBuf;

#[derive(Debug, PartialEq, Eq)]
enum DropIntent {
    Disk(PathBuf),
    DiskSet(Vec<PathBuf>),
    Cartridge(PathBuf),
}

fn classify(files: &[DroppedFile]) -> Result<Option<DropIntent>, &'static str> {
    if files.is_empty() {
        return Ok(None);
    }
    if files.len() > MAX_DISK_QUEUE {
        return Err("A disk queue holds at most 64 images. Drop a smaller set.");
    }
    let mut disks = Vec::new();
    let mut cartridge = None;
    for file in files {
        let path = file.path.as_ref().ok_or(
            "This drop has no local file path. Open the saved disk image or cartridge file.",
        )?;
        match path
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str()
        {
            "dsk" | "dmk" => disks.push(path.clone()),
            "rom" | "mx1" | "mx2" | "bin" if cartridge.is_none() => {
                cartridge = Some(path.clone());
            }
            "rom" | "mx1" | "mx2" | "bin" => {
                return Err("Drop one cartridge at a time, or use Open ROM in the desired slot.");
            }
            _ => {
                return Err(
                    "Drop .dsk or .dmk disk images, or one .rom, .mx1, .mx2 or .bin cartridge.",
                );
            }
        }
    }
    if let Some(path) = cartridge {
        if !disks.is_empty() {
            return Err(
                "Drop a disk set or one cartridge separately. The running media were kept.",
            );
        }
        return Ok(Some(DropIntent::Cartridge(path)));
    }
    Ok(Some(if disks.len() == 1 {
        DropIntent::Disk(disks.remove(0))
    } else {
        DropIntent::DiskSet(disks)
    }))
}

impl StudioApp {
    pub(super) fn handle_media_drop(&mut self, files: &[DroppedFile]) {
        match classify(files) {
            Ok(Some(intent)) => {
                self.prefs.keyboard_capture = false;
                match intent {
                    DropIntent::Disk(path) => self.open_disk(path),
                    DropIntent::DiskSet(paths) => {
                        self.replace_disk_queue(paths);
                    }
                    DropIntent::Cartridge(path) => self.open_cartridge(1, path),
                }
            }
            Ok(None) => {}
            Err(message) => self.notice = Some(message.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(paths: &[&str]) -> Vec<DroppedFile> {
        paths
            .iter()
            .map(|path| DroppedFile {
                path: Some(PathBuf::from(path)),
                ..Default::default()
            })
            .collect()
    }

    #[test]
    fn a_disk_set_keeps_the_supplied_order_and_accepts_uppercase_extensions() {
        assert_eq!(
            classify(&files(&["disk-c.DSK", "disk-a.dsk", "disk-b.dSk"])),
            Ok(Some(DropIntent::DiskSet(vec![
                "disk-c.DSK".into(),
                "disk-a.dsk".into(),
                "disk-b.dSk".into(),
            ])))
        );
        assert_eq!(
            classify(&files(&["game.MX2"])),
            Ok(Some(DropIntent::Cartridge("game.MX2".into())))
        );
    }

    #[test]
    fn a_whole_drop_is_rejected_before_any_partial_media_selection() {
        for paths in [
            vec!["disk.dsk", "notes.txt"],
            vec!["disk.dsk", "game.rom"],
            vec!["game.rom", "disk.dsk"],
            vec!["one.rom", "two.rom"],
        ] {
            assert!(classify(&files(&paths)).is_err());
        }
        assert!(classify(&[DroppedFile::default()]).is_err());
        assert!(classify(&vec![DroppedFile::default(); MAX_DISK_QUEUE + 1]).is_err());
        assert_eq!(classify(&[]), Ok(None));
    }

    #[test]
    fn local_dmk_images_share_the_disk_queue_without_losing_order_or_type() {
        assert_eq!(
            classify(&files(&["protected.DMK"])),
            Ok(Some(DropIntent::Disk("protected.DMK".into())))
        );
        assert_eq!(
            classify(&files(&[
                "track-layout.dmk",
                "sector-image.dsk",
                "second.DmK"
            ])),
            Ok(Some(DropIntent::DiskSet(vec![
                "track-layout.dmk".into(),
                "sector-image.dsk".into(),
                "second.DmK".into()
            ])))
        );
        assert!(classify(&files(&["track-layout.dmk", "game.rom"])).is_err());
        assert!(classify(&files(&["track-layout.dmk", "notes.txt"])).is_err());
    }
}
