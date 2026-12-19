use serde::{Deserialize, Serialize};

/// ANSI color palette (16 colors)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AnsiColor {
    Black,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
    White,
    BrightBlack,
    BrightRed,
    BrightGreen,
    BrightYellow,
    BrightBlue,
    BrightMagenta,
    BrightCyan,
    BrightWhite,
}

impl AnsiColor {
    /// Convert to RGB color
    pub fn to_rgb(&self) -> (u8, u8, u8) {
        match self {
            AnsiColor::Black => (0, 0, 0),
            AnsiColor::Red => (205, 49, 49),
            AnsiColor::Green => (13, 188, 121),
            AnsiColor::Yellow => (229, 229, 16),
            AnsiColor::Blue => (104, 104, 233),
            AnsiColor::Magenta => (188, 63, 188),
            AnsiColor::Cyan => (17, 168, 205),
            AnsiColor::White => (229, 229, 229),
            AnsiColor::BrightBlack => (102, 102, 102),
            AnsiColor::BrightRed => (241, 76, 76),
            AnsiColor::BrightGreen => (35, 209, 139),
            AnsiColor::BrightYellow => (245, 245, 67),
            AnsiColor::BrightBlue => (104, 104, 251),
            AnsiColor::BrightMagenta => (194, 82, 194),
            AnsiColor::BrightCyan => (51, 187, 200),
            AnsiColor::BrightWhite => (235, 235, 235),
        }
    }

    /// Get color index (0-15)
    pub fn index(&self) -> u8 {
        match self {
            AnsiColor::Black => 0,
            AnsiColor::Red => 1,
            AnsiColor::Green => 2,
            AnsiColor::Yellow => 3,
            AnsiColor::Blue => 4,
            AnsiColor::Magenta => 5,
            AnsiColor::Cyan => 6,
            AnsiColor::White => 7,
            AnsiColor::BrightBlack => 8,
            AnsiColor::BrightRed => 9,
            AnsiColor::BrightGreen => 10,
            AnsiColor::BrightYellow => 11,
            AnsiColor::BrightBlue => 12,
            AnsiColor::BrightMagenta => 13,
            AnsiColor::BrightCyan => 14,
            AnsiColor::BrightWhite => 15,
        }
    }

    /// Create from index (0-15)
    pub fn from_index(index: u8) -> Option<Self> {
        match index {
            0 => Some(AnsiColor::Black),
            1 => Some(AnsiColor::Red),
            2 => Some(AnsiColor::Green),
            3 => Some(AnsiColor::Yellow),
            4 => Some(AnsiColor::Blue),
            5 => Some(AnsiColor::Magenta),
            6 => Some(AnsiColor::Cyan),
            7 => Some(AnsiColor::White),
            8 => Some(AnsiColor::BrightBlack),
            9 => Some(AnsiColor::BrightRed),
            10 => Some(AnsiColor::BrightGreen),
            11 => Some(AnsiColor::BrightYellow),
            12 => Some(AnsiColor::BrightBlue),
            13 => Some(AnsiColor::BrightMagenta),
            14 => Some(AnsiColor::BrightCyan),
            15 => Some(AnsiColor::BrightWhite),
            _ => None,
        }
    }
}

/// 256-color palette support
pub struct Color256;

impl Color256 {
    /// Convert 256-color index to RGB
    ///
    /// Color ranges:
    /// - 0-15: ANSI colors (see AnsiColor)
    /// - 16-231: 6x6x6 color cube (216 colors)
    /// - 232-255: Grayscale (24 colors)
    pub fn to_rgb(index: u8) -> (u8, u8, u8) {
        match index {
            0..=15 => {
                AnsiColor::from_index(index)
                    .map(|c| c.to_rgb())
                    .unwrap_or((0, 0, 0))
            }
            16..=231 => {
                // 6x6x6 color cube
                let idx = index - 16;
                let r = idx / 36;
                let g = (idx % 36) / 6;
                let b = idx % 6;

                let r = if r == 0 { 0 } else { 55 + r * 40 };
                let g = if g == 0 { 0 } else { 55 + g * 40 };
                let b = if b == 0 { 0 } else { 55 + b * 40 };

                (r, g, b)
            }
            232..=255 => {
                // Grayscale ramp
                let gray = 8 + (index - 232) * 10;
                (gray, gray, gray)
            }
        }
    }
}

/// True color (24-bit RGB) support
pub struct TrueColor;

impl TrueColor {
    /// Convert RGB to hex string
    pub fn to_hex(r: u8, g: u8, b: u8) -> String {
        format!("#{:02x}{:02x}{:02x}", r, g, b)
    }

    /// Parse hex string to RGB
    pub fn from_hex(hex: &str) -> Option<(u8, u8, u8)> {
        let hex = hex.trim_start_matches('#');
        if hex.len() != 6 {
            return None;
        }

        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;

        Some((r, g, b))
    }
}

/// Color conversion utilities
pub struct ColorConverter;

