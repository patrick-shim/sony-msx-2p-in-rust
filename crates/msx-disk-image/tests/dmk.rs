#[path = "../../../tests/support/dmk.rs"]
mod fixtures;
use msx_disk_image::{DiskImage, SectorMetadata};

#[test]
fn physical_track_ids_data_and_crc_are_preserved_without_flattening() {
    let bytes = fixtures::protected_track();
    let image = DiskImage::from_dmk(bytes.clone()).unwrap();
    assert!(image.is_dmk());
    assert_eq!(image.bytes(), bytes);
    let ids = image.sector_ids(0, 0).unwrap();
    assert_eq!(ids.len(), 4);
    assert_eq!(
        (
            ids[0].sector,
            ids[1].sector,
            ids[0].byte_len(),
            ids[1].byte_len()
        ),
        (1, 1, 128, 256)
    );
    assert!(ids[1].deleted && ids[1].data_crc_bad && ids[2].id_crc_bad && !ids[3].data_present);
    assert_eq!(image.read_physical_sector(0, 0, 0).unwrap(), [0x11; 128]);
    assert_eq!(image.read_physical_sector(0, 0, 1).unwrap(), [0x22; 256]);
    assert_eq!(image.read_id_field(0, 0, 2).unwrap()[..4], [3, 1, 7, 0]);
    assert!(image.read_physical_sector(0, 0, 3).is_err());
    assert_eq!(image.to_dmk_bytes(false).unwrap(), bytes);
}
#[test]
fn physical_sector_write_preserves_duplicate_and_roundtrips_the_container() {
    let mut image = DiskImage::from_dmk(fixtures::protected_track()).unwrap();
    let before = image.bytes().to_vec();
    assert!(
        image
            .write_physical_sector(0, 0, 1, &[9; 128], SectorMetadata::default())
            .is_err()
    );
    assert_eq!(image.bytes(), before);
    image
        .write_physical_sector(0, 0, 1, &[7; 256], SectorMetadata::default())
        .unwrap();
    let reopened = DiskImage::from_dmk(image.bytes().to_vec()).unwrap();
    assert_eq!(reopened.read_physical_sector(0, 0, 0).unwrap(), [0x11; 128]);
    assert_eq!(reopened.read_physical_sector(0, 0, 1).unwrap(), [7; 256]);
    assert!(!reopened.sector_ids(0, 0).unwrap()[1].data_crc_bad);
    assert!(reopened.sector_ids(0, 0).unwrap()[2].id_crc_bad);
    assert_eq!(
        DiskImage::from_state_bytes(&image.state_bytes()).unwrap(),
        image
    );
}
#[test]
fn malformed_pointer_density_header_and_truncation_fail_before_allocating_tracks() {
    let bytes = fixtures::protected_track();
    for length in [0, 15, 16, 143, bytes.len() - 1] {
        assert!(DiskImage::from_dmk(bytes[..length].to_vec()).is_err());
    }
    for (offset, value) in [
        (0, 1),
        (1, 0),
        (4, 0x40),
        (5, 1),
        (17, 0),
        (18, 0x80),
        (19, 0x80),
    ] {
        let mut bad = bytes.clone();
        bad[offset] = value;
        assert!(DiskImage::from_dmk(bad).is_err(), "field {offset}");
    }
    let mut image = DiskImage::formatted_720k();
    assert!(image.read_physical_sector(0, 0, usize::MAX).is_err());
    assert!(image.read_id_field(0, 0, usize::MAX).is_err());
    assert!(
        image
            .write_physical_sector(0, 0, usize::MAX, &[0; 512], SectorMetadata::default())
            .is_err()
    );
}
#[test]
fn raw_sector_metadata_survives_explicit_dmk_conversion_and_lossless_state() {
    let mut raw = DiskImage::formatted_720k();
    raw.set_sector_metadata(
        79,
        1,
        9,
        SectorMetadata {
            deleted: true,
            bad_crc: true,
        },
    )
    .unwrap();
    let converted = DiskImage::from_dmk(raw.to_dmk_bytes(true).unwrap()).unwrap();
    assert!(converted.image_write_protected());
    assert_eq!(
        converted.read_sector(79, 1, 9).unwrap(),
        raw.read_sector(79, 1, 9).unwrap()
    );
    assert_eq!(
        converted.sector_metadata(79, 1, 9).unwrap(),
        SectorMetadata {
            deleted: true,
            bad_crc: true
        }
    );
    assert_eq!(
        DiskImage::from_state_bytes(&raw.state_bytes()).unwrap(),
        raw
    );
    for image in [raw, converted] {
        let mut bad = image.state_bytes();
        bad[8] = 2;
        assert!(DiskImage::from_state_bytes(&bad).is_err());
    }
}

#[test]
fn write_track_preserves_address_mark_bytes_inside_payload_and_state_preserves_format() {
    let mut raw = DiskImage::formatted_720k();
    let mut payload = [0x55; 512];
    payload[50..60].copy_from_slice(&[0xa1, 0xa1, 0xa1, 0xfe, 8, 1, 5, 2, 0, 0]);
    raw.write_sector(0, 0, 1, &payload).unwrap();
    let mut image = DiskImage::from_dmk(raw.to_dmk_bytes(false).unwrap()).unwrap();
    let track = image.read_track(0, 0).unwrap();
    image.write_track(0, 0, &track).unwrap();
    assert_eq!(image.sector_ids(0, 0).unwrap().len(), 9);
    assert_eq!(image.read_sector(0, 0, 1).unwrap(), payload);
    let bytes = image.state_bytes();
    assert_eq!(DiskImage::from_state_bytes(&bytes).unwrap(), image);
    let mut wrong_format = bytes;
    wrong_format[9] = 0;
    assert!(DiskImage::from_state_bytes(&wrong_format).is_err());
}
