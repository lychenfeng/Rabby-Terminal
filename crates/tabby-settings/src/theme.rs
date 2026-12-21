use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Theme definition
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Theme {
    pub name: String,
    pub colors: ThemeColors,
    pub fonts: ThemeFonts,
}

/// Theme colors
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThemeColors {
    pub background: String,
    pub foreground: String,
    pub cursor: String,
    pub selection: String,
    pub selection_text: String,
    pub black: String,
    pub red: String,
    pub green: String,
    pub yellow: String,
    pub blue: String,
    pub magenta: String,
    pub cyan: String,
    pub white: String,
    pub bright_black: String,
    pub bright_red: String,
    pub bright_green: String,
    pub bright_yellow: String,
    pub bright_blue: String,
    pub bright_magenta: String,
    pub bright_cyan: String,
    pub bright_white: String,
}

impl Default for ThemeColors {
    fn default() -> Self {
        Self {
            background: "#1e1e1e".to_string(),
            foreground: "#d4d4d4".to_string(),
            cursor: "#d4d4d4".to_string(),
            selection: "#264f78".to_string(),
            selection_text: "#ffffff".to_string(),
            black: "#000000".to_string(),
            red: "#cd3131".to_string(),
            green: "#0dbc79".to_string(),
            yellow: "#e5e510".to_string(),
            blue: "#2472c8".to_string(),
            magenta: "#bc3fbc".to_string(),
            cyan: "#11a8cd".to_string(),
            white: "#e5e5e5".to_string(),
            bright_black: "#666666".to_string(),
            bright_red: "#f14c4c".to_string(),
            bright_green: "#23d18b".to_string(),
            bright_yellow: "#f5f543".to_string(),
            bright_blue: "#3b8eea".to_string(),
            bright_magenta: "#d670d6".to_string(),
            bright_cyan: "#29b8db".to_string(),
            bright_white: "#e5e5e5".to_string(),
        }
    }
}

/// Theme fonts
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThemeFonts {
    pub family: String,
    pub size: f32,
    pub ligatures: bool,
}

impl Default for ThemeFonts {
    fn default() -> Self {
        Self {
            family: "Monospace".to_string(),
            size: 14.0,
            ligatures: false,
        }
    }
}

impl Theme {
    /// Create a new theme
    pub fn new(name: String) -> Self {
        Self {
            name,
            colors: ThemeColors::default(),
            fonts: ThemeFonts::default(),
        }
    }

    /// Create dark theme
    pub fn dark() -> Self {
        Self {
            name: "dark".to_string(),
            colors: ThemeColors::default(),
            fonts: ThemeFonts::default(),
        }
    }

    /// Create light theme
    pub fn light() -> Self {
        Self {
            name: "light".to_string(),
            colors: ThemeColors {
                background: "#ffffff".to_string(),
                foreground: "#000000".to_string(),
                cursor: "#000000".to_string(),
                selection: "#add6ff".to_string(),
                selection_text: "#000000".to_string(),
                ..Default::default()
            },
            fonts: ThemeFonts::default(),
        }
    }

    /// Create high contrast theme
    pub fn high_contrast() -> Self {
        Self {
            name: "high-contrast".to_string(),
            colors: ThemeColors {
                background: "#000000".to_string(),
                foreground: "#ffffff".to_string(),
                cursor: "#ffffff".to_string(),
                selection: "#ffff00".to_string(),
                selection_text: "#000000".to_string(),
                ..Default::default()
            },
            fonts: ThemeFonts::default(),
        }
    }
}

/// Theme manager
#[derive(Debug)]
pub struct ThemeManager {
    themes: HashMap<String, Theme>,
    current_theme: String,
}

impl ThemeManager {
    pub fn new() -> Self {
        let mut themes = HashMap::new();

        // Add default themes
        themes.insert("dark".to_string(), Theme::dark());
        themes.insert("light".to_string(), Theme::light());
        themes.insert("high-contrast".to_string(), Theme::high_contrast());

        Self {
            themes,
            current_theme: "dark".to_string(),
        }
    }

    /// Add or update a theme
    pub fn add_theme(&mut self, theme: Theme) {
        self.themes.insert(theme.name.clone(), theme);
    }

    /// Remove a theme
    pub fn remove_theme(&mut self, name: &str) -> bool {
        if name == "dark" || name == "light" {
            // Don't allow removing built-in themes
            return false;
        }
        self.themes.remove(name).is_some()
    }

    /// Get a theme
    pub fn get_theme(&self, name: &str) -> Option<&Theme> {
        self.themes.get(name)
    }

    /// Get current theme
    pub fn current_theme(&self) -> Option<&Theme> {
        self.themes.get(&self.current_theme)
    }

    /// Set current theme
    pub fn set_current_theme(&mut self, name: &str) -> bool {
        if self.themes.contains_key(name) {
            self.current_theme = name.to_string();
            true
        } else {
            false
        }
    }

    /// Get all theme names
    pub fn theme_names(&self) -> Vec<&String> {
        self.themes.keys().collect()
    }

    /// Get theme count
    pub fn theme_count(&self) -> usize {
        self.themes.len()
    }
}

impl Default for ThemeManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_theme_creation() {
        let theme = Theme::new("test".to_string());
        assert_eq!(theme.name, "test");
        assert_eq!(theme.fonts.size, 14.0);
    }

    #[test]
    fn test_theme_presets() {
        let dark = Theme::dark();
        assert_eq!(dark.name, "dark");

        let light = Theme::light();
        assert_eq!(light.name, "light");
        assert_eq!(light.colors.background, "#ffffff");

        let high_contrast = Theme::high_contrast();
        assert_eq!(high_contrast.name, "high-contrast");
        assert_eq!(high_contrast.colors.background, "#000000");
    }

    #[test]
    fn test_theme_manager() {
        let manager = ThemeManager::new();
        assert_eq!(manager.theme_count(), 3);
        assert!(manager.get_theme("dark").is_some());
        assert!(manager.get_theme("light").is_some());
    }

    #[test]
    fn test_theme_manager_add() {
        let mut manager = ThemeManager::new();

        let custom = Theme::new("custom".to_string());
        manager.add_theme(custom);

        assert_eq!(manager.theme_count(), 4);
        assert!(manager.get_theme("custom").is_some());
    }

    #[test]
    fn test_theme_manager_remove() {
        let mut manager = ThemeManager::new();

        manager.add_theme(Theme::new("custom".to_string()));
        assert!(manager.remove_theme("custom"));
        assert_eq!(manager.theme_count(), 3);

        // Should not be able to remove built-in themes
        assert!(!manager.remove_theme("dark"));
    }

    #[test]
    fn test_theme_manager_set_current() {
        let mut manager = ThemeManager::new();

        assert!(manager.set_current_theme("light"));
        assert_eq!(manager.current_theme().unwrap().name, "light");

        assert!(!manager.set_current_theme("nonexistent"));
    }
}
