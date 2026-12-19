use crate::{ErrorKind, LibraryError, MachineGeneration, MediaKind, Result};

/// The six user-selected sources. Arbitrary URLs are deliberately not accepted.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Hash)]
pub struct CatalogSource {
    pub machine: MachineGeneration,
    pub kind: MediaKind,
}

impl CatalogSource {
    pub const ALL: [Self; 6] = [
        Self::new(MachineGeneration::Msx, MediaKind::Rom),
        Self::new(MachineGeneration::Msx, MediaKind::Disk),
        Self::new(MachineGeneration::Msx2, MediaKind::Rom),
        Self::new(MachineGeneration::Msx2, MediaKind::Disk),
        Self::new(MachineGeneration::Msx2Plus, MediaKind::Rom),
        Self::new(MachineGeneration::Msx2Plus, MediaKind::Disk),
    ];

    pub const fn new(machine: MachineGeneration, kind: MediaKind) -> Self {
        Self { machine, kind }
    }

    pub const fn directory_url(self) -> &'static str {
        match (self.machine, self.kind) {
            (MachineGeneration::Msx, MediaKind::Rom) => {
                "https://download.file-hunter.com/Games/MSX1/ROM/"
            }
            (MachineGeneration::Msx, MediaKind::Disk) => {
                "https://download.file-hunter.com/Games/MSX1/DSK/"
            }
            (MachineGeneration::Msx2, MediaKind::Rom) => {
                "https://download.file-hunter.com/Games/MSX2/ROM/"
            }
            (MachineGeneration::Msx2, MediaKind::Disk) => {
                "https://download.file-hunter.com/Games/MSX2/DSK/"
            }
            (MachineGeneration::Msx2Plus, MediaKind::Rom) => {
                "https://download.file-hunter.com/Games/MSX2%2B/ROM/"
            }
            (MachineGeneration::Msx2Plus, MediaKind::Disk) => {
                "https://download.file-hunter.com/Games/MSX2%2B/DSK/"
            }
        }
    }

    pub fn download_url(self, filename: &str) -> Result<String> {
        validate_filename(filename)?;
        Ok(format!(
            "{}{}",
            self.directory_url(),
            encode_segment(filename)
        ))
    }

    pub(crate) fn filename_from_href(self, href: &str) -> Result<String> {
        let href = decode_entities(href);
        let relative = if href.starts_with("https://") {
            // Only an exact source path may precede the one filename segment.
            let raw_plus_base = self.directory_url().replace("%2B", "+");
            href.strip_prefix(self.directory_url())
                .or_else(|| href.strip_prefix(&raw_plus_base))
                .ok_or_else(|| invalid_source("Link leaves the selected catalog directory"))?
        } else {
            &href
        };
        if relative.contains(['/', '\\', '?', '#', ':']) {
            return Err(invalid_source("Catalog links must name one direct file"));
        }
        let filename = percent_decode(relative)?;
        validate_filename(&filename)?;
        Ok(filename)
    }
}

pub(crate) fn validate_filename(filename: &str) -> Result<()> {
    if filename.is_empty()
        || filename.len() > 1024
        || filename.trim() != filename
        || filename.contains(['/', '\\'])
        || filename.chars().any(char::is_control)
        || matches!(filename, "." | "..")
    {
        return Err(invalid_source("Invalid catalog filename"));
    }
    let extension = filename.rsplit('.').next().unwrap_or_default();
    if !["zip", "rom", "dsk"]
        .iter()
        .any(|s| extension.eq_ignore_ascii_case(s))
    {
        return Err(invalid_source(
            "Only ZIP, ROM and DSK media links are accepted",
        ));
    }
    Ok(())
}

fn invalid_source(message: &str) -> LibraryError {
    LibraryError::new(ErrorKind::InvalidSource, message)
}

fn encode_segment(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(b >> 4)]));
            out.push(char::from(HEX[usize::from(b & 15)]));
        }
    }
    out
}

fn percent_decode(value: &str) -> Result<String> {
    let mut bytes = Vec::with_capacity(value.len());
    let mut i = 0;
    let input = value.as_bytes();
    while i < input.len() {
        if input[i] == b'%' {
            let hex = input
                .get(i + 1..i + 3)
                .ok_or_else(|| invalid_source("Truncated URL escape"))?;
            let digit = |v: u8| char::from(v).to_digit(16).map(|v| v as u8);
            let hi = digit(hex[0]).ok_or_else(|| invalid_source("Invalid URL escape"))?;
            let lo = digit(hex[1]).ok_or_else(|| invalid_source("Invalid URL escape"))?;
            bytes.push((hi << 4) | lo);
            i += 3;
        } else {
            bytes.push(input[i]);
            i += 1;
        }
    }
    String::from_utf8(bytes).map_err(|_| invalid_source("Catalog URL is not UTF-8"))
}

pub(crate) fn decode_entities(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let Some(end) = rest.find(';').filter(|end| *end <= 12) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let entity = &rest[1..end];
        let replacement = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ => entity
                .strip_prefix("#x")
                .or_else(|| entity.strip_prefix("#X"))
                .and_then(|n| u32::from_str_radix(n, 16).ok())
                .and_then(char::from_u32)
                .or_else(|| {
                    entity
                        .strip_prefix('#')
                        .and_then(|n| n.parse().ok())
                        .and_then(char::from_u32)
                }),
        };
        if let Some(c) = replacement {
            out.push(c);
        } else {
            out.push_str(&rest[..=end]);
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_paths_are_fixed_and_plus_is_not_form_space() {
        assert_eq!(
            CatalogSource::ALL[4]
                .filename_from_href("Game+2%20%26%20Me.zip")
                .unwrap(),
            "Game+2 & Me.zip"
        );
        assert!(
            CatalogSource::ALL[4]
                .download_url("A+B.zip")
                .unwrap()
                .contains("/MSX2%2B/ROM/A%2BB.zip")
        );
        assert_eq!(
            CatalogSource::ALL[0].directory_url(),
            "https://download.file-hunter.com/Games/MSX1/ROM/"
        );
    }
    #[test]
    fn foreign_links_traversal_query_and_controls_are_rejected() {
        for href in [
            "../bad.zip",
            "%2e%2e%2fsecret.zip",
            "https://evil.invalid/a.zip",
            "//evil/a.zip",
            "x.zip?q=1",
            "x.zip#z",
            "bad%00.zip",
            "a%5cb.zip",
            "javascript:bad.zip",
            "https://download.file-hunter.com:443/Games/MSX1/ROM/x.zip",
        ] {
            assert!(
                CatalogSource::ALL[0].filename_from_href(href).is_err(),
                "{href}"
            );
        }
    }
    #[test]
    fn html_and_utf8_url_names_decode_without_changing_identity() {
        let source = CatalogSource::ALL[0];
        let name = source
            .filename_from_href("T%26E%20Soft%20%5Bfr%5D%20Ragnar%C3%B6k&#39;s.zip")
            .unwrap();
        assert_eq!(name, "T&E Soft [fr] Ragnarök's.zip");
        assert_eq!(
            source
                .filename_from_href(&source.download_url(&name).unwrap())
                .unwrap(),
            name
        );
    }
}
