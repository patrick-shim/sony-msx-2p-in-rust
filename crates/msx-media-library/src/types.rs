use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub type Result<T> = std::result::Result<T, LibraryError>;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Hash)]
pub enum MediaKind {
    Rom,
    Disk,
}

impl fmt::Display for MediaKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Rom => "ROM",
            Self::Disk => "DSK",
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Hash)]
pub enum MachineGeneration {
    Msx,
    Msx2,
    Msx2Plus,
}

impl fmt::Display for MachineGeneration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Msx => "MSX",
            Self::Msx2 => "MSX2",
            Self::Msx2Plus => "MSX2+",
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ErrorKind {
    Cancelled,
    InvalidSource,
    Network,
    LimitExceeded,
    InvalidArchive,
    InvalidMedia,
    Io,
    AlreadyExists,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LibraryError {
    pub kind: ErrorKind,
    pub message: String,
}

impl LibraryError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    pub fn io(context: &str, error: std::io::Error) -> Self {
        let kind = if error.kind() == std::io::ErrorKind::AlreadyExists {
            ErrorKind::AlreadyExists
        } else {
            ErrorKind::Io
        };
        Self::new(kind, format!("{context}: {error}"))
    }

    pub fn is_cancelled(&self) -> bool {
        self.kind == ErrorKind::Cancelled
    }
}

impl fmt::Display for LibraryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for LibraryError {}

/// Cancellation is cooperative. Network reads also have a finite timeout.
#[derive(Clone, Debug, Default)]
pub struct CancellationToken(Arc<AtomicBool>);

impl CancellationToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }

    pub fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            Err(LibraryError::new(
                ErrorKind::Cancelled,
                "Media-library operation cancelled",
            ))
        } else {
            Ok(())
        }
    }
}
