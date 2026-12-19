//! Portable mono signed-16-bit PCM WAV output. No audio driver or host clock.
use std::io::{self, Write};

pub fn write_wav(output: &mut impl Write, sample_rate: u32, samples: &[i16]) -> io::Result<()> {
    if !(8_000..=192_000).contains(&sample_rate) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "WAV sample rate must be 8000..192000 Hz",
        ));
    }
    let data_size = samples
        .len()
        .checked_mul(2)
        .and_then(|size| u32::try_from(size).ok())
        .filter(|size| size.checked_add(36).is_some())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "PCM data exceeds RIFF WAV length",
            )
        })?;
    let mut header = [0u8; 44];
    header[..4].copy_from_slice(b"RIFF");
    header[4..8].copy_from_slice(&(data_size + 36).to_le_bytes());
    header[8..16].copy_from_slice(b"WAVEfmt ");
    header[16..20].copy_from_slice(&16u32.to_le_bytes());
    header[20..22].copy_from_slice(&1u16.to_le_bytes());
    header[22..24].copy_from_slice(&1u16.to_le_bytes());
    header[24..28].copy_from_slice(&sample_rate.to_le_bytes());
    header[28..32].copy_from_slice(&(sample_rate * 2).to_le_bytes());
    header[32..34].copy_from_slice(&2u16.to_le_bytes());
    header[34..36].copy_from_slice(&16u16.to_le_bytes());
    header[36..40].copy_from_slice(b"data");
    header[40..44].copy_from_slice(&data_size.to_le_bytes());
    output.write_all(&header)?;
    let mut bytes = [0u8; 4096];
    for chunk in samples.chunks(bytes.len() / 2) {
        for (sample, destination) in chunk.iter().zip(bytes.as_chunks_mut::<2>().0.iter_mut()) {
            *destination = sample.to_le_bytes();
        }
        output.write_all(&bytes[..chunk.len() * 2])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mono_pcm_header_and_signed_little_endian_samples_match_riff_contract() {
        let mut bytes = Vec::new();
        write_wav(&mut bytes, 48_000, &[i16::MIN, -1, 0, 1, i16::MAX]).unwrap();
        assert_eq!(bytes.len(), 54);
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(&bytes[8..16], b"WAVEfmt ");
        assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 46);
        assert_eq!(&bytes[20..24], &[1, 0, 1, 0]);
        assert_eq!(
            u32::from_le_bytes(bytes[24..28].try_into().unwrap()),
            48_000
        );
        assert_eq!(&bytes[32..36], &[2, 0, 16, 0]);
        assert_eq!(&bytes[36..40], b"data");
        assert_eq!(&bytes[44..], &[0, 128, 255, 255, 0, 0, 1, 0, 255, 127]);
    }
    #[test]
    fn write_errors_and_invalid_sample_rates_are_reported() {
        struct Fail;
        impl Write for Fail {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::Error::other("failed output"))
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        assert!(write_wav(&mut Fail, 48_000, &[1]).is_err());
        let mut bytes = Vec::new();
        assert!(write_wav(&mut bytes, 0, &[]).is_err());
        assert!(bytes.is_empty());
    }
}
