//! Filesystem-free MSX raw sector images, physical MFM DMK images and bounded
//! IBM MFM track conversion.
//!
//! A raw `.dsk` serializes sector data only. Deleted-data and bad-data-CRC
//! attributes live in memory and are lost when reopening its raw bytes. DMK
//! instead retains physical track bytes, ID order/duplicates, CHRN/CRC and DAM
//! fields. Flux, weak cells and FM/mixed density are explicitly unsupported.
//! Raw DSK formatting uses canonical gaps; DMK reads retain the stored layout.
#![forbid(unsafe_code)]

mod dmk;
mod track;
pub use dmk::{MAX_DMK_TRACK_BYTES, MAX_DMK_TRACKS, SectorId};
pub use track::{
    MAX_TRACK_STREAM_BYTES, MFM_FIRST_ID_MARK, MFM_SECTOR_RECORD_BYTES, MFM_TRACK_BYTES,
    crc16_ccitt, crc16_update, expand_write_track_tokens,
};

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Geometry {
    pub tracks: u16,
    pub sides: u8,
    pub sectors_per_track: u8,
    pub sector_size: u16,
}
impl Geometry {
    pub const fn total_sectors(self) -> usize {
        self.tracks as usize * self.sides as usize * self.sectors_per_track as usize
    }
    pub const fn byte_len(self) -> usize {
        self.total_sectors() * self.sector_size as usize
    }
}

pub const MSX_720K: Geometry = Geometry {
    tracks: 80,
    sides: 2,
    sectors_per_track: 9,
    sector_size: 512,
};
pub const MSX_360K: Geometry = Geometry {
    tracks: 80,
    sides: 1,
    sectors_per_track: 9,
    sector_size: 512,
};
/// Historical reference formatter output, whose missing boot-hook RET is fixed.
pub const REFERENCE_BLANK_720K_SHA256: &str =
    "6f1a79835e0421178b01207b196fa245c127c976fa0c6abc3aaa57e6b0ce5188";
