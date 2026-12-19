//! Fixed-format nonvolatile bytes with explicit host commit transactions.
//! No emulator dependency, hardware reference, or caller dirty flag is retained.
use super::{PathBinding, WritePolicy, read_bounded};
use std::{
    io,
    path::{Path, PathBuf},
};

const MAX_BYTES: usize = 16 * 1024 * 1024;
const PAC_HEADER: &[u8; 16] = b"PAC2 BACKUP DATA";
const PAC_DATA_BYTES: usize = 8190;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PersistentFormat {
    Raw {
        length: usize,
        fill: u8,
    },
    /// Official PAC backup container. Legacy raw 8192-byte files are imported
    /// without rewriting; explicit commit emits the canonical 8206-byte file.
    FmPac,
}
impl PersistentFormat {
    fn validate(self) -> io::Result<()> {
        if let Self::Raw { length, .. } = self
            && !(1..=MAX_BYTES).contains(&length)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "persistent store length must be 1..16777216 bytes",
            ));
        }
        Ok(())
    }
    pub fn decoded_length(self) -> usize {
        match self {
            Self::Raw { length, .. } => length,
            Self::FmPac => PAC_DATA_BYTES,
        }
    }
    fn maximum_file_bytes(self) -> usize {
        match self {
            Self::Raw { length, .. } => length,
            Self::FmPac => PAC_HEADER.len() + PAC_DATA_BYTES,
        }
    }
    fn initial_bytes(self) -> Vec<u8> {
        let fill = match self {
            Self::Raw { fill, .. } => fill,
            Self::FmPac => 0,
        };
        vec![fill; self.decoded_length()]
    }
    fn decode(self, bytes: &[u8]) -> io::Result<Vec<u8>> {
        match self {
            Self::Raw { length, .. } if bytes.len() == length => Ok(bytes.to_vec()),
            Self::FmPac if bytes.len() == 8206 && bytes.starts_with(PAC_HEADER) => {
                Ok(bytes[16..].to_vec())
            }
            Self::FmPac if bytes.len() == 8192 => Ok(bytes[..PAC_DATA_BYTES].to_vec()),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "persistent file has an invalid size or format header",
            )),
        }
    }
    /// Encode a complete decoded store, also usable for a separate recovery
    /// file. Incorrect lengths fail without producing a partial container.
    pub fn encode(self, bytes: &[u8]) -> io::Result<Vec<u8>> {
        self.validate()?;
        if bytes.len() != self.decoded_length() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "persistent commit has the wrong decoded byte count",
            ));
        }
        let mut encoded = Vec::with_capacity(self.maximum_file_bytes());
        if self == Self::FmPac {
            encoded.extend_from_slice(PAC_HEADER);
        }
        encoded.extend_from_slice(bytes);
        Ok(encoded)
    }
}

pub struct PersistentFile {
    path: PathBuf,
    binding: PathBinding,
    writable: bool,
    format: PersistentFormat,
    baseline: Option<Vec<u8>>,
    policy: WritePolicy,
}
impl PersistentFile {
    pub fn open(
        path: &Path,
        length: usize,
        fill: u8,
        writable: bool,
        policy: &WritePolicy,
    ) -> io::Result<(Self, Vec<u8>)> {
        Self::open_with_format(
            path,
            PersistentFormat::Raw { length, fill },
            writable,
            policy,
        )
    }
    /// Missing files return an initialized store without creating directories
    /// or files. Existing malformed/unreadable files are errors, never blanks.
    /// Read-only imports may live outside the writable policy's allowed roots.
    pub fn open_with_format(
        path: &Path,
        format: PersistentFormat,
        writable: bool,
        policy: &WritePolicy,
    ) -> io::Result<(Self, Vec<u8>)> {
        format.validate()?;
        let path = if writable {
            policy.validate(path)?
        } else if path.is_absolute() {
            path.to_owned()
        } else {
            policy.workspace.join(path)
        };
        let binding = PathBinding::new(&path)?;
        let baseline = match read_bounded(binding.target(), format.maximum_file_bytes() + 1) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        binding.verify(&path)?;
        let bytes = match &baseline {
            Some(bytes) => format.decode(bytes)?,
            None => format.initial_bytes(),
        };
        Ok((
            Self {
                path,
                binding,
                writable,
                format,
                baseline,
                policy: policy.clone(),
            },
            bytes,
        ))
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn writable(&self) -> bool {
        self.writable
    }
    pub fn existed(&self) -> bool {
        self.baseline.is_some()
    }
    pub fn format(&self) -> PersistentFormat {
        self.format
    }
    pub fn encode(&self, bytes: &[u8]) -> io::Result<Vec<u8>> {
        self.format.encode(bytes)
    }
    /// Explicit optimistic commit. Caller-owned dirty state must be cleared
    /// only after success. Failed saves retain the old baseline for safe retry.
    pub fn commit(&mut self, bytes: &[u8]) -> io::Result<bool> {
        if !self.writable {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "persistent file is read-only",
            ));
        }
        let target = self.binding.verify(&self.path)?;
        let encoded = self.format.encode(bytes)?;
        match &self.baseline {
            Some(expected) if *expected == encoded => {
                self.policy.validate(target)?;
                if read_bounded(target, expected.len() + 1)? != *expected {
                    return Err(io::Error::other(
                        "persistent file changed outside this session; commit refused",
                    ));
                }
                return Ok(false);
            }
            Some(expected) => self
                .policy
                .replace_if_unchanged(target, expected, &encoded)?,
            None => self.policy.create_atomic_bytes(target, &encoded)?,
        }
        self.baseline = Some(encoded);
        Ok(true)
    }
}
