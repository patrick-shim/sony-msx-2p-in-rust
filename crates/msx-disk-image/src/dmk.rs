//! DMK MFM decoded-track images, independently implemented from David Keil's
//! published format (16-byte header and 64 physical IDAM pointers per track):
//! https://www.vintagecomputer.net/fjkraan/comp/trs80-4p/dmkeilImages/trstech.htm
//! FM doubling, flux/weak cells and real-drive specification files are rejected.
use super::{ImageError, crc16_ccitt};

pub const MAX_DMK_TRACKS: u8 = 84;
pub const MAX_DMK_TRACK_BYTES: usize = 0x4000;

/// An actual physical ID, in rotational order. Equal CHRN values are allowed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SectorId {
    pub track: u8,
    pub side: u8,
    pub sector: u8,
    pub size_code: u8,
    pub id_crc_bad: bool,
    pub deleted: bool,
    pub data_crc_bad: bool,
    pub data_present: bool,
    /// Byte position of FE within the track stream (the IDAM table excluded).
    pub position: usize,
}
impl SectorId {
    pub fn byte_len(self) -> usize {
        128_usize
            .checked_shl(u32::from(self.size_code))
            .unwrap_or(0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PhysicalSector {
    pub id: SectorId,
    pub id_offset: usize,
    pub data_offset: Option<usize>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PhysicalTrack {
    pub start: usize,
    pub length: usize,
    pub sectors: Vec<PhysicalSector>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Dmk {
    pub tracks: u8,
    pub sides: u8,
    pub track_length: usize,
    pub write_protected: bool,
    pub physical: Vec<PhysicalTrack>,
}

pub(super) fn parse(bytes: &[u8]) -> Result<Dmk, ImageError> {
    if bytes.len() < 16 {
        return Err(ImageError::TrackFormat("DMK header is truncated"));
    }
    let tracks = bytes[1];
    let track_length = usize::from(u16::from_le_bytes([bytes[2], bytes[3]]));
    if ![0, 0xff].contains(&bytes[0])
        || !(1..=MAX_DMK_TRACKS).contains(&tracks)
        || !(256..=MAX_DMK_TRACK_BYTES).contains(&track_length)
        || bytes[4] & !0x10 != 0
        || bytes[5..16].iter().any(|&byte| byte != 0)
    {
        return Err(ImageError::TrackFormat(
            "unsupported DMK header, density, real-drive descriptor or geometry",
        ));
    }
    let sides = if bytes[4] & 0x10 != 0 { 1 } else { 2 };
    if bytes.len() != 16 + usize::from(tracks) * usize::from(sides) * track_length {
        return Err(ImageError::TrackFormat(
            "DMK file length does not match track geometry",
        ));
    }
    let mut physical = Vec::with_capacity(usize::from(tracks) * usize::from(sides));
    for track_index in 0..usize::from(tracks) * usize::from(sides) {
        let base = 16 + track_index * track_length;
        physical.push(parse_track(bytes, base, track_length)?);
    }
    Ok(Dmk {
        tracks,
        sides,
        track_length,
        write_protected: bytes[0] == 0xff,
        physical,
    })
}

pub(super) fn parse_track(
    bytes: &[u8],
    base: usize,
    length: usize,
) -> Result<PhysicalTrack, ImageError> {
    let end = base + length;
    let mut offsets = Vec::new();
    let mut terminated = false;
    for pointer in bytes[base..base + 128].as_chunks::<2>().0 {
        let value = u16::from_le_bytes(*pointer);
        if value == 0 {
            terminated = true;
            continue;
        }
        if terminated || value & 0xc000 != 0x8000 {
            return Err(ImageError::TrackFormat(
                "DMK IDAM pointers must be ordered MFM entries followed by zeros",
            ));
        }
        let offset = usize::from(value & 0x3fff);
        if offset < 128
            || offset + 7 > length
            || offsets.last().is_some_and(|previous| *previous >= offset)
        {
            return Err(ImageError::TrackFormat(
                "DMK IDAM pointer is out of range or unordered",
            ));
        }
        offsets.push(offset);
    }
    let mut sectors = Vec::with_capacity(offsets.len());
    for (index, &offset) in offsets.iter().enumerate() {
        let id_offset = base + offset;
        let next = offsets.get(index + 1).map_or(end, |offset| base + offset);
        if bytes[id_offset] != 0xfe || bytes[id_offset + 4] > 5 {
            return Err(ImageError::TrackFormat(
                "DMK IDAM does not identify a supported CHRN field",
            ));
        }
        let mut id_crc = vec![0xa1, 0xa1, 0xa1];
        id_crc.extend_from_slice(&bytes[id_offset..id_offset + 5]);
        let id_crc_bad = crc16_ccitt(&id_crc)
            != u16::from_be_bytes([bytes[id_offset + 5], bytes[id_offset + 6]]);
        let size_code = bytes[id_offset + 4];
        let size = 128_usize << size_code;
        let mut data_offset = None;
        let mut deleted = false;
        let mut data_crc_bad = false;
        let search_start = id_offset + 7;
        if search_start <= next {
            for (relative, mark) in bytes[search_start..next].windows(4).enumerate() {
                if mark[..3] == [0xa1, 0xa1, 0xa1] && [0xfb, 0xf8].contains(&mark[3]) {
                    let data = search_start + relative + 4;
                    if data + size + 2 <= next {
                        data_offset = Some(data);
                        deleted = mark[3] == 0xf8;
                        let crc_start = data - 4;
                        data_crc_bad = crc16_ccitt(&bytes[crc_start..data + size])
                            != u16::from_be_bytes([bytes[data + size], bytes[data + size + 1]]);
                    }
                    break;
                }
            }
        }
        sectors.push(PhysicalSector {
            id: SectorId {
                track: bytes[id_offset + 1],
                side: bytes[id_offset + 2],
                sector: bytes[id_offset + 3],
                size_code,
                id_crc_bad,
                deleted,
                data_crc_bad,
                data_present: data_offset.is_some(),
                position: offset - 128,
            },
            id_offset,
            data_offset,
        });
    }
    Ok(PhysicalTrack {
        start: base + 128,
        length: length - 128,
        sectors,
    })
}