/// Blank FAT12 image with the valid return-to-BASIC hook at offset 001Eh.
pub const BLANK_720K_SHA256: &str =
    "669b2c62d23837d999e67e5298c834f65940237374cbdb762c599c32d4ca16c6";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageError {
    UnsupportedSize { actual: usize },
    InvalidChs { track: u8, side: u8, sector: u8 },
    SectorLength { expected: usize, actual: usize },
    TrackTooLong { maximum: usize, actual: usize },
    TrackFormat(&'static str),
}
impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedSize { actual } => write!(
                f,
                "disk has {actual} bytes; expected raw 720/360 KiB DSK or a valid bounded MFM DMK container"
            ),
            Self::InvalidChs {
                track,
                side,
                sector,
            } => write!(
                f,
                "sector is outside disk geometry: track={track}, side={side}, sector={sector}"
            ),
            Self::SectorLength { expected, actual } => {
                write!(f, "sector has {actual} bytes; expected {expected}")
            }
            Self::TrackTooLong { maximum, actual } => {
                write!(f, "track stream has {actual} bytes; maximum is {maximum}")
            }
            Self::TrackFormat(message) => {
                write!(f, "unsupported or malformed MFM track: {message}")
            }
        }
    }
}
impl std::error::Error for ImageError {}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SectorMetadata {
    pub deleted: bool,
    pub bad_crc: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskImage {
    geometry: Geometry,
    bytes: Vec<u8>,
    metadata: Vec<SectorMetadata>,
    dirty: bool,
    dmk: Option<dmk::Dmk>,
}

impl DiskImage {
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, ImageError> {
        let geometry = match bytes.len() {
            length if length == MSX_720K.byte_len() => MSX_720K,
            length if length == MSX_360K.byte_len() => MSX_360K,
            actual => {
                // Raw images retain their unambiguous historic lengths. Other
                // lengths must pass the complete bounded DMK structure parser.
                let layout =
                    dmk::parse(&bytes).map_err(|_| ImageError::UnsupportedSize { actual })?;
                return Ok(Self::from_dmk_layout(bytes, layout));
            }
        };
        Ok(Self {
            geometry,
            bytes,
            metadata: vec![SectorMetadata::default(); geometry.total_sectors()],
            dirty: false,
            dmk: None,
        })
    }
    pub fn geometry(&self) -> Geometry {
        self.geometry
    }
    pub fn from_dmk(bytes: Vec<u8>) -> Result<Self, ImageError> {
        let layout = dmk::parse(&bytes)?;
        Ok(Self::from_dmk_layout(bytes, layout))
    }
    fn from_dmk_layout(bytes: Vec<u8>, layout: dmk::Dmk) -> Self {
        let sectors_per_track = layout
            .physical
            .iter()
            .flat_map(|track| &track.sectors)
            .map(|sector| sector.id.sector)
            .max()
            .unwrap_or(0);
        Self {
            geometry: Geometry {
                tracks: u16::from(layout.tracks),
                sides: layout.sides,
                sectors_per_track,
                sector_size: 512,
            },
            bytes,
            metadata: Vec::new(),
            dirty: false,
            dmk: Some(layout),
        }
    }
    pub fn is_dmk(&self) -> bool {
        self.dmk.is_some()
    }
    /// Encode canonical raw-sector tracks as DMK, retaining DAM/data-CRC flags.
    /// Existing DMK images are copied byte for byte, except the explicit WP bit.
    pub fn to_dmk_bytes(&self, write_protected: bool) -> Result<Vec<u8>, ImageError> {
        if self.is_dmk() {
            let mut bytes = self.bytes.clone();
            bytes[0] = if write_protected { 0xff } else { 0 };
            return Ok(bytes);
        }
        let length = MFM_TRACK_BYTES + 128;
        let mut bytes = vec![0; 16];
        bytes[0] = if write_protected { 0xff } else { 0 };
        bytes[1] = self.geometry.tracks as u8;
        bytes[2..4].copy_from_slice(&(length as u16).to_le_bytes());
        bytes[4] = if self.geometry.sides == 1 { 0x10 } else { 0 };
        for track in 0..self.geometry.tracks as u8 {
            for side in 0..self.geometry.sides {
                let base = bytes.len();
                bytes.resize(base + 128, 0);
                for (index, id) in self.sector_ids(track, side)?.iter().enumerate() {
                    bytes[base + index * 2..base + index * 2 + 2]
                        .copy_from_slice(&((id.position + 128) as u16 | 0x8000).to_le_bytes());
                }
                bytes.extend_from_slice(&self.read_track(track, side)?);
            }
        }
        Ok(bytes)
    }
    pub fn image_write_protected(&self) -> bool {
        self.dmk
            .as_ref()
            .is_some_and(|layout| layout.write_protected)
    }
    /// Explicit image-editor/copy operation. The mounted drive sense line is
    /// separate; clearing that line alone never removes a DMK container flag.
    pub fn set_image_write_protected(&mut self, protected: bool) {
        if let Some(layout) = &mut self.dmk
            && layout.write_protected != protected
        {
            layout.write_protected = protected;
            self.bytes[0] = if protected { 0xff } else { 0 };
            self.dirty = true;
        }
    }
    pub fn track_byte_len(&self, track: u8, side: u8) -> Result<usize, ImageError> {
        self.track_index(track, side)?;
        Ok(self
            .dmk
            .as_ref()
            .map_or(MFM_TRACK_BYTES, |layout| layout.track_length - 128))
    }
    fn track_index(&self, track: u8, side: u8) -> Result<usize, ImageError> {
        if u16::from(track) >= self.geometry.tracks || side >= self.geometry.sides {
            return Err(ImageError::InvalidChs {
                track,
                side,
                sector: 0,
            });
        }
        Ok(usize::from(track) * usize::from(self.geometry.sides) + usize::from(side))
    }
    /// Physical IDs preserve duplicates, nonsequential order and CRC failures.
    pub fn sector_ids(&self, track: u8, side: u8) -> Result<Vec<SectorId>, ImageError> {
        let index = self.track_index(track, side)?;
        if let Some(layout) = &self.dmk {
            return Ok(layout.physical[index]
                .sectors
                .iter()
                .map(|sector| sector.id)
                .collect());
        }
        (1..=self.geometry.sectors_per_track)
            .map(|sector| {
                let metadata = self.sector_metadata(track, side, sector)?;
                Ok(SectorId {
                    track,
                    side,
                    sector,
                    size_code: 2,
                    id_crc_bad: false,
                    deleted: metadata.deleted,
                    data_crc_bad: metadata.bad_crc,
                    data_present: true,
                    position: MFM_FIRST_ID_MARK + usize::from(sector - 1) * MFM_SECTOR_RECORD_BYTES,
                })
            })
            .collect()
    }
    pub fn read_physical_sector(
        &self,
        track: u8,
        side: u8,
        physical_index: usize,
    ) -> Result<&[u8], ImageError> {
        let index = self.track_index(track, side)?;
        if let Some(layout) = &self.dmk {
            let sector = layout.physical[index].sectors.get(physical_index).ok_or(
                ImageError::TrackFormat("physical sector index outside track"),
            )?;
            let start = sector
                .data_offset
                .ok_or(ImageError::TrackFormat("ID has no data address mark"))?;
            return Ok(&self.bytes[start..start + sector.id.byte_len()]);
        }
        self.read_sector(
            track,
            side,
            u8::try_from(
                physical_index
                    .checked_add(1)
                    .ok_or(ImageError::TrackFormat("physical sector index overflow"))?,
            )
            .map_err(|_| ImageError::TrackFormat("physical sector index overflow"))?,
        )
    }
    pub fn read_id_field(
        &self,
        track: u8,
        side: u8,
        physical_index: usize,
    ) -> Result<[u8; 6], ImageError> {
        let index = self.track_index(track, side)?;
        if let Some(layout) = &self.dmk {
            let entry = layout.physical[index].sectors.get(physical_index).ok_or(
                ImageError::TrackFormat("physical sector index outside track"),
            )?;
            return Ok(self.bytes[entry.id_offset + 1..entry.id_offset + 7]
                .try_into()
                .expect("validated ID"));
        }
        let sector = u8::try_from(
            physical_index
                .checked_add(1)
                .ok_or(ImageError::TrackFormat("physical sector index overflow"))?,
        )
        .map_err(|_| ImageError::TrackFormat("physical sector index overflow"))?;
        self.sector_index(track, side, sector)?;
        let crc = crc16_ccitt(&[0xa1, 0xa1, 0xa1, 0xfe, track, side, sector, 2]).to_be_bytes();
        Ok([track, side, sector, 2, crc[0], crc[1]])
    }
    pub fn sector_data_position(
        &self,
        track: u8,
        side: u8,
        physical_index: usize,
    ) -> Result<Option<usize>, ImageError> {
        let index = self.track_index(track, side)?;
        if let Some(layout) = &self.dmk {
            return layout.physical[index]
                .sectors
                .get(physical_index)
                .map(|entry| {
                    entry
                        .data_offset
                        .map(|offset| offset - layout.physical[index].start)
                })
                .ok_or(ImageError::TrackFormat(
                    "physical sector index outside track",
                ));
        }
        let ids = self.sector_ids(track, side)?;
        Ok(ids.get(physical_index).map(|id| id.position + 45))
    }
    fn dmk_sector_index(&self, track: u8, side: u8, sector: u8) -> Result<usize, ImageError> {
        let index = self.track_index(track, side)?;
        self.dmk.as_ref().expect("DMK path").physical[index]
            .sectors
            .iter()
            .position(|entry| {
                entry.id.track == track && entry.id.side == side && entry.id.sector == sector
            })
            .ok_or(ImageError::InvalidChs {
                track,
                side,
                sector,
            })
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }
    pub fn mark_clean(&mut self) {
        self.dirty = false;
    }
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    fn sector_index(&self, track: u8, side: u8, sector: u8) -> Result<usize, ImageError> {
        if u16::from(track) >= self.geometry.tracks
            || side >= self.geometry.sides
            || sector == 0
            || sector > self.geometry.sectors_per_track
        {
            return Err(ImageError::InvalidChs {
                track,
                side,
                sector,
            });
        }
        Ok(
            (usize::from(track) * usize::from(self.geometry.sides) + usize::from(side))
                * usize::from(self.geometry.sectors_per_track)
                + usize::from(sector - 1),
        )
    }
    pub fn read_sector(&self, track: u8, side: u8, sector: u8) -> Result<&[u8], ImageError> {
        if self.is_dmk() {
            return self.read_physical_sector(
                track,
                side,
                self.dmk_sector_index(track, side, sector)?,
            );
        }
        let offset =
            self.sector_index(track, side, sector)? * usize::from(self.geometry.sector_size);
        Ok(&self.bytes[offset..offset + usize::from(self.geometry.sector_size)])
    }
    pub fn sector_metadata(
        &self,
        track: u8,
        side: u8,
        sector: u8,
    ) -> Result<SectorMetadata, ImageError> {
        if let Some(layout) = &self.dmk {
            let entry = &layout.physical[self.track_index(track, side)?].sectors
                [self.dmk_sector_index(track, side, sector)?];
            return Ok(SectorMetadata {
                deleted: entry.id.deleted,
                bad_crc: entry.id.data_crc_bad,
            });
        }
        Ok(self.metadata[self.sector_index(track, side, sector)?])
    }
    pub fn set_sector_metadata(
        &mut self,
        track: u8,
        side: u8,
        sector: u8,
        metadata: SectorMetadata,
    ) -> Result<(), ImageError> {
        if self.is_dmk() {
            let bytes = self.read_sector(track, side, sector)?.to_vec();
            return self.write_sector_with_metadata(track, side, sector, &bytes, metadata);
        }
        let index = self.sector_index(track, side, sector)?;
        self.metadata[index] = metadata;
        self.dirty = true;
        Ok(())
    }
    pub fn write_sector(
        &mut self,
        track: u8,
        side: u8,
        sector: u8,
        bytes: &[u8],
    ) -> Result<(), ImageError> {
        self.write_sector_with_metadata(track, side, sector, bytes, SectorMetadata::default())
    }
    pub fn write_sector_with_metadata(
        &mut self,
        track: u8,
        side: u8,
        sector: u8,
        bytes: &[u8],
        metadata: SectorMetadata,
    ) -> Result<(), ImageError> {
        if self.is_dmk() {
            return self.write_physical_sector(
                track,
                side,
                self.dmk_sector_index(track, side, sector)?,
                bytes,
                metadata,
            );
        }
        let index = self.sector_index(track, side, sector)?;
        let size = usize::from(self.geometry.sector_size);
        if bytes.len() != size {
            return Err(ImageError::SectorLength {
                expected: size,
                actual: bytes.len(),
            });
        }
        self.bytes[index * size..(index + 1) * size].copy_from_slice(bytes);
        self.metadata[index] = metadata;
        self.dirty = true;
        Ok(())
    }

