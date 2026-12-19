use super::{Builder, CLOCK_HZ, MAX_INPUT_BYTES, TapeError, TapeFormat, TapeImage};

pub const CAS_MARKER: [u8; 8] = [0x1f, 0xa6, 0xde, 0xba, 0xcc, 0x13, 0x7d, 0x74];
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Baud {
    B1200,
    B2400,
}
impl Baud {
    fn high_frequency(self) -> u64 {
        match self {
            Self::B1200 => 2400,
            Self::B2400 => 4800,
        }
    }
}

pub(super) fn parse(bytes: &[u8], baud: Baud) -> Result<TapeImage, TapeError> {
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(TapeError::Limit("CAS input exceeds 64 MiB"));
    }
    if !bytes.starts_with(&CAS_MARKER) {
        return Err(TapeError::Format("CAS marker is missing"));
    }
    let mut builder = Builder::new();
    let frequency = baud.high_frequency();
    // Integer ticks of one half high-frequency cycle. Carry the fractional
    // clock across bits, bytes and leaders rather than rounding every edge.
    let mut ticks = 0_u64;
    let mut block_start = CAS_MARKER.len();
    loop {
        let next = bytes[block_start..]
            .windows(8)
            .position(|part| part == CAS_MARKER)
            .map(|offset| offset + block_start);
        let end = next.unwrap_or(bytes.len());
        let block = &bytes[block_start..end];
        if block.is_empty() {
            return Err(TapeError::Format("empty CAS block"));
        }
        let header = block.len() >= 16
            && [0xd0, 0xd3, 0xea].contains(&block[0])
            && block[..10].iter().all(|&value| value == block[0]);
        // The long leader precedes a named file header; subsequent data uses
        // a short leader. Extra silence is physical input, not loader skipping.
        ticks += if header { frequency * 4 } else { frequency * 2 };
        builder.push_to(true, ticks * CLOCK_HZ / (frequency * 2))?;
        for _ in 0..if header { 16000 } else { 4000 } {
            pulse(&mut builder, &mut ticks, frequency, true)?;
        }
        for &byte in block {
            bit(&mut builder, &mut ticks, frequency, false)?;
            for shift in 0..8 {
                bit(
                    &mut builder,
                    &mut ticks,
                    frequency,
                    byte & (1 << shift) != 0,
                )?;
            }
            bit(&mut builder, &mut ticks, frequency, true)?;
            bit(&mut builder, &mut ticks, frequency, true)?;
        }
        if let Some(next) = next {
            block_start = next + CAS_MARKER.len();
        } else {
            break;
        }
    }
    builder.push_to(true, builder.end.saturating_add(CLOCK_HZ))?;
    Ok(builder.finish(TapeFormat::Cas))
}

fn pulse(
    builder: &mut Builder,
    ticks: &mut u64,
    frequency: u64,
    short: bool,
) -> Result<(), TapeError> {
    let duration = if short { 1 } else { 2 };
    *ticks += duration;
    builder.push_to(false, *ticks * CLOCK_HZ / (frequency * 2))?;
    *ticks += duration;
    builder.push_to(true, *ticks * CLOCK_HZ / (frequency * 2))
}
fn bit(
    builder: &mut Builder,
    ticks: &mut u64,
    frequency: u64,
    high: bool,
) -> Result<(), TapeError> {
    pulse(builder, ticks, frequency, high)?;
    if high {
        pulse(builder, ticks, frequency, true)?;
    }
    Ok(())
}
