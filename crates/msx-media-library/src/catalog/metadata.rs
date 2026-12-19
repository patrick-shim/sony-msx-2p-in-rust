use super::{DiskNumber, Language};

pub(super) struct Metadata {
    pub title: String,
    pub language: Language,
    pub disk: Option<DiskNumber>,
    pub variant: String,
}

pub(super) fn inspect(filename: &str) -> Metadata {
    let stem = filename.rsplit_once('.').map_or(filename, |(stem, _)| stem);
    let first_meta = stem.find(['(', '[']).unwrap_or(stem.len());
    let title = stem[..first_meta].trim().to_string();
    let mut language = Language::Unknown;
    let mut disk = None;
    let mut variant = String::new();
    let mut cursor = 0;
    while let Some(offset) = stem[cursor..].find(['(', '[']) {
        let start = cursor + offset;
        variant.push_str(&stem[cursor..start]);
        let closing = if stem.as_bytes()[start] == b'(' {
            ')'
        } else {
            ']'
        };
        let Some(end) = stem[start + 1..].find(closing).map(|n| start + 1 + n) else {
            variant.push_str(&stem[start..]);
            cursor = stem.len();
            break;
        };
        let text = &stem[start + 1..end];
        let lower = text.to_lowercase();
        let detected = language_tag(&lower);
        let numbered = parse_disk(&lower);
        if let Some(lang) = detected {
            // Conflicting language tags are not advertised as English.
            if language == Language::Unknown || language == lang {
                language = lang;
            } else {
                language = Language::Other;
            }
            // A translation's version/author is part of its release identity.
            // Only a standalone language tag disappears from the grouping key.
            if lang == Language::Other || !standalone_language(&lower) {
                variant.push_str(&stem[start..=end]);
            }
        } else if let Some(numbered) = numbered {
            disk = Some(numbered);
        } else if !disk_role(&lower) {
            variant.push_str(&stem[start..=end]);
        }
        cursor = end + 1;
    }
    variant.push_str(&stem[cursor..]);
    let variant = variant.split_whitespace().collect::<Vec<_>>().join(" ");
    Metadata {
        title: if title.is_empty() {
            stem.to_string()
        } else {
            title
        },
        language,
        disk,
        variant,
    }
}

fn language_tag(text: &str) -> Option<Language> {
    let tokens: Vec<_> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect();
    if !standalone_language(text)
        && !tokens.iter().any(|word| {
            matches!(
                *word,
                "translation" | "translated" | "version" | "edition" | "by" | "only" | "language"
            )
        })
    {
        return None;
    }
    if tokens.iter().any(|t| matches!(*t, "english" | "en")) {
        Some(Language::English)
    } else if tokens
        .iter()
        .any(|t| matches!(*t, "japanese" | "ja" | "jp"))
    {
        Some(Language::Japanese)
    } else if tokens.iter().any(|t| {
        matches!(
            *t,
            "fr" | "french"
                | "de"
                | "german"
                | "es"
                | "spanish"
                | "pt"
                | "portuguese"
                | "nl"
                | "dutch"
                | "ko"
                | "korean"
                | "ru"
                | "russian"
                | "it"
                | "italian"
                | "arabic"
        )
    }) {
        Some(Language::Other)
    } else {
        None
    }
}

fn standalone_language(text: &str) -> bool {
    matches!(
        text,
        "english"
            | "en"
            | "japanese"
            | "ja"
            | "jp"
            | "fr"
            | "french"
            | "de"
            | "german"
            | "es"
            | "spanish"
            | "pt"
            | "portuguese"
            | "nl"
            | "dutch"
            | "ko"
            | "korean"
            | "ru"
            | "russian"
            | "it"
            | "italian"
            | "arabic"
    )
}

fn parse_disk(text: &str) -> Option<DiskNumber> {
    let words: Vec<_> = text.split_whitespace().collect();
    if words.len() != 4 || words[0] != "disk" || words[2] != "of" {
        return None;
    }
    let number = words[1].parse::<u8>().ok()?;
    let total = words[3].parse::<u8>().ok()?;
    (number > 0 && number <= total && total <= 64).then_some(DiskNumber { number, total })
}

fn disk_role(text: &str) -> bool {
    matches!(
        text,
        "opening disk"
            | "boot disk"
            | "system disk"
            | "program disk"
            | "game disk"
            | "user disk"
            | "data disk"
    ) || ["game disk ", "data disk ", "user disk "]
        .iter()
        .any(|prefix| {
            text.strip_prefix(prefix).is_some_and(|suffix| {
                suffix.len() == 1 && suffix.as_bytes()[0].is_ascii_alphanumeric()
            })
        })
}

pub(super) fn alternative_rank(value: &str) -> u8 {
    let lower = value.to_lowercase();
    if lower.contains("[b]") || lower.contains("[bad") {
        3
    } else if lower.contains("[a]")
        || lower.contains("[a1]")
        || lower.contains("[a2]")
        || lower.contains("[o]")
        || lower.contains("overdump")
    {
        2
    } else if lower.contains("hack") || lower.contains("cheat") {
        1
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tags_and_disk_roles_leave_version_and_alternate_identity_intact() {
        let a = inspect("F-1 Spirit (1988)(Konami)(en)(Disk 1 of 3)(Opening Disk)[a2].zip");
        let b = inspect("F-1 Spirit (1988)(Konami)(en)(Disk 2 of 3)(Game Disk A)[a2].zip");
        assert_eq!(a.variant, b.variant);
        assert!(a.variant.contains("[a2]"));
        assert_eq!(a.title, "F-1 Spirit");
        assert_eq!(
            a.disk,
            Some(DiskNumber {
                number: 1,
                total: 3
            })
        );
    }
    #[test]
    fn publisher_japan_and_translated_without_language_are_unknown() {
        assert_eq!(
            inspect("Game (Telenet Japan)[Translated].zip").language,
            Language::Unknown
        );
        assert_eq!(
            inspect("Game (English Software).zip").language,
            Language::Unknown
        );
        assert_eq!(
            inspect("Game (Japanese Digital Labs).zip").language,
            Language::Unknown
        );
        assert_eq!(
            inspect("Game [Django English Translation v2].zip").language,
            Language::English
        );
        assert_eq!(
            inspect("Game [French Translation v2].zip").language,
            Language::Other
        );
        assert_eq!(
            inspect("Game [Japanese version].zip").language,
            Language::Japanese
        );
        assert_eq!(inspect("Game (Disk 0 of 2).zip").disk, None);
    }
}
