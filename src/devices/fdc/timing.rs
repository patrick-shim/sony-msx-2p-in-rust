//! Explicit convenience timing. Turbo shortens mechanical command waits only;
//! the native byte cadence, DRQ service deadlines, index signal and full-track
//! streams remain unchanged. It does not describe a physically faster spindle.

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum FddMode {
    #[default]
    Native,
    Turbo,
}

impl FddMode {
    pub(crate) fn mechanical_cycles(self, native: u64) -> u64 {
        match self {
            Self::Native => native,
            Self::Turbo => native.div_ceil(32),
        }
    }
}

impl std::fmt::Display for FddMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Native => "Native",
            Self::Turbo => "Turbo",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FddModeError {
    Busy,
}
impl std::fmt::Display for FddModeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Disk operation in progress. If paused, choose Resume; wait for the drive activity LED to stop, then change FDD mode again.")
    }
}
impl std::error::Error for FddModeError {}

mod state;
