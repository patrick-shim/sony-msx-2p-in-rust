//! IBM System34 decoded-byte layout, based on WD279x TypeIII formatting rules.
//! https://map.grauw.nl/resources/disk/westerndigital_wd279x02.pdf
//! https://map.grauw.nl/articles/low-level-disk/

use crate::{DiskImage, ImageError, SectorMetadata};

pub const MFM_TRACK_BYTES: usize = 6250;
/// First FE address-mark byte in the canonical System34 track.
pub const MFM_FIRST_ID_MARK: usize = 161;
/// Distance between canonical FE marks (includes the 84-byte intersector gap).
pub const MFM_SECTOR_RECORD_BYTES: usize = 658;
/// Bounded expansion permits a full revolution's F7 tokens to emit two bytes.
pub const MAX_TRACK_STREAM_BYTES: usize = MFM_TRACK_BYTES * 2;

pub fn crc16_update(mut crc: u16, byte: u8) -> u16 {
    crc ^= u16::from(byte) << 8;
    for _ in 0..8 {
        crc = if crc & 0x8000 != 0 {
            crc.wrapping_shl(1) ^ 0x1021
        } else {
            crc.wrapping_shl(1)
        };
    }
    crc
}
pub fn crc16_ccitt(bytes: &[u8]) -> u16 {
    bytes
        .iter()
        .fold(0xffff, |crc, &byte| crc16_update(crc, byte))
}

fn repeated(output: &mut Vec<u8>, byte: u8, count: usize) {
    output.resize(output.len() + count, byte);
}

pub(crate) fn encode(image: &DiskImage, track: u8, side: u8) -> Result<Vec<u8>, ImageError> {
    let mut out = Vec::with_capacity(MFM_TRACK_BYTES);
    repeated(&mut out, 0x4e, 80);
    repeated(&mut out, 0, 12);
    out.extend_from_slice(&[0xc2, 0xc2, 0xc2, 0xfc]);
    repeated(&mut out, 0x4e, 50);
    for sector in 1..=image.geometry().sectors_per_track {
        repeated(&mut out, 0, 12);
        let id = [0xa1, 0xa1, 0xa1, 0xfe, track, side, sector, 2];
        out.extend_from_slice(&id);
        out.extend_from_slice(&crc16_ccitt(&id).to_be_bytes());
        repeated(&mut out, 0x4e, 22);
        repeated(&mut out, 0, 12);
        let metadata = image.sector_metadata(track, side, sector)?;
        let start = out.len();
        out.extend_from_slice(&[0xa1, 0xa1, 0xa1, if metadata.deleted { 0xf8 } else { 0xfb }]);
        out.extend_from_slice(image.read_sector(track, side, sector)?);
        let crc = crc16_ccitt(&out[start..]) ^ u16::from(metadata.bad_crc);
        out.extend_from_slice(&crc.to_be_bytes());
        repeated(&mut out, 0x4e, 84);
    }
    if out.len() > MFM_TRACK_BYTES {
        return Err(ImageError::TrackFormat(
            "sector records exceed one nominal revolution",
        ));
    }
    out.resize(MFM_TRACK_BYTES, 0x4e);
    Ok(out)
}

pub(crate) struct ParsedSector {
    pub number: u8,
    pub bytes: Vec<u8>,
    pub metadata: SectorMetadata,
}

