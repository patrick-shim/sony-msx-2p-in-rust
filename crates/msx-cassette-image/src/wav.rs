use super::{Builder, CLOCK_HZ, MAX_INPUT_BYTES, TapeError, TapeFormat, TapeImage};

fn word(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}
fn dword(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(
        bytes[offset..offset + 4]
            .try_into()
            .expect("checked WAV field"),
    )
}

pub(super) fn parse(bytes: &[u8]) -> Result<TapeImage, TapeError> {
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(TapeError::Limit("WAV input exceeds 64 MiB"));
    }
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(TapeError::Format("expected RIFF/WAVE"));
    }
    let limit = (dword(bytes, 4) as usize)
        .checked_add(8)
        .ok_or(TapeError::Format("RIFF length overflow"))?;
    if limit != bytes.len() {
        return Err(TapeError::Format("RIFF length does not match input"));
    }
    let mut position = 12;
    let mut format = None;
    let mut data = None;
    while position < limit {
        if limit - position < 8 {
            return Err(TapeError::Format("truncated chunk header"));
        }
        let size = dword(bytes, position + 4) as usize;
        let start = position + 8;
        let end = start
            .checked_add(size)
            .filter(|&end| end <= limit)
            .ok_or(TapeError::Format("truncated chunk"))?;
        match &bytes[position..position + 4] {
            b"fmt " if format.is_none() && size >= 16 => format = Some(&bytes[start..end]),
            b"fmt " => return Err(TapeError::Format("duplicate or short fmt chunk")),
            b"data" if data.is_none() => data = Some(&bytes[start..end]),
            b"data" => return Err(TapeError::Format("duplicate data chunk")),
            _ => {}
        }
        position = end
            .checked_add(size & 1)
            .filter(|&end| end <= limit)
            .ok_or(TapeError::Format("missing chunk padding"))?;
    }
    let format = format.ok_or(TapeError::Format("missing fmt chunk"))?;
    let data = data.ok_or(TapeError::Format("missing data chunk"))?;
    let channels = word(format, 2);
    let rate = dword(format, 4);
    let bits = word(format, 14);
    if word(format, 0) != 1
        || ![1, 2].contains(&channels)
        || ![8, 16].contains(&bits)
        || !(8000..=192000).contains(&rate)
    {
        return Err(TapeError::Format(
            "expected 8/16-bit mono/stereo integer PCM at 8..192 kHz",
        ));
    }
    let alignment = channels * (bits / 8);
    if word(format, 12) != alignment
        || dword(format, 8) != rate * u32::from(alignment)
        || !data.len().is_multiple_of(usize::from(alignment))
    {
        return Err(TapeError::Format(
            "inconsistent PCM block alignment, byte rate or data length",
        ));
    }
    let mut builder = Builder::new();
    let mut high = true;
    for (index, frame) in data.chunks_exact(usize::from(alignment)).enumerate() {
        let mut total = 0_i32;
        for channel in 0..usize::from(channels) {
            total += if bits == 8 {
                (i32::from(frame[channel]) - 128) << 8
            } else {
                i32::from(i16::from_le_bytes([
                    frame[channel * 2],
                    frame[channel * 2 + 1],
                ]))
            };
        }
        let value = total / i32::from(channels);
        // Schmitt trigger avoids chatter around zero without introducing a
        // loader-specific timing assumption. Stereo is averaged, never guessed.
        if value >= 1024 {
            high = true;
        } else if value <= -1024 {
            high = false;
        }
        let end = ((index as u64 + 1) * CLOCK_HZ).div_ceil(u64::from(rate));
        builder.push_to(high, end)?;
    }
    if builder.end == 0 {
        return Err(TapeError::Format("empty PCM data"));
    }
    Ok(builder.finish(TapeFormat::Wav))
}

pub(super) fn encode(image: &TapeImage, rate: u32) -> Result<Vec<u8>, TapeError> {
    if !(8000..=192000).contains(&rate) {
        return Err(TapeError::Format("WAV sample rate outside 8..192 kHz"));
    }
    let samples =
        (u128::from(image.duration_cycles()) * u128::from(rate)).div_ceil(u128::from(CLOCK_HZ));
    if samples > ((MAX_INPUT_BYTES - 44) / 2) as u128 {
        return Err(TapeError::Limit("encoded WAV exceeds 64 MiB"));
    }
    let size = samples as u32 * 2;
    let mut bytes = Vec::with_capacity(size as usize + 44);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + size).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16_u32.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&rate.to_le_bytes());
    bytes.extend_from_slice(&(rate * 2).to_le_bytes());
    bytes.extend_from_slice(&2_u16.to_le_bytes());
    bytes.extend_from_slice(&16_u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&size.to_le_bytes());
    let mut span = 0;
    for index in 0..samples as u64 {
        let cycle = index * CLOCK_HZ / u64::from(rate);
        while span < image.spans.len() && image.spans[span].end_cycle <= cycle {
            span += 1;
        }
        let value: i16 = if image.spans.get(span).is_none_or(|span| span.high) {
            24000
        } else {
            -24000
        };
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    Ok(bytes)
}
