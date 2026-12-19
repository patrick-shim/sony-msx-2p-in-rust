//! Versioned whole-machine state. The codec has no filesystem access.
#[doc(hidden)]
pub mod codec;
pub const MAX_STATE_BYTES: usize = 64 * 1024 * 1024;
pub const STATE_VERSION: u32 = 1;
const MAGIC: &[u8; 12] = b"MSX-STATE\r\n\x1a";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateError {
    Invalid(&'static str),
    Mismatch(&'static str),
}
impl std::fmt::Display for StateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(reason) => write!(f, "Invalid save state: {reason}"),
            Self::Mismatch(reason) => write!(f, "Save state resource mismatch: {reason}"),
        }
    }
}
impl std::error::Error for StateError {}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImageIdentity {
    pub bytes: usize,
    pub sha256: [u8; 32],
}
impl ImageIdentity {
    pub fn of(bytes: &[u8]) -> Self {
        Self {
            bytes: bytes.len(),
            sha256: crate::diagnostics::digest::sha256(bytes),
        }
    }
    fn validate_state(&mut self) -> Result<(), StateError> {
        if self.bytes > MAX_STATE_BYTES {
            return Err(StateError::Invalid("resource size"));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CartridgeIdentity {
    pub mapper: String,
    pub image: ImageIdentity,
}
impl CartridgeIdentity {
    fn validate_state(&mut self) -> Result<(), StateError> {
        Ok(())
    }
}
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StateMetadata {
    pub ram_bytes: usize,
    /// BIOS, extension, disk ROM, Kanji driver, MSX-MUSIC, Kanji font, firmware.
    pub firmware: [ImageIdentity; 7],
    pub cartridges: [Option<CartridgeIdentity>; 2],
    /// Exact embedded disk state, including non-sector track metadata.
    pub disk: Option<ImageIdentity>,
}
impl StateMetadata {
    fn validate_state(&mut self) -> Result<(), StateError> {
        if ![65536, 131072, 262144, 524288].contains(&self.ram_bytes) {
            return Err(StateError::Invalid("RAM configuration"));
        }
        Ok(())
    }
}
use codec::state_fields;
state_fields!(ImageIdentity { bytes, sha256 });
state_fields!(CartridgeIdentity { mapper, image });
state_fields!(StateMetadata {
    ram_bytes,
    firmware,
    cartridges,
    disk
});

pub(crate) fn pack(payload: &[u8]) -> Result<Vec<u8>, StateError> {
    use codec::{StateCodec, Writer};
    let mut out = Writer::new();
    out.raw(MAGIC)?;
    STATE_VERSION.encode(&mut out)?;
    (payload.len() as u64).encode(&mut out)?;
    out.raw(&crate::diagnostics::digest::sha256(payload))?;
    out.raw(payload)?;
    Ok(out.bytes)
}
pub(crate) fn unpack(bytes: &[u8]) -> Result<&[u8], StateError> {
    use codec::{Reader, StateCodec};
    if bytes.len() > MAX_STATE_BYTES {
        return Err(StateError::Invalid("state exceeds size limit"));
    }
    let mut input = Reader::new(bytes);
    if input.raw(MAGIC.len())? != MAGIC {
        return Err(StateError::Invalid("unrecognized state format"));
    }
    let mut version = 0u32;
    version.decode(&mut input)?;
    if version != STATE_VERSION {
        return Err(StateError::Invalid("unsupported state version"));
    }
    let mut len = 0u64;
    len.decode(&mut input)?;
    let len = usize::try_from(len).map_err(|_| StateError::Invalid("payload length overflow"))?;
    let hash = input.raw(32)?;
    let payload = input.raw(len)?;
    if hash != crate::diagnostics::digest::sha256(payload) {
        return Err(StateError::Invalid("state checksum mismatch"));
    }
    input.finish()?;
    Ok(payload)
}