impl ColorConverter {
    /// Convert any color representation to RGB
    pub fn to_rgb(color: &ColorValue) -> (u8, u8, u8) {
        match color {
            ColorValue::Ansi(ansi) => ansi.to_rgb(),
            ColorValue::Indexed(index) => Color256::to_rgb(*index),
            ColorValue::Rgb(r, g, b) => (*r, *g, *b),
            ColorValue::Default => (255, 255, 255), // Default to white
        }
    }

    /// Convert RGB to nearest ANSI color
    pub fn rgb_to_ansi(r: u8, g: u8, b: u8) -> AnsiColor {
        // Simple nearest-color algorithm
        let mut min_distance = u32::MAX;
        let mut nearest = AnsiColor::Black;

        for ansi in [
            AnsiColor::Black,
            AnsiColor::Red,
            AnsiColor::Green,
            AnsiColor::Yellow,
            AnsiColor::Blue,
            AnsiColor::Magenta,
            AnsiColor::Cyan,
            AnsiColor::White,
            AnsiColor::BrightBlack,
            AnsiColor::BrightRed,
            AnsiColor::BrightGreen,
            AnsiColor::BrightYellow,
            AnsiColor::BrightBlue,
            AnsiColor::BrightMagenta,
            AnsiColor::BrightCyan,
            AnsiColor::BrightWhite,
        ] {
            let (ar, ag, ab) = ansi.to_rgb();
            let distance = ((r as i32 - ar as i32).pow(2)
                + (g as i32 - ag as i32).pow(2)
                + (b as i32 - ab as i32).pow(2)) as u32;

            if distance < min_distance {
                min_distance = distance;
                nearest = ansi;
            }
        }

        nearest
    }
}

/// Color value enum (unified representation)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColorValue {
    Ansi(AnsiColor),
    Indexed(u8),
    Rgb(u8, u8, u8),
    Default,
}

impl Default for ColorValue {
    fn default() -> Self {
        Self::Default
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ansi_color_to_rgb() {
        assert_eq!(AnsiColor::Black.to_rgb(), (0, 0, 0));
        assert_eq!(AnsiColor::White.to_rgb(), (229, 229, 229));
        assert_eq!(AnsiColor::BrightRed.to_rgb(), (241, 76, 76));
    }

    #[test]
    fn test_ansi_color_index() {
        assert_eq!(AnsiColor::Black.index(), 0);
        assert_eq!(AnsiColor::Red.index(), 1);
        assert_eq!(AnsiColor::BrightWhite.index(), 15);
    }

    #[test]
    fn test_ansi_color_from_index() {
        assert_eq!(AnsiColor::from_index(0), Some(AnsiColor::Black));
        assert_eq!(AnsiColor::from_index(1), Some(AnsiColor::Red));
        assert_eq!(AnsiColor::from_index(15), Some(AnsiColor::BrightWhite));
        assert_eq!(AnsiColor::from_index(16), None);
    }

    #[test]
    fn test_256_color_ansi_range() {
        // Colors 0-15 should match ANSI colors
        assert_eq!(Color256::to_rgb(0), (0, 0, 0));
        assert_eq!(Color256::to_rgb(1), (205, 49, 49));
    }

    #[test]
    fn test_256_color_cube() {
        // Color 16 should be (0, 0, 0) in the cube
        assert_eq!(Color256::to_rgb(16), (0, 0, 0));

        // Color 231 should be (255, 255, 255) in the cube
        assert_eq!(Color256::to_rgb(231), (255, 255, 255));
    }

    #[test]
    fn test_256_color_grayscale() {
        // Color 232 should be (8, 8, 8)
        assert_eq!(Color256::to_rgb(232), (8, 8, 8));

        // Color 255 should be (238, 238, 238)
        assert_eq!(Color256::to_rgb(255), (238, 238, 238));
    }

    #[test]
    fn test_true_color_hex() {
        assert_eq!(TrueColor::to_hex(255, 128, 0), "#ff8000");
        assert_eq!(TrueColor::from_hex("#ff8000"), Some((255, 128, 0)));
        assert_eq!(TrueColor::from_hex("ff8000"), Some((255, 128, 0)));
    }

    #[test]
    fn test_color_converter() {
        let ansi = ColorValue::Ansi(AnsiColor::Red);
        assert_eq!(ColorConverter::to_rgb(&ansi), (205, 49, 49));

        let indexed = ColorValue::Indexed(196);
        let rgb = ColorConverter::to_rgb(&indexed);
        assert!(rgb.0 > 200); // Should be reddish

        let rgb_color = ColorValue::Rgb(255, 128, 0);
        assert_eq!(ColorConverter::to_rgb(&rgb_color), (255, 128, 0));
    }

    #[test]
    fn test_rgb_to_ansi() {
        // Pure red should map to Red or BrightRed
        let ansi = ColorConverter::rgb_to_ansi(255, 0, 0);
        assert!(matches!(ansi, AnsiColor::Red | AnsiColor::BrightRed));

        // Pure black should map to Black
        let ansi = ColorConverter::rgb_to_ansi(0, 0, 0);
        assert_eq!(ansi, AnsiColor::Black);
    }
}