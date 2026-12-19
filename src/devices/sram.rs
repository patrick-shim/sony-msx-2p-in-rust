//! Battery-backed bytes without filesystem access or device back references.
//! A successful host flush acknowledges a revision; emulated reset never erases
//! this store. Out-of-range bus accesses return FF or ignore the write.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SramError {
    pub expected: usize,
    pub actual: usize,
}
impl std::fmt::Display for SramError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "SRAM has {} bytes; expected {}",
            self.actual, self.expected
        )
    }
}
impl std::error::Error for SramError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SramSnapshot {
    pub len: usize,
    pub dirty: bool,
    pub version: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sram {
    bytes: Box<[u8]>,
    dirty: bool,
    version: u64,
}
impl Sram {
    pub fn new(size: usize, fill: u8) -> Self {
        Self {
            bytes: vec![fill; size].into_boxed_slice(),
            dirty: false,
            version: 0,
        }
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub fn len(&self) -> usize {
        self.bytes.len()
    }
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }
    pub fn read(&self, index: usize) -> u8 {
        self.bytes.get(index).copied().unwrap_or(0xff)
    }
    /// True only when an in-range byte actually changes.
    pub fn write(&mut self, index: usize, value: u8) -> bool {
        let Some(byte) = self.bytes.get_mut(index) else {
            return false;
        };
        if *byte == value {
            return false;
        }
        *byte = value;
        self.dirty = true;
        self.version = self.version.wrapping_add(1);
        true
    }
    pub fn dirty(&self) -> bool {
        self.dirty
    }
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }
    pub fn version(&self) -> u64 {
        self.version
    }
    pub fn mark_clean(&mut self) {
        self.dirty = false;
    }
    /// A flush of an older snapshot must not acknowledge newer changes.
    pub fn mark_clean_if_version(&mut self, version: u64) -> bool {
        if self.version != version {
            return false;
        }
        self.mark_clean();
        true
    }
    /// Atomically replace the complete persisted baseline. The caller owns the
    /// policy for replacing dirty state; invalid lengths cannot modify bytes.
    pub fn load_bytes(&mut self, bytes: &[u8]) -> Result<(), SramError> {
        if bytes.len() != self.bytes.len() {
            return Err(SramError {
                expected: self.bytes.len(),
                actual: bytes.len(),
            });
        }
        if bytes != self.bytes.as_ref() {
            self.bytes.copy_from_slice(bytes);
            self.version = self.version.wrapping_add(1);
        }
        self.dirty = false;
        Ok(())
    }
    pub fn snapshot(&self) -> SramSnapshot {
        SramSnapshot {
            len: self.bytes.len(),
            dirty: self.dirty,
            version: self.version,
        }
    }
}

mod state;
