//! Immutable BIOS loading. Missing or wrong-sized firmware is an error rather
//! than a synthesized ROM, so a successful boot always uses the supplied bytes.
use std::{
    fmt, fs, io,
    path::{Path, PathBuf},
};

pub struct BiosImages {
    pub bios: Vec<u8>,
    pub extension: Vec<u8>,
    pub disk: Vec<u8>,
    pub kanji_driver: Vec<u8>,
    pub music: Vec<u8>,
    pub kanji_font: Vec<u8>,
    pub firmware: Vec<u8>,
}
#[derive(Debug)]
pub enum BiosError {
    Read {
        path: PathBuf,
        source: io::Error,
    },
    Size {
        path: PathBuf,
        expected: usize,
        actual: usize,
    },
}
impl fmt::Display for BiosError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read { path, source } => {
                write!(f, "cannot read BIOS {}: {source}", path.display())
            }
            Self::Size {
                path,
                expected,
                actual,
            } => write!(
                f,
                "BIOS {} has {actual} bytes; expected {expected}",
                path.display()
            ),
        }
    }
}
impl std::error::Error for BiosError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Read { source, .. } => Some(source),
            _ => None,
        }
    }
}
impl BiosImages {
    pub const FILES: [(&'static str, usize); 7] = [
        ("f1xvbios.rom", 32768),
        ("f1xvext.rom", 16384),
        ("f1xvdisk.rom", 16384),
        ("f1xvkdr.rom", 32768),
        ("f1xvmus.rom", 16384),
        ("f1xvkfn.rom", 262144),
        ("f1xvfirm.rom", 1048576),
    ];
    pub fn load(directory: &Path) -> Result<Self, BiosError> {
        let read = |index: usize| -> Result<Vec<u8>, BiosError> {
            let (filename, expected) = Self::FILES[index];
            let path = directory.join(filename);
            let bytes = fs::read(&path).map_err(|source| BiosError::Read {
                path: path.clone(),
                source,
            })?;
            if bytes.len() != expected {
                return Err(BiosError::Size {
                    path,
                    expected,
                    actual: bytes.len(),
                });
            }
            Ok(bytes)
        };
        Ok(Self {
            bios: read(0)?,
            extension: read(1)?,
            disk: read(2)?,
            kanji_driver: read(3)?,
            music: read(4)?,
            kanji_font: read(5)?,
            firmware: read(6)?,
        })
    }
    /// Validate callers which construct in-memory images directly. Device
    /// address decoders can then rely on their fixed hardware window sizes.
    pub fn validate(&self) -> Result<(), BiosError> {
        let images = [
            &self.bios,
            &self.extension,
            &self.disk,
            &self.kanji_driver,
            &self.music,
            &self.kanji_font,
            &self.firmware,
        ];
        for (image, (filename, expected)) in images.into_iter().zip(Self::FILES) {
            if image.len() != expected {
                return Err(BiosError::Size {
                    path: PathBuf::from(filename),
                    expected,
                    actual: image.len(),
                });
            }
        }
        Ok(())
    }
    /// All-open-bus ROMs for bus unit tests; never used by the production loader.
    #[cfg(test)]
    pub(crate) fn test_images() -> Self {
        Self {
            bios: vec![255; 32768],
            extension: vec![255; 16384],
            disk: vec![255; 16384],
            kanji_driver: vec![255; 32768],
            music: vec![255; 16384],
            kanji_font: vec![255; 262144],
            firmware: vec![255; 1048576],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn malformed_images_are_errors_before_devices_can_index_them() {
        for index in 0..7 {
            let mut images = BiosImages::test_images();
            let all = [
                &mut images.bios,
                &mut images.extension,
                &mut images.disk,
                &mut images.kanji_driver,
                &mut images.music,
                &mut images.kanji_font,
                &mut images.firmware,
            ];
            all.into_iter().nth(index).unwrap().pop();
            match images.validate() {
                Err(BiosError::Size {
                    expected,
                    actual,
                    path,
                }) => {
                    assert_eq!(actual + 1, expected);
                    assert_eq!(path, PathBuf::from(BiosImages::FILES[index].0));
                }
                _ => panic!("malformed ROM was accepted"),
            }
        }
    }
}
