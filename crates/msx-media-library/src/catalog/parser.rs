use std::collections::BTreeSet;

use super::CatalogEntry;
use crate::source::decode_entities;
use crate::{CatalogSource, ErrorKind, LibraryError, Result};

pub const MAX_LISTING_BYTES: usize = 8 * 1024 * 1024;
const MAX_ENTRIES: usize = 25_000;

/// Parse only the filename anchors inside File-Hunter's listing table.
/// Other navigation, Run buttons, scripts and foreign links are never followed.
pub fn parse_listing(source: CatalogSource, html: &str) -> Result<Vec<CatalogEntry>> {
    if html.len() > MAX_LISTING_BYTES {
        return Err(LibraryError::new(
            ErrorKind::LimitExceeded,
            "Catalog listing exceeds 8 MiB",
        ));
    }
    let lower = html.to_ascii_lowercase();
    let table_start = lower.find("<table").ok_or_else(|| {
        LibraryError::new(
            ErrorKind::InvalidSource,
            "Response does not contain a catalog table",
        )
    })?;
    let table_end = lower[table_start..]
        .find("</table>")
        .map(|n| table_start + n)
        .ok_or_else(|| {
            LibraryError::new(ErrorKind::InvalidSource, "Catalog table is incomplete")
        })?;
    let mut entries = Vec::new();
    let mut seen = BTreeSet::new();
    let mut cursor = table_start;
    while let Some(start) = lower[cursor..table_end].find("<tr").map(|n| cursor + n) {
        let Some(end) = lower[start..table_end].find("</tr>").map(|n| start + n) else {
            break;
        };
        let row = &html[start..end];
        if let Some(href) = anchor_href(row)
            && let Ok(filename) = source.filename_from_href(href)
            && seen.insert(filename.clone())
        {
            let mut entry = CatalogEntry::from_filename(source, &filename)?;
            entry.estimated_bytes = row_cells(row).get(1).and_then(|s| parse_size(s));
            entries.push(entry);
            if entries.len() > MAX_ENTRIES {
                return Err(LibraryError::new(
                    ErrorKind::LimitExceeded,
                    "Catalog has too many entries",
                ));
            }
        }
        cursor = end + 5;
    }
    entries.sort_by(|a, b| {
        a.filename
            .to_lowercase()
            .cmp(&b.filename.to_lowercase())
            .then_with(|| a.filename.cmp(&b.filename))
    });
    Ok(entries)
}

fn anchor_href(row: &str) -> Option<&str> {
    let lower = row.to_ascii_lowercase();
    let at = lower.find("<a ")?;
    let end = lower[at..].find('>')? + at;
    let tag = &row[at..end];
    let lower_tag = tag.to_ascii_lowercase();
    let href = lower_tag.find("href")?;
    // Accept whitespace around =, quoted or unquoted values.
    let rest = tag[href + 4..].trim_start().strip_prefix('=')?.trim_start();
    if rest.starts_with(['"', '\'']) {
        let quote = rest.chars().next()?;
        let rest = &rest[1..];
        Some(&rest[..rest.find(quote)?])
    } else {
        Some(rest.split_whitespace().next()?)
    }
}

fn row_cells(row: &str) -> Vec<String> {
    let lower = row.to_ascii_lowercase();
    let mut cells = Vec::new();
    let mut cursor = 0;
    while let Some(at) = lower[cursor..].find("<td").map(|n| cursor + n) {
        let Some(start) = lower[at..].find('>').map(|n| at + n + 1) else {
            break;
        };
        let Some(end) = lower[start..].find("</td>").map(|n| start + n) else {
            break;
        };
        let mut text = String::new();
        let mut in_tag = false;
        for c in row[start..end].chars() {
            match c {
                '<' => in_tag = true,
                '>' => in_tag = false,
                _ if !in_tag => text.push(c),
                _ => {}
            }
        }
        cells.push(decode_entities(text.trim()));
        cursor = end + 5;
    }
    cells
}

fn parse_size(text: &str) -> Option<u64> {
    let mut words = text.split_whitespace();
    let number = words.next()?.replace(',', "");
    let unit = words.next().unwrap_or("B").to_ascii_uppercase();
    let multiplier = match unit.as_str() {
        "B" | "BYTES" => 1_u64,
        "KB" | "KIB" => 1024,
        "MB" | "MIB" => 1024 * 1024,
        "GB" | "GIB" => 1024 * 1024 * 1024,
        _ => return None,
    };
    // Listing sizes are approximate. Avoid float casts and overflow on remote input.
    let (whole, fraction) = number.split_once('.').unwrap_or((&number, ""));
    if !whole.bytes().all(|b| b.is_ascii_digit()) || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let whole = whole.parse::<u64>().ok()?.checked_mul(multiplier)?;
    let fraction = &fraction[..fraction.len().min(3)];
    let fractional = if fraction.is_empty() {
        0
    } else {
        fraction.parse::<u64>().ok()?.checked_mul(multiplier)? / 10_u64.pow(fraction.len() as u32)
    };
    whole.checked_add(fractional)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actual_listing_shape_handles_case_entities_runs_and_navigation() {
        let html = r#"<a href="outside.zip">not listing</a><table class="listing"><tr><td>Name</td><td>Size</td></tr><TR><TD><A HREF="../">../</A></TD><TD>-</TD></TR><TR><TD><A HREF="T%26E%20Soft&#39;s%20(en).zip">T&amp;E Soft&#39;s (en).zip</A><button>Run</button></TD><TD>1.50 MB</TD><TD>application/zip</TD></TR><tr><td><a href='https://evil.invalid/fake.zip'>bad</a></td></tr><tr><td><a href="T%26E%20Soft&#39;s%20(en).zip">duplicate</a></td></tr></table>"#;
        let entries = parse_listing(CatalogSource::ALL[0], html).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].filename, "T&E Soft's (en).zip");
        assert_eq!(entries[0].estimated_bytes, Some(1_572_864));
    }
    #[test]
    fn error_pages_truncation_and_unbounded_input_fail_explicitly() {
        assert!(parse_listing(CatalogSource::ALL[0], "<h1>blocked</h1>").is_err());
        assert!(parse_listing(CatalogSource::ALL[0], "<table><tr>").is_err());
        assert!(parse_listing(CatalogSource::ALL[0], &"x".repeat(MAX_LISTING_BYTES + 1)).is_err());
        assert_eq!(parse_size("18446744073709551615 MB"), None);
        assert_eq!(parse_size("1.éé MB"), None);
    }
}
