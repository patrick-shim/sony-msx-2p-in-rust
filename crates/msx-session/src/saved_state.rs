//! Host manifest around the filesystem-free machine state. Resource paths are
//! read-only inputs; restoring never grants writes to these recorded paths.
use sony_msx::{
    diagnostics::digest::sha256,
    state::{
        MAX_STATE_BYTES, StateError,
        codec::{Reader, StateCodec, Writer},
    },
};
use std::{fs::File, io::Read, path::Path};
const MAGIC: &[u8; 12] = b"MSXSESSION\r\n";
const VERSION: u32 = 1;

#[derive(Default)]
pub(crate) struct SavedSession {
    pub bios_directory: String,
    pub cartridges: [Option<String>; 2],
    pub disk_source: Option<String>,
    pub disk_writable: bool,
    pub disk_queue: Vec<(String, bool)>,
    pub cassette: Option<String>,
    pub powered: bool,
    pub speed: u16,
    pub machine: Vec<u8>,
}
impl StateCodec for SavedSession {
    fn encode(&self, out: &mut Writer) -> Result<(), StateError> {
        self.bios_directory.encode(out)?;
        self.cartridges.encode(out)?;
        self.disk_source.encode(out)?;
        self.disk_writable.encode(out)?;
        self.disk_queue.encode(out)?;
        self.cassette.encode(out)?;
        self.powered.encode(out)?;
        self.speed.encode(out)?;
        self.machine.encode(out)
    }
    fn decode(&mut self, input: &mut Reader<'_>) -> Result<(), StateError> {
        self.bios_directory.decode(input)?;
        self.cartridges.decode(input)?;
        self.disk_source.decode(input)?;
        self.disk_writable.decode(input)?;
        self.disk_queue.decode(input)?;
        self.cassette.decode(input)?;
        self.powered.decode(input)?;
        self.speed.decode(input)?;
        self.machine.decode(input)?;
        if self.disk_queue.len() > 64 || !(10..=1600).contains(&self.speed) {
            return Err(StateError::Invalid("session settings"));
        }
        for path in std::iter::once(self.bios_directory.as_str())
            .chain(self.cartridges.iter().flatten().map(String::as_str))
            .chain(self.disk_source.iter().map(String::as_str))
            .chain(self.cassette.iter().map(String::as_str))
            .chain(self.disk_queue.iter().map(|(path, _)| path.as_str()))
        {
            if path.len() > 8192 || path.contains('\0') || !Path::new(path).is_absolute() {
                return Err(StateError::Invalid("session resource path"));
            }
        }
        Ok(())
    }
}
impl SavedSession {
    pub fn bytes(&self) -> Result<Vec<u8>, String> {
        let mut payload = Writer::new();
        self.encode(&mut payload).map_err(|e| e.to_string())?;
        let payload = payload.into_bytes();
        let mut out = Writer::new();
        out.raw(MAGIC).map_err(|e| e.to_string())?;
        VERSION.encode(&mut out).map_err(|e| e.to_string())?;
        out.raw(&sha256(&payload)).map_err(|e| e.to_string())?;
        out.raw(&payload).map_err(|e| e.to_string())?;
        Ok(out.into_bytes())
    }
    pub fn read(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| format!("Open state {}: {e}", path.display()))?;
        if file.metadata().map_err(|e| e.to_string())?.len() > MAX_STATE_BYTES as u64 {
            return Err("State file exceeds 64 MiB".into());
        }
        let mut bytes = Vec::new();
        file.take(MAX_STATE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        Self::parse(&bytes)
    }
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let decode = || -> Result<Self, StateError> {
            if bytes.len() > MAX_STATE_BYTES {
                return Err(StateError::Invalid("session size limit"));
            }
            let mut input = Reader::new(bytes);
            if input.raw(12)? != MAGIC {
                return Err(StateError::Invalid("not a whole-machine session state"));
            }
            let mut version = 0u32;
            version.decode(&mut input)?;
            if version != VERSION {
                return Err(StateError::Invalid("unsupported session state version"));
            }
            let hash = input.raw(32)?;
            let payload = input.raw(bytes.len() - 48)?;
            if hash != sha256(payload) {
                return Err(StateError::Invalid("session checksum mismatch"));
            }
            let mut input = Reader::new(payload);
            let mut state = Self::default();
            state.decode(&mut input)?;
            input.finish()?;
            Ok(state)
        };
        decode().map_err(|e| e.to_string())
    }
}
pub(crate) fn path_text(path: &Path) -> Result<String, String> {
    let text = path
        .to_str()
        .ok_or("State resource path is not valid Unicode")?;
    if text.len() > 8192 || text.contains('\0') {
        return Err("State resource path is too long or invalid".into());
    }
    Ok(text.to_owned())
}
