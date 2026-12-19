//! Bounded, filesystem-free cassette images. CAS bytes become the actual MSX
//! FSK signal; PCM WAV input keeps its waveform timing for the guest BIOS to
//! decode. No BIOS calls, memory writes, or host-clock shortcuts are involved.
//!
//! Physical framing: MSX Technical Data Book §2.2.4 (1200 Hz zero, two 2400 Hz
//! cycles for one, start bit, eight LSB-first data bits, two stop bits):
//! https://download.file-hunter.com/Manuals/msx_technical_data_book.pdf
#![forbid(unsafe_code)]

mod cas;
mod wav;

pub use cas::{Baud, CAS_MARKER};
use std::fmt;

pub const CLOCK_HZ: u64 = 3_579_545;
pub const MAX_INPUT_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_SPANS: usize = 8 * 1024 * 1024;
pub const MAX_DURATION_CYCLES: u64 = CLOCK_HZ * 2 * 60 * 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TapeFormat {
    Levels,
    Cas,
    Wav,
}

/// Exclusive end position in emulated CPU T-states. Images own their spans;
/// callers receive only immutable slices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SignalSpan {
    pub end_cycle: u64,
    pub high: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TapeImage {
    spans: Box<[SignalSpan]>,
    format: TapeFormat,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TapeError {
    Limit(&'static str),
    Format(&'static str),
}
impl fmt::Display for TapeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Limit(message) => write!(f, "cassette limit: {message}"),
            Self::Format(message) => write!(f, "invalid cassette image: {message}"),
        }
    }
}
impl std::error::Error for TapeError {}

impl TapeImage {
    pub fn from_cas(bytes: &[u8], baud: Baud) -> Result<Self, TapeError> {
        cas::parse(bytes, baud)
    }
    /// Decode bounded RIFF/WAVE integer PCM (8/16-bit, mono/stereo). Unknown
    /// chunks are skipped with RIFF padding; compressed/float WAV is rejected.
    pub fn from_wav(bytes: &[u8]) -> Result<Self, TapeError> {
        wav::parse(bytes)
    }
    /// Timed digital input fixtures and externally decoded signal sources.
    /// Each pair is (level, duration in CPU T-states); zero durations fail.
    pub fn from_levels(levels: impl IntoIterator<Item = (bool, u64)>) -> Result<Self, TapeError> {
        let mut spans = Vec::new();
        let mut end = 0_u64;
        for (high, duration) in levels {
            if duration == 0 {
                return Err(TapeError::Format("zero-length level"));
            }
            end = end
                .checked_add(duration)
                .ok_or(TapeError::Limit("duration overflow"))?;
            if end > MAX_DURATION_CYCLES || spans.len() == MAX_SPANS {
                return Err(TapeError::Limit(
                    "signal exceeds two hours or span capacity",
                ));
            }
            spans.push(SignalSpan {
                end_cycle: end,
                high,
            });
        }
        Ok(Self {
            spans: spans.into_boxed_slice(),
            format: TapeFormat::Levels,
        })
    }
    pub fn format(&self) -> TapeFormat {
        self.format
    }
    pub fn spans(&self) -> &[SignalSpan] {
        &self.spans
    }
    pub fn duration_cycles(&self) -> u64 {
        self.spans.last().map_or(0, |span| span.end_cycle)
    }
    pub fn span_index(&self, cycle: u64) -> usize {
        self.spans.partition_point(|span| span.end_cycle <= cycle)
    }
    pub fn level_at(&self, cycle: u64) -> bool {
        self.spans
            .get(self.span_index(cycle))
            .is_none_or(|span| span.high)
    }
    /// Export the real signal as signed 16-bit mono PCM, not decoded bytes.
    pub fn to_wav(&self, sample_rate: u32) -> Result<Vec<u8>, TapeError> {
        wav::encode(self, sample_rate)
    }
    /// Versioned lossless signal state, including its source format. This is
    /// separate from WAV resampling and does not round or merge any spans.
    pub fn state_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(13 + self.spans.len() * 9);
        bytes.extend_from_slice(b"MSXTAPE1");
        bytes.push(match self.format {
            TapeFormat::Levels => 0,
            TapeFormat::Cas => 1,
            TapeFormat::Wav => 2,
        });
        bytes.extend_from_slice(&(self.spans.len() as u32).to_le_bytes());
        for span in &self.spans {
            bytes.extend_from_slice(&span.end_cycle.to_le_bytes());
            bytes.push(u8::from(span.high));
        }
        bytes
    }
    pub fn from_state_bytes(bytes: &[u8]) -> Result<Self, TapeError> {
        if bytes.len() < 13 || &bytes[..8] != b"MSXTAPE1" {
            return Err(TapeError::Format("invalid signal-state header"));
        }
        let format = match bytes[8] {
            0 => TapeFormat::Levels,
            1 => TapeFormat::Cas,
            2 => TapeFormat::Wav,
            _ => return Err(TapeError::Format("invalid signal-state format")),
        };
        let count =
            u32::from_le_bytes(bytes[9..13].try_into().expect("checked state header")) as usize;
        if count > MAX_SPANS || bytes.len() != 13 + count * 9 {
            return Err(TapeError::Limit("signal-state span count or length"));
        }
        let mut previous = 0;
        let mut spans = Vec::with_capacity(count);
        for span in bytes[13..].as_chunks::<9>().0 {
            let end_cycle = u64::from_le_bytes(span[..8].try_into().expect("fixed state span"));
            if end_cycle <= previous || end_cycle > MAX_DURATION_CYCLES || span[8] > 1 {
                return Err(TapeError::Format("invalid signal-state span"));
            }
            spans.push(SignalSpan {
                end_cycle,
                high: span[8] != 0,
            });
            previous = end_cycle;
        }
        Ok(Self {
            spans: spans.into_boxed_slice(),
            format,
        })
    }
}

struct Builder {
    spans: Vec<SignalSpan>,
    end: u64,
}
impl Builder {
    fn new() -> Self {
        Self {
            spans: Vec::new(),
            end: 0,
        }
    }
    fn push_to(&mut self, high: bool, end: u64) -> Result<(), TapeError> {
        if end <= self.end {
            return Ok(());
        }
        if end > MAX_DURATION_CYCLES {
            return Err(TapeError::Limit("signal exceeds two hours"));
        }
        if let Some(last) = self.spans.last_mut().filter(|last| last.high == high) {
            last.end_cycle = end;
        } else {
            if self.spans.len() == MAX_SPANS {
                return Err(TapeError::Limit("too many signal transitions"));
            }
            self.spans.push(SignalSpan {
                high,
                end_cycle: end,
            });
        }
        self.end = end;
        Ok(())
    }
    fn finish(self, format: TapeFormat) -> TapeImage {
        TapeImage {
            spans: self.spans.into_boxed_slice(),
            format,
        }
    }
}