pub(crate) fn parse(
    raw: &[u8],
    track: u8,
    side: u8,
    sector_count: u8,
) -> Result<Vec<ParsedSector>, ImageError> {
    if raw.len() > MAX_TRACK_STREAM_BYTES {
        return Err(ImageError::TrackTooLong {
            maximum: MAX_TRACK_STREAM_BYTES,
            actual: raw.len(),
        });
    }
    let mut sectors = Vec::with_capacity(usize::from(sector_count));
    let mut present = [false; 256];
    let mut position = 0usize;
    while position + 4 <= raw.len() {
        if raw[position..position + 4] != [0xa1, 0xa1, 0xa1, 0xfe] {
            position += 1;
            continue;
        }
        let id_end = position
            .checked_add(10)
            .filter(|&end| end <= raw.len())
            .ok_or(ImageError::TrackFormat("truncated ID field"))?;
        let id = &raw[position + 4..position + 8];
        if id[0] != track || id[1] != side {
            return Err(ImageError::TrackFormat(
                "ID cylinder/head differs from the physical track",
            ));
        }
        if id[2] == 0 || id[2] > sector_count {
            return Err(ImageError::TrackFormat(
                "ID sector number is outside image geometry",
            ));
        }
        if id[3] != 2 {
            return Err(ImageError::TrackFormat(
                "raw MSX images support only N=2 (512-byte) records",
            ));
        }
        if present[usize::from(id[2])] {
            return Err(ImageError::TrackFormat("duplicate sector ID"));
        }
        if crc16_ccitt(&raw[position..id_end]) != 0 {
            return Err(ImageError::TrackFormat(
                "bad ID CRC cannot be represented in a raw sector image",
            ));
        }
        let number = id[2];
        let mut data = id_end;
        let limit = (id_end + 64).min(raw.len());
        while data + 4 <= limit
            && !(raw[data..data + 3] == [0xa1, 0xa1, 0xa1] && matches!(raw[data + 3], 0xf8 | 0xfb))
        {
            if raw[data..data + 4] == [0xa1, 0xa1, 0xa1, 0xfe] {
                return Err(ImageError::TrackFormat(
                    "ID field has no following data mark",
                ));
            }
            data += 1;
        }
        if data + 4 > limit {
            return Err(ImageError::TrackFormat("ID field has no nearby data mark"));
        }
        let end = data
            .checked_add(4 + 512 + 2)
            .filter(|&end| end <= raw.len())
            .ok_or(ImageError::TrackFormat("truncated data field"))?;
        let metadata = SectorMetadata {
            deleted: raw[data + 3] == 0xf8,
            bad_crc: crc16_ccitt(&raw[data..end]) != 0,
        };
        sectors.push(ParsedSector {
            number,
            bytes: raw[data + 4..end - 2].to_vec(),
            metadata,
        });
        present[usize::from(number)] = true;
        position = end;
    }
    if sectors.len() != usize::from(sector_count) {
        return Err(ImageError::TrackFormat(
            "a raw track must contain every sector exactly once",
        ));
    }
    Ok(sectors)
}

