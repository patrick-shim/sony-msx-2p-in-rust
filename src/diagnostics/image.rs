//! Minimal RGB PNG output using stored DEFLATE blocks. No native image library,
//! build script, or nondeterministic metadata is needed for framebuffer dumps.
use std::io::{self, Write};

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}
fn chunk(writer: &mut impl Write, kind: &[u8; 4], bytes: &[u8]) -> io::Result<()> {
    writer.write_all(&(bytes.len() as u32).to_be_bytes())?;
    writer.write_all(kind)?;
    writer.write_all(bytes)?;
    let mut checked = Vec::with_capacity(4 + bytes.len());
    checked.extend_from_slice(kind);
    checked.extend_from_slice(bytes);
    writer.write_all(&crc32(&checked).to_be_bytes())
}

pub fn write_png(
    writer: &mut impl Write,
    width: usize,
    height: usize,
    rgb: &[u8],
) -> io::Result<()> {
    let length = width.checked_mul(height).and_then(|n| n.checked_mul(3));
    if width == 0
        || height == 0
        || width > u32::MAX as usize
        || height > u32::MAX as usize
        || length != Some(rgb.len())
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid RGB framebuffer dimensions",
        ));
    }
    let stride = width * 3;
    let mut scanlines = Vec::with_capacity(rgb.len() + height);
    for row in rgb.chunks_exact(stride) {
        scanlines.push(0);
        scanlines.extend_from_slice(row);
    }
    let mut zlib = vec![0x78, 0x01];
    let blocks = scanlines.chunks(65535);
    let count = blocks.len();
    for (index, block) in blocks.enumerate() {
        zlib.push(u8::from(index + 1 == count));
        let length = block.len() as u16;
        zlib.extend_from_slice(&length.to_le_bytes());
        zlib.extend_from_slice(&(!length).to_le_bytes());
        zlib.extend_from_slice(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for byte in &scanlines {
        a = (a + u32::from(*byte)) % 65521;
        b = (b + a) % 65521;
    }
    zlib.extend_from_slice(&((b << 16) | a).to_be_bytes());
    writer.write_all(b"\x89PNG\r\n\x1a\n")?;
    let mut header = Vec::with_capacity(13);
    header.extend_from_slice(&(width as u32).to_be_bytes());
    header.extend_from_slice(&(height as u32).to_be_bytes());
    header.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(writer, b"IHDR", &header)?;
    chunk(writer, b"IDAT", &zlib)?;
    chunk(writer, b"IEND", &[])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn png_has_standard_signature_dimensions_and_crc() {
        assert_eq!(crc32(b"123456789"), 0xcbf43926);
        let mut bytes = Vec::new();
        write_png(&mut bytes, 2, 1, &[255, 0, 0, 0, 0, 255]).unwrap();
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(&bytes[16..24], &[0, 0, 0, 2, 0, 0, 0, 1]);
        assert!(write_png(&mut Vec::new(), 2, 1, &[0; 3]).is_err());
    }
}
