use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Application settings
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub terminal: TerminalSettings,
    pub appearance: AppearanceSettings,
    pub ssh: SshSettings,
    pub general: GeneralSettings,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            terminal: TerminalSettings::default(),
            appearance: AppearanceSettings::default(),
            ssh: SshSettings::default(),
            general: GeneralSettings::default(),
        }
    }
}

/// Terminal settings
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TerminalSettings {
    pub font_family: String,
    pub font_size: f32,
    pub scrollback_lines: usize,
    pub cursor_shape: String,
    pub cursor_blink: bool,
    pub color_scheme: String,
}

impl Default for TerminalSettings {
    fn default() -> Self {
        Self {
            font_family: "Monospace".to_string(),
            font_size: 14.0,
            scrollback_lines: 10000,
            cursor_shape: "block".to_string(),
            cursor_blink: true,
            color_scheme: "default".to_string(),
        }
    }
}

/// Appearance settings
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppearanceSettings {
    pub theme: String,
    pub tab_position: String,
    pub show_tab_bar: bool,
    pub window_opacity: f32,
    pub window_padding: u32,
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self {
            theme: "dark".to_string(),
            tab_position: "top".to_string(),
            show_tab_bar: true,
            window_opacity: 1.0,
            window_padding: 8,
        }
    }
}

/// SSH settings
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SshSettings {
    pub default_port: u16,
    pub default_username: String,
    pub known_hosts_path: String,
    pub private_key_path: String,
    pub compression: bool,
}

impl Default for SshSettings {
    fn default() -> Self {
        Self {
            default_port: 22,
            default_username: String::new(),
            known_hosts_path: "~/.ssh/known_hosts".to_string(),
            private_key_path: "~/.ssh/id_rsa".to_string(),
            compression: false,
        }
    }
}

/// General settings
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeneralSettings {
    pub language: String,
    pub auto_update: bool,
    pub check_updates_on_start: bool,
    pub telemetry: bool,
    pub custom_variables: HashMap<String, String>,
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self {
            language: "en".to_string(),
            auto_update: true,
            check_updates_on_start: false,
            telemetry: false,
            custom_variables: HashMap::new(),
        }
    }
}

/// Settings manager
#[derive(Debug)]
pub struct SettingsManager {
    settings: AppSettings,
    path: Option<PathBuf>,
}

impl SettingsManager {
    /// Create a new settings manager
    pub fn new() -> Self {
        Self {
            settings: AppSettings::default(),
            path: None,
        }
    }

    /// Create from file
    pub fn from_file(path: PathBuf) -> anyhow::Result<Self> {
        let mut manager = Self {
            settings: AppSettings::default(),
            path: Some(path.clone()),
        };

        if path.exists() {
            manager.load()?;
        }

        Ok(manager)
    }

    /// Load settings from file
    pub fn load(&mut self) -> anyhow::Result<()> {
        let path = self.path.as_ref().ok_or_else(|| anyhow::anyhow!("No path specified"))?;

        if !path.exists() {
            return Ok(());
        }

        let content = std::fs::read_to_string(path)?;

        // Try YAML first, then JSON
        if let Ok(settings) = serde_yaml::from_str(&content) {
            self.settings = settings;
        } else if let Ok(settings) = serde_json::from_str(&content) {
            self.settings = settings;
        } else {
            anyhow::bail!("Failed to parse settings file");
        }

        Ok(())
    }

    /// Save settings to file
    pub fn save(&self) -> anyhow::Result<()> {
        let path = self.path.as_ref().ok_or_else(|| anyhow::anyhow!("No path specified"))?;

        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let content = serde_yaml::to_string(&self.settings)?;
        std::fs::write(path, content)?;

        Ok(())
    }

    /// Get settings
    pub fn settings(&self) -> &AppSettings {
        &self.settings
    }

    /// Get settings mutable
    pub fn settings_mut(&mut self) -> &mut AppSettings {
        &mut self.settings
    }

    /// Update terminal settings
    pub fn update_terminal(&mut self, settings: TerminalSettings) {
        self.settings.terminal = settings;
    }

    /// Update appearance settings
    pub fn update_appearance(&mut self, settings: AppearanceSettings) {
        self.settings.appearance = settings;
    }

    /// Update SSH settings
    pub fn update_ssh(&mut self, settings: SshSettings) {
        self.settings.ssh = settings;
    }

    /// Update general settings
    pub fn update_general(&mut self, settings: GeneralSettings) {
        self.settings.general = settings;
    }

    /// Reset to defaults
    pub fn reset_to_defaults(&mut self) {
        self.settings = AppSettings::default();
    }
}

impl Default for SettingsManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn test_settings_creation() {
        let settings = AppSettings::default();
        assert_eq!(settings.terminal.font_size, 14.0);
        assert_eq!(settings.ssh.default_port, 22);
    }

    #[test]
    fn test_settings_manager() {
        let manager = SettingsManager::new();
        assert_eq!(manager.settings().terminal.font_size, 14.0);
    }

    #[test]
    fn test_settings_update() {
        let mut manager = SettingsManager::new();

        let mut terminal = manager.settings().terminal.clone();
        terminal.font_size = 16.0;
        manager.update_terminal(terminal);

        assert_eq!(manager.settings().terminal.font_size, 16.0);
    }

    #[test]
    fn test_settings_save_load() {
        let temp_dir = TempDir::new().unwrap();
        let path = temp_dir.path().join("settings.yaml");

        let mut manager = SettingsManager::new();
        manager.path = Some(path.clone());

        let mut terminal = manager.settings().terminal.clone();
        terminal.font_size = 18.0;
        manager.update_terminal(terminal);

        manager.save().unwrap();

        let mut loaded = SettingsManager::from_file(path).unwrap();
        assert_eq!(loaded.settings().terminal.font_size, 18.0);
    }

    #[test]
    fn test_reset_to_defaults() {
        let mut manager = SettingsManager::new();

        let mut terminal = manager.settings().terminal.clone();
        terminal.font_size = 20.0;
        manager.update_terminal(terminal);

        assert_eq!(manager.settings().terminal.font_size, 20.0);

        manager.reset_to_defaults();
        assert_eq!(manager.settings().terminal.font_size, 14.0);
    }
}