    /// Empty MSX-DOS FAT12 medium with a return-to-BASIC boot hook.
    /// The BIOS calls the boot sector at C01Eh; RET returns without changing
    /// flags. This intentionally repairs the reference formatter's zero byte
    /// at 001Eh, which runs into empty data instead of returning to Disk BASIC.
    /// See MSX Technical Data Book, section 3.4, MSX-DOS Boot Procedure:
    /// https://download.file-hunter.com/Manuals/msx_technical_data_book.pdf#page=258
    /// No operating system or proprietary boot loader is included.
    /// Newly formatted media are dirty until their owner persists them.
    pub fn formatted_720k() -> Self {
        let mut bytes = vec![0; MSX_720K.byte_len()];
        bytes[..30].copy_from_slice(&[
            0xeb, 0xfe, 0x90, b'S', b'O', b'N', b'Y', b'M', b'S', b'X', b' ', 0x00, 0x02, 0x02,
            0x01, 0x00, 0x02, 0x70, 0x00, 0xa0, 0x05, 0xf9, 0x03, 0x00, 0x09, 0x00, 0x02, 0x00,
            0x00, 0x00,
        ]);
        bytes[0x1e] = 0xc9; // Z80 RET: decline disk boot and return to Disk BASIC.
        bytes[510..512].copy_from_slice(&[0x55, 0xaa]);
        for offset in [512, 2048] {
            bytes[offset..offset + 3].copy_from_slice(&[0xf9, 0xff, 0xff]);
        }
        Self {
            geometry: MSX_720K,
            bytes,
            metadata: vec![SectorMetadata::default(); 1440],
            dirty: true,
            dmk: None,
        }
    }