/// Expand WD279x MFM formatting tokens. F5 emits A1 and presets the CRC to
/// the three-sync-byte remainder; F6 emits C2; F7 emits the current CRC pair.
/// Values F5..F7 cannot be escaped as data through WriteTrack on this silicon.
pub fn expand_write_track_tokens(tokens: &[u8]) -> Result<Vec<u8>, ImageError> {
    if tokens.len() > MFM_TRACK_BYTES {
        return Err(ImageError::TrackTooLong {
            maximum: MFM_TRACK_BYTES,
            actual: tokens.len(),
        });
    }
    let mut out = Vec::with_capacity(tokens.len());
    let mut crc = 0xffff;
    let mut active = false;
    for &token in tokens {
        match token {
            0xf5 => {
                out.push(0xa1);
                crc = crc16_ccitt(&[0xa1, 0xa1, 0xa1]);
                active = true;
            }
            0xf6 => {
                out.push(0xc2);
                if active {
                    crc = crc16_update(crc, 0xc2);
                }
            }
            0xf7 => {
                if !active {
                    return Err(ImageError::TrackFormat(
                        "F7 CRC token has no preceding F5 sync",
                    ));
                }
                out.extend_from_slice(&crc.to_be_bytes());
                active = false;
            }
            byte => {
                out.push(byte);
                if active {
                    crc = crc16_update(crc, byte);
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(track: u8, side: u8) -> Vec<u8> {
        let mut output = vec![0x4e; 80];
        repeated(&mut output, 0, 12);
        output.extend([0xf6, 0xf6, 0xf6, 0xfc]);
        repeated(&mut output, 0x4e, 50);
        for sector in 1..=9 {
            repeated(&mut output, 0, 12);
            output.extend([0xf5, 0xf5, 0xf5, 0xfe, track, side, sector, 2, 0xf7]);
            repeated(&mut output, 0x4e, 22);
            repeated(&mut output, 0, 12);
            output.extend([0xf5, 0xf5, 0xf5, if sector == 3 { 0xf8 } else { 0xfb }]);
            repeated(&mut output, 0xe5, 512);
            output.push(0xf7);
            repeated(&mut output, 0x4e, 84);
        }
        output.resize(MFM_TRACK_BYTES, 0x4e);
        output
    }

    #[test]
    fn ccitt_known_vector_and_three_a1_preset_match_independent_constants() {
        assert_eq!(crc16_ccitt(b"123456789"), 0x29b1);
        assert_eq!(crc16_ccitt(&[0xa1, 0xa1, 0xa1]), 0xcdb4);
        assert_eq!(crc16_ccitt(&[0xa1, 0xa1, 0xa1, 0xfe, 0, 0, 1, 2]), 0xca6f);
    }

    #[test]
    fn all_track_roundtrips_preserve_every_sector_and_crc_metadata() {
        let mut original = DiskImage::formatted_720k();
        original
            .write_sector_with_metadata(
                79,
                1,
                9,
                &[0xa5; 512],
                SectorMetadata {
                    deleted: true,
                    bad_crc: true,
                },
            )
            .unwrap();
        let mut other = DiskImage::from_bytes(vec![0; 737280]).unwrap();
        for track in 0..80 {
            for side in 0..2 {
                let raw = original.read_track(track, side).unwrap();
                assert_eq!(raw.len(), 6250);
                assert_eq!(&raw[92..96], &[0xc2, 0xc2, 0xc2, 0xfc]);
                for sector in 0..9 {
                    assert_eq!(
                        raw[MFM_FIRST_ID_MARK + sector * MFM_SECTOR_RECORD_BYTES],
                        0xfe
                    );
                }
                other.write_track(track, side, &raw).unwrap();
            }
        }
        assert_eq!(other.bytes(), original.bytes());
        assert_eq!(
            other.sector_metadata(79, 1, 9).unwrap(),
            SectorMetadata {
                deleted: true,
                bad_crc: true
            }
        );
    }

    #[test]
    fn write_track_special_tokens_create_real_crc_and_deleted_data_marks() {
        let mut image = DiskImage::formatted_720k();
        let stream = tokens(7, 1);
        let raw = expand_write_track_tokens(&stream).unwrap();
        assert_eq!(raw.len(), 6250 + 18);
        image.write_track_tokens(7, 1, &stream).unwrap();
        for sector in 1..=9 {
            assert_eq!(image.read_sector(7, 1, sector).unwrap(), &[0xe5; 512]);
        }
        assert_eq!(
            image.sector_metadata(7, 1, 3).unwrap(),
            SectorMetadata {
                deleted: true,
                bad_crc: false
            }
        );
        assert_eq!(
            image.sector_metadata(7, 1, 4).unwrap(),
            SectorMetadata::default()
        );
    }

    #[test]
    fn malformed_tracks_fail_atomically_including_late_record_errors() {
        let mut image = DiskImage::formatted_720k();
        image.mark_clean();
        let original = image.clone();
        let good = image.read_track(0, 0).unwrap();
        for length in [0, 1, good.len() / 2] {
            assert!(image.write_track(0, 0, &good[..length]).is_err());
            assert_eq!(image, original);
        }
        let mut wrong = good.clone();
        let last = wrong
            .windows(4)
            .rposition(|bytes| bytes == [0xa1, 0xa1, 0xa1, 0xfe])
            .unwrap();
        for (offset, value) in [(4, 1), (5, 1), (6, 10), (7, 3)] {
            wrong.clone_from(&good);
            wrong[last + offset] = value;
            assert!(image.write_track(0, 0, &wrong).is_err());
            assert_eq!(image, original);
        }
        wrong.clone_from(&good);
        wrong[last + 8] ^= 1;
        assert!(image.write_track(0, 0, &wrong).is_err());
        assert_eq!(image, original);
        assert!(
            image
                .write_track(0, 0, &vec![0; MAX_TRACK_STREAM_BYTES + 1])
                .is_err()
        );
        assert!(
            image
                .write_track_tokens(0, 0, &vec![0; MFM_TRACK_BYTES + 1])
                .is_err()
        );
        assert!(expand_write_track_tokens(&[0xf7]).is_err());
        assert_eq!(image, original);
    }
}
