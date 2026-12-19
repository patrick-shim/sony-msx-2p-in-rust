use super::*;
use msx_disk_image::DiskImage;

struct Fixture {
    disk: Vec<u8>,
    contents: Vec<Vec<u8>>,
    offsets: [usize; 4],
    locations: [usize; 4],
}
fn set_fat(fat: &mut [u8], cluster: usize, value: u16) {
    let pos = cluster * 3 / 2;
    let old = u16::from_le_bytes([fat[pos], fat[pos + 1]]);
    let new = if cluster.is_multiple_of(2) {
        (old & 0xf000) | value
    } else {
        (old & 0x000f) | (value << 4)
    };
    fat[pos..pos + 2].copy_from_slice(&new.to_le_bytes());
}
fn fixture() -> Fixture {
    let mut disk = DiskImage::formatted_720k().bytes().to_vec();
    let mut contents = Vec::new();
    let offsets = [1025, 5, 79, 1200];
    let mut locations = [0; 4];
    let mut fat = vec![0; 1536];
    fat[..3].copy_from_slice(&[0xf9, 0xff, 0xff]);
    let chains: [&[usize]; 4] = [&[2, 7], &[3, 8, 11], &[4], &[5, 9]];
    for (index, length) in [1600, 2400, 800, 1500].into_iter().enumerate() {
        let mut bytes = (0..length)
            .map(|i| ((i * 7 + index * 13) % 251) as u8)
            .collect::<Vec<_>>();
        bytes[offsets[index]] = 0x1c;
        bytes[offsets[index] + 2] = 0x4f;
        bytes[offsets[index] + 4] = 0x4c;
        for (piece, &cluster) in chains[index].iter().enumerate() {
            set_fat(
                &mut fat,
                cluster,
                chains[index].get(piece + 1).map_or(0xfff, |n| *n as u16),
            );
            let begin = piece * 1024;
            let count = (length - begin).min(1024);
            let disk_start = 0x1c00 + (cluster - 2) * 1024;
            disk[disk_start..disk_start + count].copy_from_slice(&bytes[begin..begin + count]);
            if begin <= offsets[index] && offsets[index] < begin + count {
                locations[index] = disk_start + offsets[index] - begin;
            }
        }
        let root = 0xe00 + index * 32;
        disk[root..root + 11].copy_from_slice(DRIVERS[index].name);
        disk[root + 26..root + 28].copy_from_slice(&(chains[index][0] as u16).to_le_bytes());
        disk[root + 28..root + 32].copy_from_slice(&(length as u32).to_le_bytes());
        contents.push(bytes);
    }
    disk[512..2048].copy_from_slice(&fat);
    disk[2048..3584].copy_from_slice(&fat);
    Fixture {
        disk,
        contents,
        offsets,
        locations,
    }
}
fn prepared(fixture: &Fixture) -> Result<CompatibilityCopy, CliError> {
    let hashes: Vec<_> = fixture.contents.iter().map(|b| sha256_hex(b)).collect();
    let fingerprints: Vec<_> = hashes
        .iter()
        .enumerate()
        .map(|(i, hash)| Fingerprint {
            name: DRIVERS[i].name,
            length: fixture.contents[i].len(),
            sha256: hash,
            address_offset: fixture.offsets[i],
            signature_offset: fixture.offsets[i] + 2,
        })
        .collect();
    prepare(&fixture.disk, &fingerprints)
}

#[test]
fn fragmented_files_change_only_twelve_identified_lookup_bytes() {
    let fixture = fixture();
    let original = fixture.disk.clone();
    let copy = prepared(&fixture).unwrap();
    let differences: Vec<_> = original
        .iter()
        .zip(&copy.bytes)
        .enumerate()
        .filter_map(|(i, (a, b))| (a != b).then_some(i))
        .collect();
    let mut expected = fixture
        .locations
        .iter()
        .flat_map(|i| [*i, *i + 2, *i + 4])
        .collect::<Vec<_>>();
    expected.sort_unstable();
    assert_eq!(differences, expected);
    assert_eq!(fixture.disk, original);
    assert_eq!(copy.changes.len(), 4);
    for change in &copy.changes {
        for edit in &change.edits {
            assert_eq!(original[edit.disk_offset], edit.before);
            assert_eq!(copy.bytes[edit.disk_offset], edit.after);
        }
    }
    assert!(copy.provenance_json().contains("\"guest_modified\":true"));
    assert_eq!(copy.source_sha256, sha256_hex(&original));
    assert_eq!(copy.output_sha256, sha256_hex(&copy.bytes));
}

