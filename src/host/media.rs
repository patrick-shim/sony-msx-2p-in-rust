//! Session persistence policy. A failed write-back preserves a separate local
//! recovery image before the in-memory machine is dropped by the headless host.
use msx_disk_image::DiskImage;
use msx_disk_storage::{DiskFile, WritePolicy};
use std::{io, path::PathBuf};

pub fn flush_with_recovery(
    file: &mut DiskFile,
    image: &mut DiskImage,
    policy: &WritePolicy,
    cycle: u64,
) -> io::Result<bool> {
    match file.flush(image) {
        Ok(saved) => Ok(saved),
        Err(error) => {
            for sequence in 0..32 {
                let path = PathBuf::from(format!(
                    "artifacts/disk-recovery/{}-{cycle}-{sequence}.{}",
                    std::process::id(),
                    if image.is_dmk() { "dmk" } else { "dsk" }
                ));
                match policy.create_image(&path, image) {
                    Ok(()) => {
                        return Err(io::Error::other(format!(
                            "disk write-back failed: {error}; dirty image preserved at {}",
                            policy.validate(&path)?.display()
                        )));
                    }
                    Err(recovery) if recovery.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(recovery) => {
                        return Err(io::Error::other(format!(
                            "disk write-back failed: {error}; recovery write also failed: {recovery}"
                        )));
                    }
                }
            }
            Err(io::Error::other(format!(
                "disk write-back failed: {error}; recovery filenames exhausted"
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    mod scratch {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/support/temp_workspace.rs"
        ));
    }
    use scratch::TempWorkspace;
    #[test]
    fn a_failed_commit_reports_a_recoverable_copy_and_keeps_dirty_state() {
        let scratch = TempWorkspace::new("media-host");
        let policy = WritePolicy::new(scratch.path()).unwrap();
        let path = PathBuf::from("local/disks/disk.dsk");
        policy
            .create_image(&path, &DiskImage::formatted_720k())
            .unwrap();
        let (mut file, mut image) = DiskFile::open(&path, false, &policy).unwrap();
        image.write_sector(0, 0, 2, &[0x71; 512]).unwrap();
        let error = flush_with_recovery(&mut file, &mut image, &policy, 123).unwrap_err();
        assert!(image.is_dirty());
        let message = error.to_string();
        let recovered = message
            .split("dirty image preserved at ")
            .nth(1)
            .expect("a recovery path must be returned");
        assert_eq!(std::fs::read(recovered).unwrap(), image.bytes());
        assert_ne!(
            std::fs::read(policy.validate(&path).unwrap()).unwrap(),
            image.bytes()
        );
    }
}
