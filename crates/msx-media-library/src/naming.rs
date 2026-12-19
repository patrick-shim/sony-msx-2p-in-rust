//! Portable names retain readable identity; provenance retains exact spelling.
use crate::{ErrorKind, LibraryError, Result};
use std::cmp::Ordering;

pub(crate) fn validate_member(path: &str, directory: bool) -> Result<()> {
    let name = if directory {
        path.strip_suffix('/').unwrap_or(path)
    } else {
        path
    };
    if name.is_empty() || name.len() > 1024 || name.starts_with('/') || name.contains('\\') {
        return Err(invalid(path));
    }
    for part in name.split('/') {
        if part.is_empty()
            || matches!(part, "." | "..")
            || part.ends_with(['.', ' '])
            || part
                .chars()
                .any(|c| c.is_control() || matches!(c, ':' | '<' | '>' | '"' | '|' | '?' | '*'))
        {
            return Err(invalid(path));
        }
        let device = part
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_matches(' ')
            .to_uppercase();
        if matches!(
            device.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
        ) || ["COM", "LPT"].iter().any(|prefix| {
            device.strip_prefix(prefix).is_some_and(|suffix| {
                matches!(
                    suffix,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        }) {
            return Err(invalid(path));
        }
    }
    Ok(())
}

fn invalid(path: &str) -> LibraryError {
    LibraryError::new(
        ErrorKind::InvalidArchive,
        format!("Archive has an unsafe or nonportable member name: {path:?}"),
    )
}

pub(crate) fn slug(value: &str, maximum: usize) -> String {
    let mut result = String::new();
    let mut separator = false;
    for c in value.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            if separator && !result.is_empty() {
                result.push('-');
            }
            separator = false;
            if result.len() + c.len_utf8() > maximum {
                break;
            }
            result.push(c);
        } else {
            separator = true;
        }
    }
    result.trim_end_matches('-').to_owned()
}

pub(crate) fn media_filename(original: &str, digest: &str) -> String {
    let leaf = original.rsplit('/').next().unwrap_or(original);
    let (stem, extension) = leaf.rsplit_once('.').unwrap_or((leaf, "rom"));
    let stem = slug(stem, 110);
    format!(
        "{}--{}.{}",
        if stem.is_empty() { "media" } else { &stem },
        &digest[..12],
        extension.to_ascii_lowercase()
    )
}

pub(crate) fn natural_cmp(left: &str, right: &str) -> Ordering {
    let (left, right) = (left.to_lowercase(), right.to_lowercase());
    let (mut a, mut b) = (left.as_bytes(), right.as_bytes());
    while !a.is_empty() && !b.is_empty() {
        if a[0].is_ascii_digit() && b[0].is_ascii_digit() {
            let an = a.iter().take_while(|c| c.is_ascii_digit()).count();
            let bn = b.iter().take_while(|c| c.is_ascii_digit()).count();
            let av = a[..an]
                .iter()
                .position(|&c| c != b'0')
                .map_or(&a[an..an], |i| &a[i..an]);
            let bv = b[..bn]
                .iter()
                .position(|&c| c != b'0')
                .map_or(&b[bn..bn], |i| &b[i..bn]);
            let order = av.len().cmp(&bv.len()).then_with(|| av.cmp(bv));
            if order != Ordering::Equal {
                return order;
            }
            a = &a[an..];
            b = &b[bn..];
        } else {
            let order = a[0].cmp(&b[0]);
            if order != Ordering::Equal {
                return order;
            }
            a = &a[1..];
            b = &b[1..];
        }
    }
    a.len().cmp(&b.len()).then_with(|| left.cmp(&right))
}
