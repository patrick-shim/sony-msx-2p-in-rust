//! Bounded, deliberately narrow raw-MSX FAT12 reader for identified repairs.
use super::{BTreeMap, CliError, IMAGE_BYTES, invalid};
use std::collections::BTreeSet;

pub(super) struct File {
    pub length: usize,
    cluster_bytes: usize,
    starts: Vec<usize>,
}
impl File {
    pub fn read(&self, disk: &[u8]) -> Vec<u8> {
        let mut result = Vec::with_capacity(self.length);
        for &start in &self.starts {
            let count = (self.length - result.len()).min(self.cluster_bytes);
            result.extend_from_slice(&disk[start..start + count]);
        }
        result
    }
    pub fn disk_offset(&self, offset: usize) -> Option<usize> {
        (offset < self.length)
            .then(|| self.starts[offset / self.cluster_bytes] + offset % self.cluster_bytes)
    }
}
fn word(bytes: &[u8], offset: usize) -> usize {
    usize::from(u16::from_le_bytes([bytes[offset], bytes[offset + 1]]))
}

/// Reject malformed extents, unequal FAT mirrors, crosslinks, cycles, duplicate
/// names and subdirectories rather than guessing ownership. VFAT name metadata
/// never owns data clusters; repairs identify files by their exact short name.
pub(super) fn files(disk: &[u8]) -> Result<BTreeMap<[u8; 11], File>, CliError> {
    if disk.len() != IMAGE_BYTES {
        return Err(invalid(
            "compatibility profile requires a raw 737280-byte DSK",
        ));
    }
    let sector = word(disk, 11);
    let sectors_per_cluster = usize::from(disk[13]);
    let reserved = word(disk, 14);
    let fats = usize::from(disk[16]);
    let root_entries = word(disk, 17);
    let total = word(disk, 19);
    let fat_sectors = word(disk, 22);
    if sector != 512
        || ![1, 2, 4, 8].contains(&sectors_per_cluster)
        || reserved == 0
        || fats != 2
        || root_entries == 0
        || root_entries > 512
        || total != 1440
        || fat_sectors == 0
        || word(disk, 24) != 9
        || word(disk, 26) != 2
    {
        return Err(invalid("unsupported MSX FAT12 geometry"));
    }
    // All operands above are bounded u16 values; check every resulting extent
    // before slicing, including deliberately oversized FAT/reserved counts.
    let fat_start = reserved * sector;
    let fat_bytes = fat_sectors * sector;
    let root_start = fat_start + fats * fat_bytes;
    let root_bytes = (root_entries * 32).div_ceil(sector) * sector;
    let data_start = root_start + root_bytes;
    if data_start >= disk.len() || fat_bytes < 3 {
        return Err(invalid("FAT/root extent exceeds disk"));
    }
    let fat = &disk[fat_start..fat_start + fat_bytes];
    if fat != &disk[fat_start + fat_bytes..root_start] || fat[..3] != [disk[21], 0xff, 0xff] {
        return Err(invalid("FAT copies differ or reserved entries are invalid"));
    }
    let cluster_bytes = sectors_per_cluster * sector;
    let clusters = (disk.len() - data_start) / cluster_bytes;
    if clusters == 0 || clusters >= 4085 || (clusters + 2) * 3usize / 2 + 1 > fat.len() {
        return Err(invalid("FAT is too short for data clusters"));
    }
    let next = |cluster: usize| -> usize {
        let index = cluster * 3 / 2;
        let packed = word(fat, index);
        if cluster.is_multiple_of(2) {
            packed & 0xfff
        } else {
            packed >> 4
        }
    };
    let mut occupied = BTreeSet::new();
    let mut result = BTreeMap::new();
    for entry in disk[root_start..root_start + root_entries * 32]
        .as_chunks::<32>()
        .0
    {
        if entry[0] == 0 {
            break;
        }
        if entry[0] == 0xe5 {
            continue;
        }
        if entry[11] == 0x0f {
            if entry[12] != 0
                || word(entry, 26) != 0
                || entry[0] & 0xa0 != 0
                || !(1..=20).contains(&(entry[0] & 0x1f))
            {
                return Err(invalid("invalid VFAT name metadata"));
            }
            continue;
        }
        if entry[11] == 0x08 {
            if word(entry, 26) != 0 || entry[28..32] != [0; 4] {
                return Err(invalid("volume label must not own file storage"));
            }
            continue;
        }
        if entry[11] & 0xd8 != 0 {
            return Err(invalid(
                "compatibility disk must have a flat 8.3 root directory",
            ));
        }
        let name: [u8; 11] = entry[..11].try_into().expect("fixed entry");
        if !name.iter().all(|b| b.is_ascii_graphic() || *b == b' ') {
            return Err(invalid("invalid FAT filename"));
        }
        let length = u32::from_le_bytes(entry[28..32].try_into().expect("fixed entry")) as usize;
        if length > disk.len() {
            return Err(invalid("file size exceeds disk"));
        }
        let count = length.div_ceil(cluster_bytes);
        let mut cluster = word(entry, 26);
        let mut starts = Vec::with_capacity(count);
        if count == 0 && cluster != 0 {
            return Err(invalid("empty file owns unexpected clusters"));
        }
        for _ in 0..count {
            if !(2..clusters + 2).contains(&cluster) || !occupied.insert(cluster) {
                return Err(invalid("invalid, cyclic or shared FAT chain"));
            }
            starts.push(data_start + (cluster - 2) * cluster_bytes);
            cluster = next(cluster);
        }
        if count > 0 && cluster < 0xff8 {
            return Err(invalid("FAT chain length does not match file size"));
        }
        if result
            .insert(
                name,
                File {
                    length,
                    cluster_bytes,
                    starts,
                },
            )
            .is_some()
        {
            return Err(invalid("duplicate FAT filename"));
        }
    }
    Ok(result)
}
