#![allow(dead_code)]
use msx_disk_image::crc16_ccitt;

/// Deliberately protected-layout fixture: duplicate R=1, 128/256-byte records,
/// nonstandard cylinder/side ID, deleted DAM, bad CRC and an ID without data.
pub fn protected_track() -> Vec<u8> {
    let mut stream = vec![0x4e; 80];
    let mut pointers = Vec::new();
    for (track, side, sector, size, deleted, bad_id, bad_data, present, fill) in [
        (0, 0, 1, 0, false, false, false, true, 0x11),
        (0, 0, 1, 1, true, false, true, true, 0x22),
        (3, 1, 7, 0, false, true, false, true, 0x33),
        (0, 0, 9, 0, false, false, false, false, 0),
    ] {
        stream.extend_from_slice(&[0; 12]);
        stream.extend_from_slice(&[0xa1; 3]);
        pointers.push(stream.len());
        let id = [0xfe, track, side, sector, size];
        stream.extend_from_slice(&id);
        let mut crc_input = vec![0xa1; 3];
        crc_input.extend_from_slice(&id);
        stream.extend_from_slice(&(crc16_ccitt(&crc_input) ^ u16::from(bad_id)).to_be_bytes());
        stream.extend_from_slice(&[0x4e; 22]);
        if present {
            stream.extend_from_slice(&[0; 12]);
            stream.extend_from_slice(&[0xa1; 3]);
            let mark = stream.len();
            stream.push(if deleted { 0xf8 } else { 0xfb });
            stream.resize(stream.len() + (128 << size), fill);
            stream.extend_from_slice(
                &(crc16_ccitt(&stream[mark - 3..]) ^ u16::from(bad_data)).to_be_bytes(),
            );
        }
        stream.extend_from_slice(&[0x4e; 84]);
    }
    stream.resize(6250, 0x4e);
    let mut bytes = vec![0; 144];
    bytes[1] = 1;
    bytes[2..4].copy_from_slice(&6378_u16.to_le_bytes());
    bytes[4] = 0x10;
    for (index, position) in pointers.into_iter().enumerate() {
        bytes[16 + index * 2..18 + index * 2]
            .copy_from_slice(&((position + 128) as u16 | 0x8000).to_le_bytes());
    }
    bytes.extend_from_slice(&stream);
    bytes
}
