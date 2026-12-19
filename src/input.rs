//! Text injection through real active-low keyboard switches, never BIOS patches.
use crate::devices::ppi::Keyboard;
use std::io;

#[derive(Default)]
pub struct Keystroke {
    row: u8,
    column: u8,
    shift: bool,
}
impl Keystroke {
    /// Hosts may allow guest work to finish between submitted command lines.
    /// This observes the key description, never guest RAM or BIOS state.
    pub fn is_enter(&self) -> bool {
        self.row == 7 && self.column == 7
    }
    pub fn set(&self, keyboard: &mut Keyboard, pressed: bool) {
        keyboard.set_key(self.row, self.column, pressed);
        if self.shift {
            keyboard.set_key(6, 0, pressed);
        }
    }
}

pub fn encode(text: &str) -> io::Result<Vec<Keystroke>> {
    // Clipboard text commonly uses CRLF. One logical line ending must press
    // RETURN once, and a paste which already ends in RETURN needs no extra one.
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let append_return = !normalized.ends_with('\n');
    normalized
        .chars()
        .chain(append_return.then_some('\r'))
        .map(|character| {
            let (row, column, shift) = match character {
                '0'..='7' => (0, character as u8 - b'0', false),
                '8'..='9' => (1, character as u8 - b'8', false),
                'a'..='z' | 'A'..='Z' => {
                    let offset = character.to_ascii_uppercase() as u8 - b'A' + 6;
                    // Letter keys use the BIOS's current CAPS/SHIFT state. BASIC
                    // accepts either case; host case does not alter CAPS state.
                    (2 + offset / 8, offset % 8, false)
                }
                ' ' => (8, 0, false),
                '\r' | '\n' => (7, 7, false),
                '+' => (1, 7, true),
                '-' => (1, 2, false),
                '*' => (2, 0, true),
                '/' => (2, 4, false),
                '=' => (1, 2, true),
                ':' => (2, 0, false),
                ';' => (1, 7, false),
                ',' => (2, 2, false),
                '.' => (2, 3, false),
                '"' => (0, 2, true),
                '#' => (0, 3, true),
                '(' => (1, 0, true),
                ')' => (1, 1, true),
                '!' => (0, 1, true),
                '$' => (0, 4, true),
                '%' => (0, 5, true),
                '&' => (0, 6, true),
                '\'' => (0, 7, true),
                '^' => (1, 3, false),
                '~' => (1, 3, true),
                '\\' => (1, 4, false),
                '|' => (1, 4, true),
                '@' => (1, 5, false),
                '`' => (1, 5, true),
                '[' => (1, 6, false),
                '{' => (1, 6, true),
                ']' => (2, 1, false),
                '}' => (2, 1, true),
                '<' => (2, 2, true),
                '>' => (2, 3, true),
                '?' => (2, 4, true),
                '_' => (2, 5, true),
                _ => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("keyboard text does not support {character:?}"),
                    ));
                }
            };
            Ok(Keystroke { row, column, shift })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_printable_ascii_symbol_has_a_japanese_matrix_chord() {
        for byte in 32u8..=126 {
            let strokes = encode(&char::from(byte).to_string()).unwrap();
            assert_eq!(strokes.len(), 2);
            let key = &strokes[0];
            assert!(key.row < 9 && key.column < 8);
        }
        assert!(encode("漢字").is_err());
    }
    #[test]
    fn hexadecimal_basic_operators_comments_and_jis_punctuation_are_distinct() {
        let keys = encode("&HFF_'[]\\@^~|`{}<>?").unwrap();
        let expected = [
            (0, 6, true),
            (3, 5, false),
            (3, 3, false),
            (3, 3, false),
            (2, 5, true),
            (0, 7, true),
            (1, 6, false),
            (2, 1, false),
            (1, 4, false),
            (1, 5, false),
            (1, 3, false),
            (1, 3, true),
            (1, 4, true),
            (1, 5, true),
            (1, 6, true),
            (2, 1, true),
            (2, 2, true),
            (2, 3, true),
            (2, 4, true),
        ];
        for (key, expected) in keys.iter().zip(expected) {
            assert_eq!((key.row, key.column, key.shift), expected);
        }
    }
    #[test]
    fn clipboard_line_endings_do_not_inject_duplicate_empty_commands() {
        let strokes = encode("PRINT 1\r\nPRINT 2\r\n").unwrap();
        assert_eq!(strokes.iter().filter(|key| key.is_enter()).count(), 2);
        assert_eq!(
            encode("PRINT 1")
                .unwrap()
                .iter()
                .filter(|key| key.is_enter())
                .count(),
            1
        );
    }
}

mod state;