    /// Decoded MFM bytes, including address marks, gaps and CRCs; not flux bits.
    pub fn read_track(&self, track: u8, side: u8) -> Result<Vec<u8>, ImageError> {
        if let Some(layout) = &self.dmk {
            let track = &layout.physical[self.track_index(track, side)?];
            return Ok(self.bytes[track.start..track.start + track.length].to_vec());
        }
        self.sector_index(track, side, 1)?;
        track::encode(self, track, side)
    }
    /// Validate a complete physical CHS track before committing any sector.
    pub fn write_track(&mut self, track: u8, side: u8, raw: &[u8]) -> Result<(), ImageError> {
        if self.is_dmk() {
            return self.write_dmk_track(track, side, raw);
        }
        self.sector_index(track, side, 1)?;
        let sectors = track::parse(raw, track, side, self.geometry.sectors_per_track)?;
        for sector in sectors {
            self.write_sector_with_metadata(
                track,
                side,
                sector.number,
                &sector.bytes,
                sector.metadata,
            )?;
        }
        Ok(())
    }
    pub fn write_track_tokens(
        &mut self,
        track: u8,
        side: u8,
        tokens: &[u8],
    ) -> Result<(), ImageError> {
        self.sector_index(track, side, 1)?;
        let decoded = expand_write_track_tokens(tokens)?;
        self.write_track(track, side, &decoded)
    }
    pub fn write_physical_sector(
        &mut self,
        track: u8,
        side: u8,
        physical_index: usize,
        bytes: &[u8],
        metadata: SectorMetadata,
    ) -> Result<(), ImageError> {
        let track_index = self.track_index(track, side)?;
        if let Some(layout) = &mut self.dmk {
            let entry = layout.physical[track_index]
                .sectors
                .get_mut(physical_index)
                .ok_or(ImageError::TrackFormat(
                    "physical sector index outside track",
                ))?;
            let start = entry
                .data_offset
                .ok_or(ImageError::TrackFormat("ID has no data address mark"))?;
            if bytes.len() != entry.id.byte_len() {
                return Err(ImageError::SectorLength {
                    expected: entry.id.byte_len(),
                    actual: bytes.len(),
                });
            }
            self.bytes[start..start + bytes.len()].copy_from_slice(bytes);
            self.bytes[start - 1] = if metadata.deleted { 0xf8 } else { 0xfb };
            let crc = crc16_ccitt(&self.bytes[start - 4..start + bytes.len()])
                ^ u16::from(metadata.bad_crc);
            self.bytes[start + bytes.len()..start + bytes.len() + 2]
                .copy_from_slice(&crc.to_be_bytes());
            entry.id.deleted = metadata.deleted;
            entry.id.data_crc_bad = metadata.bad_crc;
            self.dirty = true;
            return Ok(());
        }
        self.write_sector_with_metadata(
            track,
            side,
            u8::try_from(
                physical_index
                    .checked_add(1)
                    .ok_or(ImageError::TrackFormat("physical sector index overflow"))?,
            )
            .map_err(|_| ImageError::TrackFormat("physical sector index overflow"))?,
            bytes,
            metadata,
        )
    }
    fn write_dmk_track(&mut self, track: u8, side: u8, raw: &[u8]) -> Result<(), ImageError> {
        let index = self.track_index(track, side)?;
        let layout = self.dmk.as_ref().expect("DMK path");
        let destination = &layout.physical[index];
        if raw.len() > destination.length {
            return Err(ImageError::TrackTooLong {
                maximum: destination.length,
                actual: raw.len(),
            });
        }
        let base = destination.start - 128;
        let mut candidate = self.bytes.clone();
        candidate[base..destination.start].fill(0);
        candidate[destination.start..destination.start + destination.length].fill(0x4e);
        candidate[destination.start..destination.start + raw.len()].copy_from_slice(raw);
        let mut count = 0;
        let mut offset = 0;
        let mut pending_size = None;
        while offset + 4 <= raw.len() {
            let field = &raw[offset..offset + 4];
            if field == [0xa1, 0xa1, 0xa1, 0xfe] {
                if count == 64 {
                    return Err(ImageError::TrackFormat("more than 64 DMK ID fields"));
                }
                let pointer = (offset + 3 + 128) as u16 | 0x8000;
                candidate[base + count * 2..base + count * 2 + 2]
                    .copy_from_slice(&pointer.to_le_bytes());
                count += 1;
                pending_size = raw
                    .get(offset + 7)
                    .filter(|&&code| code <= 5)
                    .map(|code| 128_usize << code);
                offset += 10;
            } else if (field == [0xa1, 0xa1, 0xa1, 0xfb] || field == [0xa1, 0xa1, 0xa1, 0xf8])
                && pending_size.is_some()
            {
                // Address-mark-looking bytes inside a sector are ordinary
                // payload, not extra IDAM pointers. Preserve the physical ID
                // count when a guest formats arbitrary binary sector contents.
                offset =
                    (offset + 4 + pending_size.take().expect("checked size") + 2).min(raw.len());
            } else {
                offset += 1;
            }
        }
        let parsed = dmk::parse_track(&candidate, base, layout.track_length)?;
        self.bytes = candidate;
        self.dmk.as_mut().expect("DMK path").physical[index] = parsed;
        self.geometry.sectors_per_track = self
            .dmk
            .as_ref()
            .expect("DMK path")
            .physical
            .iter()
            .flat_map(|track| &track.sectors)
            .map(|sector| sector.id.sector)
            .max()
            .unwrap_or(0);
        self.dirty = true;
        Ok(())
    }
    /// Lossless versioned state, including raw-image transient CRC/DAM flags.
    pub fn state_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(18 + self.bytes.len() + self.metadata.len());
        bytes.extend_from_slice(b"MSXDISK1");
        bytes.push(u8::from(self.dirty));
        bytes.push(u8::from(self.is_dmk()));
        bytes.extend_from_slice(&(self.bytes.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&self.bytes);
        bytes.extend_from_slice(&(self.metadata.len() as u32).to_le_bytes());
        for metadata in &self.metadata {
            bytes.push(u8::from(metadata.deleted) | (u8::from(metadata.bad_crc) << 1));
        }
        bytes
    }
    pub fn from_state_bytes(bytes: &[u8]) -> Result<Self, ImageError> {
        if bytes.len() < 18 || &bytes[..8] != b"MSXDISK1" || bytes[8] > 1 || bytes[9] > 1 {
            return Err(ImageError::TrackFormat("invalid disk-state header"));
        }
        let length = u32::from_le_bytes(bytes[10..14].try_into().expect("state header")) as usize;
        if length > 16 * 1024 * 1024 || bytes.len() < length + 18 {
            return Err(ImageError::TrackFormat(
                "disk-state image length outside bounds",
            ));
        }
        let mut image = if bytes[9] == 1 {
            Self::from_dmk(bytes[14..14 + length].to_vec())?
        } else {
            Self::from_bytes(bytes[14..14 + length].to_vec())?
        };
        if image.is_dmk() != (bytes[9] != 0) {
            return Err(ImageError::TrackFormat("disk-state format mismatch"));
        }
        let count = u32::from_le_bytes(
            bytes[14 + length..18 + length]
                .try_into()
                .expect("state metadata length"),
        ) as usize;
        if count != image.metadata.len()
            || bytes.len() != 18 + length + count
            || bytes[18 + length..].iter().any(|&flags| flags > 3)
        {
            return Err(ImageError::TrackFormat("invalid disk-state metadata"));
        }
        for (metadata, &flags) in image.metadata.iter_mut().zip(&bytes[18 + length..]) {
            *metadata = SectorMetadata {
                deleted: flags & 1 != 0,
                bad_crc: flags & 2 != 0,
            };
        }
        image.dirty = bytes[8] != 0;
        Ok(image)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_blank_has_return_hook_and_matches_remaining_reference_layout() {
        let image = DiskImage::formatted_720k();
        assert_eq!(image.geometry(), MSX_720K);
        let boot = &image.bytes()[..512];
        assert_eq!(&boot[..11], b"\xeb\xfe\x90SONYMSX ");
        let fields = [
            (11, 512),
            (14, 1),
            (17, 112),
            (19, 1440),
            (22, 3),
            (24, 9),
            (26, 2),
            (28, 0),
        ];
        for (offset, expected) in fields {
            assert_eq!(
                u16::from_le_bytes([boot[offset], boot[offset + 1]]),
                expected
            );
        }
        assert_eq!(boot[13], 2);
        assert_eq!(boot[16], 2);
        assert_eq!(boot[21], 0xf9);
        assert_eq!(&boot[510..], &[0x55, 0xaa]);
        assert_eq!(boot[0x1e], 0xc9);
        assert!(boot[31..510].iter().all(|&byte| byte == 0));
        assert_eq!(&image.bytes()[512..2048], &image.bytes()[2048..3584]);
        assert_eq!(&image.bytes()[512..515], &[0xf9, 0xff, 0xff]);
        assert!(image.bytes()[515..2048].iter().all(|&byte| byte == 0));
        assert!(image.bytes()[2051..].iter().all(|&byte| byte == 0));
        assert_eq!(image.bytes(), DiskImage::formatted_720k().bytes());
        assert!(image.is_dirty());
    }

    #[test]
    fn all_chs_sectors_are_disjoint_and_the_last_sector_reaches_eof() {
        let mut image = DiskImage::from_bytes(vec![0; 737280]).unwrap();
        for track in 0..80 {
            for side in 0..2 {
                for sector in 1..=9 {
                    let tag = [track, side, sector, track ^ sector];
                    let mut bytes = [0u8; 512];
                    bytes[..4].copy_from_slice(&tag);
                    image.write_sector(track, side, sector, &bytes).unwrap();
                }
            }
        }
        for track in 0..80 {
            for side in 0..2 {
                for sector in 1..=9 {
                    assert_eq!(
                        &image.read_sector(track, side, sector).unwrap()[..4],
                        &[track, side, sector, track ^ sector]
                    );
                }
            }
        }
        assert_eq!(
            &image.bytes()[737280 - 512..737280 - 508],
            &[79, 1, 9, 79 ^ 9]
        );
        assert!(image.is_dirty());
        image.mark_clean();
        assert!(!image.is_dirty());
    }

    #[test]
    fn invalid_geometry_and_writes_fail_without_mutating_bytes_or_dirty_state() {
        for size in [0, 512, 368639, 737279, 737281, 1474560] {
            assert!(DiskImage::from_bytes(vec![0; size]).is_err());
        }
        let mut image = DiskImage::from_bytes(vec![0; 368640]).unwrap();
        assert_eq!(image.geometry(), MSX_360K);
        let original = image.clone();
        for (track, side, sector) in [(80, 0, 1), (0, 1, 1), (0, 0, 0), (0, 0, 10)] {
            assert!(image.write_sector(track, side, sector, &[1; 512]).is_err());
            assert!(image.read_sector(track, side, sector).is_err());
        }
        assert!(image.write_sector(0, 0, 1, &[1; 511]).is_err());
        assert!(image.write_sector(0, 0, 1, &[1; 513]).is_err());
        assert_eq!(image, original);
    }

    #[test]
    fn raw_reopen_explicitly_discards_nonserialized_sector_metadata() {
        let mut image = DiskImage::formatted_720k();
        image
            .set_sector_metadata(
                79,
                1,
                9,
                SectorMetadata {
                    deleted: true,
                    bad_crc: true,
                },
            )
            .unwrap();
        assert_eq!(
            image.sector_metadata(79, 1, 9).unwrap(),
            SectorMetadata {
                deleted: true,
                bad_crc: true
            }
        );
        let reopened = DiskImage::from_bytes(image.bytes().to_vec()).unwrap();
        assert_eq!(
            reopened.sector_metadata(79, 1, 9).unwrap(),
            SectorMetadata::default()
        );
        assert!(!reopened.is_dirty());
    }
}
