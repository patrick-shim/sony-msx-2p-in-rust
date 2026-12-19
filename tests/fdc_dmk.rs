#[path = "support/dmk.rs"]
mod fixtures;
use msx_disk_image::DiskImage;
use sony_msx::devices::fdc::Fdc;

struct Rig {
    fdc: Fdc,
    now: u64,
}
impl Rig {
    fn new() -> Self {
        let mut fdc = Fdc::default();
        fdc.insert(
            DiskImage::from_dmk(fixtures::protected_track()).unwrap(),
            false,
            0,
        )
        .unwrap();
        fdc.write(5, 0x80, 0);
        fdc.write(1, 0, 0);
        fdc.write(2, 1, 0);
        Self { fdc, now: 0 }
    }
    fn event(&mut self) {
        self.now = self.fdc.snapshot().deadline.expect("busy FDC event");
        self.fdc.advance(self.now);
    }
    fn read(&mut self, command: u8) -> Vec<u8> {
        self.fdc.write(0, command, self.now);
        let mut bytes = Vec::new();
        for _ in 0..20000 {
            if self.fdc.snapshot().drq {
                bytes.push(self.fdc.read(3, self.now));
            } else if self.fdc.snapshot().busy {
                self.event();
            } else {
                return bytes;
            }
        }
        panic!("bounded DMK command did not finish");
    }
}
#[test]
fn duplicate_sector_search_uses_next_physical_id_and_real_record_length_crc_dam() {
    let mut rig = Rig::new();
    assert_eq!(rig.read(0x80), [0x11; 128]);
    assert_eq!(rig.fdc.peek(0, rig.now) & 0x18, 0);
    assert_eq!(
        rig.read(0x80),
        [0x22; 256],
        "the next duplicate must not flatten to the first"
    );
    assert_eq!(
        rig.fdc.peek(0, rig.now) & 0x28,
        0x28,
        "deleted DAM and bad data CRC"
    );
}
#[test]
fn read_address_returns_actual_chrn_stored_crc_and_missing_data_id() {
    let mut rig = Rig::new();
    assert_eq!(rig.read(0xc0)[..4], [0, 0, 1, 0]);
    assert_eq!(rig.read(0xc0)[..4], [0, 0, 1, 1]);
    let third = rig.read(0xc0);
    assert_eq!(&third[..4], [3, 1, 7, 0]);
    assert_ne!(rig.fdc.peek(0, rig.now) & 8, 0);
    assert_eq!(
        rig.read(0xc0)[..4],
        [0, 0, 9, 0],
        "ID with no DAM still exists for ReadAddress"
    );
    rig.fdc.write(2, 9, rig.now);
    assert!(rig.read(0x80).is_empty());
    assert_ne!(rig.fdc.peek(0, rig.now) & 16, 0);
}
#[test]
fn writing_selected_duplicate_preserves_first_record_and_serialized_container() {
    let mut rig = Rig::new();
    assert_eq!(rig.read(0x80).len(), 128);
    rig.fdc.write(0, 0xa0, rig.now);
    let mut written = 0;
    for _ in 0..20000 {
        if rig.fdc.snapshot().drq {
            rig.fdc.write(3, 0x77, rig.now);
            written += 1;
        } else if rig.fdc.snapshot().busy {
            rig.event();
        } else {
            break;
        }
    }
    assert_eq!(written, 256);
    assert_eq!(rig.fdc.peek(0, rig.now) & 0x5c, 0);
    let bytes = rig.fdc.image().unwrap().bytes().to_vec();
    let reopened = DiskImage::from_dmk(bytes).unwrap();
    assert_eq!(reopened.read_physical_sector(0, 0, 0).unwrap(), [0x11; 128]);
    assert_eq!(reopened.read_physical_sector(0, 0, 1).unwrap(), [0x77; 256]);
}
#[test]
fn container_write_protection_cannot_be_cleared_by_the_host_sense_override() {
    let mut rig = Rig::new();
    rig.fdc.eject(0).unwrap();
    let bytes = DiskImage::from_dmk(fixtures::protected_track())
        .unwrap()
        .to_dmk_bytes(true)
        .unwrap();
    rig.fdc
        .insert(DiskImage::from_dmk(bytes).unwrap(), false, 0)
        .unwrap();
    rig.fdc.set_write_protected(false, 0);
    assert!(rig.fdc.drive().write_protected());
    rig.fdc.write(0, 0xa0, 0);
    assert!(!rig.fdc.snapshot().busy);
    assert_ne!(rig.fdc.peek(0, 0) & 0x40, 0);
}

#[test]
fn read_track_returns_the_stored_order_gaps_and_bad_crc_bytes() {
    let mut rig = Rig::new();
    let expected = rig.fdc.image().unwrap().read_track(0, 0).unwrap();
    assert_eq!(rig.read(0xe0), expected);
    assert_eq!(rig.fdc.peek(0, rig.now) & 0x1c, 0);
}

#[test]
fn write_track_formats_duplicate_variable_ids_and_rebuilds_the_dmk_table() {
    let mut rig = Rig::new();
    let mut tokens = vec![0x4e; 80];
    for (size, fill, mark) in [(0, 0x55, 0xfb), (1, 0x66, 0xf8)] {
        tokens.extend_from_slice(&[0; 12]);
        tokens.extend_from_slice(&[0xf5, 0xf5, 0xf5, 0xfe, 0, 0, 1, size, 0xf7]);
        tokens.extend_from_slice(&[0x4e; 22]);
        tokens.extend_from_slice(&[0; 12]);
        tokens.extend_from_slice(&[0xf5, 0xf5, 0xf5, mark]);
        tokens.resize(tokens.len() + (128 << size), fill);
        tokens.push(0xf7);
        tokens.extend_from_slice(&[0x4e; 84]);
    }
    // Four F7 tokens each occupy two physical bytes.
    tokens.resize(6250 - 4, 0x4e);
    rig.fdc.write(0, 0xf0, rig.now);
    let mut sent = 0;
    for _ in 0..20000 {
        if rig.fdc.snapshot().drq {
            rig.fdc.write(3, tokens[sent], rig.now);
            sent += 1;
        } else if rig.fdc.snapshot().busy {
            rig.event();
        } else {
            break;
        }
    }
    assert_eq!(sent, tokens.len());
    assert_eq!(rig.fdc.peek(0, rig.now) & 0x7c, 0);
    let image = rig.fdc.image().unwrap();
    let ids = image.sector_ids(0, 0).unwrap();
    assert_eq!(ids.len(), 2);
    assert_eq!((ids[0].sector, ids[1].sector), (1, 1));
    assert!(!ids[0].id_crc_bad && !ids[1].data_crc_bad && ids[1].deleted);
    assert_eq!(image.read_physical_sector(0, 0, 0).unwrap(), [0x55; 128]);
    assert_eq!(image.read_physical_sector(0, 0, 1).unwrap(), [0x66; 256]);
    assert_eq!(
        DiskImage::from_state_bytes(&image.state_bytes()).unwrap(),
        *image
    );
}