#[test]
fn unknown_modified_truncated_and_already_repaired_inputs_fail_before_mutation() {
    let mut f = fixture();
    let before = f.disk.clone();
    assert!(prepare_copy("unknown", &f.disk).is_err());
    assert!(prepare_copy(GRADIUS_INTERNAL_FM, &f.disk).is_err()); // synthetic != known release
    f.disk.pop();
    assert!(prepared(&f).is_err());
    f.disk = before.clone();
    f.disk[f.locations[0]] = 0x3d;
    assert!(prepared(&f).is_err());
    f.disk = before.clone();
    f.disk[f.locations[0] + 4] ^= 1;
    assert!(prepared(&f).is_err());
    assert_eq!(before.len(), IMAGE_BYTES);
    let f = fixture();
    let result = prepared(&f).unwrap();
    let altered = Fixture {
        disk: result.bytes,
        ..f
    };
    assert!(prepared(&altered).is_err());
}

#[test]
fn malformed_fat_chains_mirrors_aliases_and_extents_are_rejected() {
    let base = fixture();
    for change in [0, 1, 2, 3, 4, 5] {
        let mut f = fixture();
        match change {
            0 => f.disk[2048 + 4] ^= 1,
            1 => {
                set_fat(&mut f.disk[512..2048], 2, 2);
                set_fat(&mut f.disk[2048..3584], 2, 2);
            }
            2 => {
                f.disk[0xe00 + 32 + 26..0xe00 + 32 + 28].copy_from_slice(&2u16.to_le_bytes());
            }
            3 => {
                f.disk[14..16].copy_from_slice(&u16::MAX.to_le_bytes());
            }
            4 => {
                f.disk[0xe00 + 28..0xe00 + 32].copy_from_slice(&u32::MAX.to_le_bytes());
            }
            _ => {
                f.disk[0xe00 + 11] = 0x10;
            }
        }
        assert!(prepared(&f).is_err(), "case{change}");
    }
    assert_eq!(base.disk.len(), IMAGE_BYTES);
}

#[test]
fn compatibility_parser_requires_explicit_profile_source_and_new_destination() {
    let cmd = crate::parse(
        [
            "compat-copy",
            "--profile",
            GRADIUS_INTERNAL_FM,
            "source.dsk",
            "local/disks/new.dsk",
        ]
        .map(OsString::from),
    )
    .unwrap();
    assert!(matches!(cmd, Command::CompatibilityCopy { .. }));
    for args in [
        vec!["compat-copy"],
        vec!["compat-copy", "--profile", "unknown", "source", "dest"],
        vec!["compat-copy", "--profile", GRADIUS_INTERNAL_FM, "same"],
    ] {
        assert_eq!(
            crate::parse(args.into_iter().map(OsString::from))
                .unwrap_err()
                .code,
            1
        );
    }
}

#[test]
fn vfat_name_metadata_never_aliases_file_clusters() {
    let mut fixture = fixture();
    let root = 0xe00;
    fixture.disk.copy_within(root..root + 128, root + 32);
    fixture.disk[root..root + 32].fill(0xff);
    fixture.disk[root] = 0x41;
    fixture.disk[root + 11] = 0x0f;
    fixture.disk[root + 12] = 0;
    fixture.disk[root + 26..root + 28].fill(0);
    assert!(prepared(&fixture).is_ok());
    fixture.disk[root + 26] = 2;
    assert!(prepared(&fixture).is_err());
}
