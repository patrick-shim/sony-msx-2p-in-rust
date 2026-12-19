//! Public Yamaha M1..M5 encodings, shared by display and command clients.
//! YJK is a display encoding overlay; it does not change command coordinates.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayMode {
    Text1,
    Text2,
    Multicolor,
    Graphic1,
    Graphic2,
    Graphic3,
    Graphic4,
    Graphic5,
    Graphic6,
    Graphic7,
    Invalid,
}

pub const fn mode_base(registers: &[u8; 64]) -> u8 {
    ((registers[0] & 14) << 1) | ((registers[1] & 8) >> 2) | ((registers[1] & 16) >> 4)
}

impl DisplayMode {
    pub const fn decode(registers: &[u8; 64]) -> Self {
        match mode_base(registers) {
            0 => Self::Graphic1,
            1 => Self::Text1,
            2 => Self::Multicolor,
            4 => Self::Graphic2,
            8 => Self::Graphic3,
            9 => Self::Text2,
            12 => Self::Graphic4,
            16 => Self::Graphic5,
            20 => Self::Graphic6,
            28 => Self::Graphic7,
            _ => Self::Invalid,
        }
    }

    /// Full active canvas. Text content occupies the central 240/480 dots.
    pub const fn width(self) -> usize {
        match self {
            Self::Text2 | Self::Graphic5 | Self::Graphic6 => 512,
            _ => 256,
        }
    }

    pub const fn is_bitmap(self) -> bool {
        matches!(
            self,
            Self::Graphic4 | Self::Graphic5 | Self::Graphic6 | Self::Graphic7
        )
    }

    pub const fn planar(self) -> bool {
        matches!(self, Self::Graphic6 | Self::Graphic7)
    }

    pub const fn bits_per_pixel(self) -> Option<u8> {
        match self {
            Self::Graphic4 | Self::Graphic6 => Some(4),
            Self::Graphic5 => Some(2),
            Self::Graphic7 => Some(8),
            _ => None,
        }
    }

    pub const fn bytes_per_line(self) -> Option<usize> {
        match self {
            Self::Graphic4 | Self::Graphic5 => Some(128),
            Self::Graphic6 | Self::Graphic7 => Some(256),
            _ => None,
        }
    }

    pub const fn page_bytes(self) -> Option<usize> {
        match self.bytes_per_line() {
            Some(stride) => Some(stride * 256),
            None => None,
        }
    }

    pub const fn sprite_mode(self) -> u8 {
        match self {
            Self::Graphic1 | Self::Graphic2 | Self::Multicolor => 1,
            Self::Graphic3 | Self::Graphic4 | Self::Graphic5 | Self::Graphic6 | Self::Graphic7 => 2,
            _ => 0,
        }
    }
}

pub const fn yjk_enabled(registers: &[u8; 64]) -> bool {
    DisplayMode::decode(registers).planar() && registers[25] & 8 != 0
}

pub const fn display_width(registers: &[u8; 64]) -> usize {
    if yjk_enabled(registers) {
        256
    } else {
        DisplayMode::decode(registers).width()
    }
}

pub const fn display_height(registers: &[u8; 64]) -> usize {
    if registers[9] & 128 != 0 { 212 } else { 192 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mode_bit_combination_is_decoded_without_irq_or_sprite_bit_interference() {
        let expected = [
            (0, DisplayMode::Graphic1),
            (1, DisplayMode::Text1),
            (2, DisplayMode::Multicolor),
            (4, DisplayMode::Graphic2),
            (8, DisplayMode::Graphic3),
            (9, DisplayMode::Text2),
            (12, DisplayMode::Graphic4),
            (16, DisplayMode::Graphic5),
            (20, DisplayMode::Graphic6),
            (28, DisplayMode::Graphic7),
        ];
        for bits in 0..32u8 {
            let mut registers = [0; 64];
            registers[0] = ((bits >> 1) & 14) | 0x71;
            registers[1] = ((bits & 1) << 4) | ((bits & 2) << 2) | 0x67;
            registers[9] = 0xff;
            registers[25] = 0x18;
            assert_eq!(mode_base(&registers), bits);
            let mode = expected
                .iter()
                .find(|(code, _)| *code == bits)
                .map(|(_, mode)| *mode)
                .unwrap_or(DisplayMode::Invalid);
            assert_eq!(DisplayMode::decode(&registers), mode);
        }
    }

    #[test]
    fn bitmap_layout_and_yjk_overlay_keep_command_and_display_widths_separate() {
        for (mode, width, bpp, bytes, planar) in [
            (DisplayMode::Graphic4, 256, 4, 128, false),
            (DisplayMode::Graphic5, 512, 2, 128, false),
            (DisplayMode::Graphic6, 512, 4, 256, true),
            (DisplayMode::Graphic7, 256, 8, 256, true),
        ] {
            assert_eq!(mode.width(), width);
            assert_eq!(mode.bits_per_pixel(), Some(bpp));
            assert_eq!(mode.bytes_per_line(), Some(bytes));
            assert_eq!(mode.page_bytes(), Some(bytes * 256));
            assert_eq!(mode.planar(), planar);
        }
        let mut registers = [0; 64];
        registers[0] = 10;
        registers[25] = 8;
        assert_eq!(DisplayMode::decode(&registers), DisplayMode::Graphic6);
        assert_eq!(display_width(&registers), 256);
        assert_eq!(DisplayMode::decode(&registers).width(), 512);
    }
}
