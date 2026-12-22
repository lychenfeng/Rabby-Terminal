use serde::{Deserialize, Serialize};

/// ANSI color scheme for terminal
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ColorScheme {
    pub name: String,
    pub foreground: Rgb,
    pub background: Rgb,
    pub cursor: Rgb,
    pub colors: [Rgb; 16], // ANSI 16 colors
}

/// RGB color
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub fn from_hex(hex: &str) -> Option<Self> {
        let hex = hex.trim_start_matches('#');
        if hex.len() != 6 {
            return None;
        }
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        Some(Self { r, g, b })
    }

    pub fn to_hex(&self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
}

impl Default for ColorScheme {
    fn default() -> Self {
        Self {
            name: "Default".to_string(),
            foreground: Rgb::new(248, 248, 242), // #f8f8f2
            background: Rgb::new(39, 40, 34),    // #272822
            cursor: Rgb::new(248, 248, 242),     // #f8f8f2
            colors: [
                Rgb::new(0, 0, 0),       // Black
                Rgb::new(205, 49, 49),   // Red
                Rgb::new(13, 188, 121),  // Green
                Rgb::new(229, 229, 16),  // Yellow
                Rgb::new(104, 104, 233), // Blue
                Rgb::new(188, 63, 188),  // Magenta
                Rgb::new(17, 168, 205),  // Cyan
                Rgb::new(229, 229, 229), // White
                Rgb::new(102, 102, 102), // Bright Black
                Rgb::new(241, 76, 76),   // Bright Red
                Rgb::new(35, 209, 139),  // Bright Green
                Rgb::new(245, 245, 67),  // Bright Yellow
                Rgb::new(104, 104, 251), // Bright Blue
                Rgb::new(194, 82, 194),  // Bright Magenta
                Rgb::new(51, 187, 200),  // Bright Cyan
                Rgb::new(235, 235, 235), // Bright White
            ],
        }
    }
}

impl ColorScheme {
    /// Create a new color scheme with the given name
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_string(),
            ..Default::default()
        }
    }

    /// Create from a preset name
    pub fn from_preset(preset: &str) -> Option<Self> {
        match preset.to_lowercase().as_str() {
            "default" => Some(Self::default()),
            "monokai" => Some(Self::monokai()),
            "dracula" => Some(Self::dracula()),
            "solarized-dark" => Some(Self::solarized_dark()),
            "solarized-light" => Some(Self::solarized_light()),
            _ => None,
        }
    }

    fn monokai() -> Self {
        Self {
            name: "Monokai".to_string(),
            foreground: Rgb::new(248, 248, 242),
            background: Rgb::new(39, 40, 34),
            cursor: Rgb::new(248, 248, 242),
            colors: [
                Rgb::new(0, 0, 0),
                Rgb::new(249, 38, 114),
                Rgb::new(166, 226, 46),
                Rgb::new(244, 191, 61),
                Rgb::new(102, 217, 239),
                Rgb::new(174, 129, 255),
                Rgb::new(166, 226, 46),
                Rgb::new(248, 248, 242),
                Rgb::new(117, 113, 94),
                Rgb::new(249, 38, 114),
                Rgb::new(166, 226, 46),
                Rgb::new(244, 191, 61),
                Rgb::new(102, 217, 239),
                Rgb::new(174, 129, 255),
                Rgb::new(166, 226, 46),
                Rgb::new(248, 248, 242),
            ],
        }
    }

    fn dracula() -> Self {
        Self {
            name: "Dracula".to_string(),
            foreground: Rgb::new(248, 248, 242),
            background: Rgb::new(40, 42, 54),
            cursor: Rgb::new(248, 248, 242),
            colors: [
                Rgb::new(0, 0, 0),
                Rgb::new(255, 85, 85),
                Rgb::new(80, 250, 123),
                Rgb::new(241, 250, 140),
                Rgb::new(102, 217, 239),
                Rgb::new(189, 147, 249),
                Rgb::new(139, 233, 253),
                Rgb::new(255, 255, 255),
                Rgb::new(60, 60, 60),
                Rgb::new(255, 110, 110),
                Rgb::new(100, 255, 143),
                Rgb::new(255, 255, 160),
                Rgb::new(142, 227, 249),
                Rgb::new(209, 167, 249),
                Rgb::new(179, 243, 253),
                Rgb::new(255, 255, 255),
            ],
        }
    }

    fn solarized_dark() -> Self {
        Self {
            name: "Solarized Dark".to_string(),
            foreground: Rgb::new(131, 148, 150),
            background: Rgb::new(0, 43, 54),
            cursor: Rgb::new(147, 161, 161),
            colors: [
                Rgb::new(7, 54, 66),
                Rgb::new(220, 50, 47),
                Rgb::new(133, 153, 0),
                Rgb::new(181, 137, 0),
                Rgb::new(38, 139, 210),
                Rgb::new(108, 113, 196),
                Rgb::new(42, 161, 152),
                Rgb::new(238, 232, 213),
                Rgb::new(0, 43, 54),
                Rgb::new(203, 75, 22),
                Rgb::new(88, 110, 117),
                Rgb::new(101, 123, 131),
                Rgb::new(131, 148, 150),
                Rgb::new(108, 113, 196),
                Rgb::new(147, 161, 161),
                Rgb::new(253, 246, 227),
            ],
        }
    }

    fn solarized_light() -> Self {
        Self {
            name: "Solarized Light".to_string(),
            foreground: Rgb::new(101, 123, 131),
            background: Rgb::new(253, 246, 227),
            cursor: Rgb::new(88, 110, 117),
            colors: [
                Rgb::new(7, 54, 66),
                Rgb::new(220, 50, 47),
                Rgb::new(133, 153, 0),
                Rgb::new(181, 137, 0),
                Rgb::new(38, 139, 210),
                Rgb::new(108, 113, 196),
                Rgb::new(42, 161, 152),
                Rgb::new(238, 232, 213),
                Rgb::new(0, 43, 54),
                Rgb::new(203, 75, 22),
                Rgb::new(88, 110, 117),
                Rgb::new(101, 123, 131),
                Rgb::new(131, 148, 150),
                Rgb::new(108, 113, 196),
                Rgb::new(147, 161, 161),
                Rgb::new(253, 246, 227),
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rgb_creation() {
        let rgb = Rgb::new(255, 128, 0);
        assert_eq!(rgb.r, 255);
        assert_eq!(rgb.g, 128);
        assert_eq!(rgb.b, 0);
    }

    #[test]
    fn test_rgb_hex() {
        let rgb = Rgb::from_hex("#ff8000").unwrap();
        assert_eq!(rgb.r, 255);
        assert_eq!(rgb.g, 128);
        assert_eq!(rgb.b, 0);

        let hex = rgb.to_hex();
        assert_eq!(hex, "#ff8000");
    }

    #[test]
    fn test_color_scheme_presets() {
        let monokai = ColorScheme::from_preset("monokai").unwrap();
        assert_eq!(monokai.name, "Monokai");

        let dracula = ColorScheme::from_preset("dracula").unwrap();
        assert_eq!(dracula.name, "Dracula");

        let solarized = ColorScheme::from_preset("solarized-dark").unwrap();
        assert_eq!(solarized.name, "Solarized Dark");
    }

    #[test]
    fn test_color_scheme_serialization() {
        let scheme = ColorScheme::default();
        let json = serde_json::to_string(&scheme).unwrap();
        let deserialized: ColorScheme = serde_json::from_str(&json).unwrap();
        assert_eq!(scheme.name, deserialized.name);
    }
}
