use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

/// Application settings
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct AppSettings {
    pub terminal: TerminalSettings,
    pub appearance: AppearanceSettings,
    pub ssh: SshSettings,
    pub general: GeneralSettings,
    #[serde(default)]
    pub sync: SyncSettings,
    #[serde(default)]
    pub mcp: rabby_core::mcp::McpSettings,
    /// Unix timestamp in milliseconds of the last local settings change,
    /// used to resolve setting conflicts during sync.
    #[serde(default)]
    pub updated_at: u64,
}

/// Configuration sync settings (FR-SY01, FR-SY02, FR-SY04, FR-D05).
///
/// Only non-secret fields are persisted here. Backend credentials (WebDAV
/// password/token, S3 access/secret keys) live in the OS keychain via
/// `rabby_sync::store_secret`, and the master password is never persisted by
/// default (FR-E02, FR-E05, FR-E06).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncSettings {
    /// Master switch for sync (status bar shows enabled/disabled).
    #[serde(default)]
    pub enabled: bool,
    /// Automatically sync after local configuration changes.
    #[serde(default = "default_true")]
    pub auto_sync: bool,
    /// Active backend kind: "webdav", "s3" or "local".
    #[serde(default = "default_backend")]
    pub backend: String,
    /// Remote object namespace/prefix (FR-O01).
    #[serde(default = "default_namespace")]
    pub namespace: String,
    /// Number of historical snapshots to retain (FR-O02).
    #[serde(default = "default_history_limit")]
    pub history_limit: usize,

    #[serde(default)]
    pub webdav_url: String,
    #[serde(default)]
    pub webdav_username: String,

    #[serde(default)]
    pub s3_endpoint: String,
    #[serde(default = "default_s3_region")]
    pub s3_region: String,
    #[serde(default)]
    pub s3_bucket: String,
    #[serde(default = "default_true")]
    pub s3_path_style: bool,

    #[serde(default)]
    pub local_path: String,
}

fn default_true() -> bool {
    true
}

fn default_backend() -> String {
    "webdav".to_string()
}

fn default_namespace() -> String {
    "tabby".to_string()
}

fn default_history_limit() -> usize {
    10
}

fn default_s3_region() -> String {
    "us-east-1".to_string()
}

impl Default for SyncSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            auto_sync: true,
            backend: default_backend(),
            namespace: default_namespace(),
            history_limit: default_history_limit(),
            webdav_url: String::new(),
            webdav_username: String::new(),
            s3_endpoint: String::new(),
            s3_region: default_s3_region(),
            s3_bucket: String::new(),
            s3_path_style: true,
            local_path: String::new(),
        }
    }
}

/// Terminal settings
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TerminalSettings {
    pub font_family: String,
    pub font_size: f32,
    /// Row height multiplier applied to the font's ascent + descent.
    #[serde(default = "default_line_height")]
    pub line_height: f32,
    pub scrollback_lines: usize,
    pub cursor_shape: String,
    pub cursor_blink: bool,
    pub color_scheme: String,
}

fn default_line_height() -> f32 {
    1.8
}

impl Default for TerminalSettings {
    fn default() -> Self {
        Self {
            font_family: "Monospace".to_string(),
            font_size: 14.0,
            line_height: default_line_height(),
            scrollback_lines: 10000,
            cursor_shape: "block".to_string(),
            cursor_blink: true,
            color_scheme: "default".to_string(),
        }
    }
}

/// Appearance settings
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SshSettings {
    pub default_port: u16,
    pub default_username: String,
    pub known_hosts_path: String,
    pub private_key_path: String,
    pub compression: bool,
    /// Keepalive interval in seconds; 0 disables keepalives.
    #[serde(default = "default_keepalive_interval_secs")]
    pub keepalive_interval_secs: u64,
    /// Inactivity timeout in seconds; 0 disables the timeout.
    #[serde(default = "default_inactivity_timeout_secs")]
    pub inactivity_timeout_secs: u64,
    /// Preferred KEX algorithms (empty = russh defaults).
    #[serde(default)]
    pub kex_algorithms: Vec<String>,
    /// Preferred cipher algorithms.
    #[serde(default)]
    pub cipher_algorithms: Vec<String>,
    /// Preferred MAC algorithms.
    #[serde(default)]
    pub mac_algorithms: Vec<String>,
    /// Preferred host key algorithms.
    #[serde(default)]
    pub host_key_algorithms: Vec<String>,
    /// Forward the local SSH agent to remote shells.
    #[serde(default)]
    pub agent_forward: bool,
}

fn default_keepalive_interval_secs() -> u64 {
    30
}

fn default_inactivity_timeout_secs() -> u64 {
    300
}

impl Default for SshSettings {
    fn default() -> Self {
        Self {
            default_port: 22,
            default_username: String::new(),
            known_hosts_path: "~/.ssh/known_hosts".to_string(),
            private_key_path: "~/.ssh/id_rsa".to_string(),
            compression: false,
            keepalive_interval_secs: default_keepalive_interval_secs(),
            inactivity_timeout_secs: default_inactivity_timeout_secs(),
            kex_algorithms: Vec::new(),
            cipher_algorithms: Vec::new(),
            mac_algorithms: Vec::new(),
            host_key_algorithms: Vec::new(),
            agent_forward: false,
        }
    }
}

/// General settings
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
        let path = self
            .path
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("No path specified"))?;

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
        let path = self
            .path
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("No path specified"))?;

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

    /// Record that the settings were changed locally so sync can resolve
    /// conflicts using last-write-wins.
    pub fn touch(&mut self) {
        self.settings.updated_at = now_millis();
    }

    /// Replace settings with a synced copy, preserving its `updated_at`
    /// timestamp, and persist them.
    pub fn apply_synced(&mut self, settings: AppSettings) -> anyhow::Result<()> {
        self.settings = settings;
        self.save()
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

fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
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
        assert_eq!(settings.terminal.line_height, 1.8);
        assert_eq!(settings.ssh.default_port, 22);
    }

    #[test]
    fn test_legacy_settings_without_line_height_use_default() {
        let temp_dir = TempDir::new().unwrap();
        let path = temp_dir.path().join("settings.yaml");
        let mut value = serde_yaml::to_value(AppSettings::default()).unwrap();
        if let Some(terminal) = value.get_mut("terminal").and_then(|v| v.as_mapping_mut()) {
            terminal.remove(serde_yaml::Value::String("line_height".to_string()));
        }
        std::fs::write(&path, serde_yaml::to_string(&value).unwrap()).unwrap();
        let loaded = SettingsManager::from_file(path).unwrap();
        assert_eq!(loaded.settings().terminal.line_height, 1.8);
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

        let loaded = SettingsManager::from_file(path).unwrap();
        assert_eq!(loaded.settings().terminal.font_size, 18.0);
    }

    #[test]
    fn test_sync_settings_defaults() {
        let settings = AppSettings::default();
        assert!(!settings.sync.enabled);
        assert_eq!(settings.sync.backend, "webdav");
        assert_eq!(settings.sync.namespace, "tabby");
        assert_eq!(settings.sync.history_limit, 10);
        assert_eq!(settings.sync.s3_region, "us-east-1");
    }

    #[test]
    fn test_sync_settings_roundtrip() {
        let temp_dir = TempDir::new().unwrap();
        let path = temp_dir.path().join("settings.yaml");

        let mut manager = SettingsManager::new();
        manager.path = Some(path.clone());
        manager.settings_mut().sync.backend = "s3".to_string();
        manager.settings_mut().sync.s3_bucket = "my-bucket".to_string();
        manager.settings_mut().sync.s3_path_style = false;
        manager.settings_mut().sync.namespace = "home/tabby".to_string();
        manager.save().unwrap();

        let loaded = SettingsManager::from_file(path).unwrap();
        assert_eq!(loaded.settings().sync.backend, "s3");
        assert_eq!(loaded.settings().sync.s3_bucket, "my-bucket");
        assert!(!loaded.settings().sync.s3_path_style);
        assert_eq!(loaded.settings().sync.namespace, "home/tabby");
    }

    #[test]
    fn test_mcp_settings_defaults_and_roundtrip() {
        let settings = AppSettings::default();
        assert!(!settings.mcp.enabled);
        assert_eq!(settings.mcp.port, rabby_core::mcp::DEFAULT_MCP_PORT);
        assert_eq!(settings.mcp.transport, "streamable-http");
        assert_eq!(settings.mcp.policy, "denylist");
        assert!(settings.mcp.allow_commands);
        assert!(settings.mcp.deny.iter().any(|rule| rule == "sudo"));

        let temp_dir = TempDir::new().unwrap();
        let path = temp_dir.path().join("settings.yaml");
        let mut manager = SettingsManager::new();
        manager.path = Some(path.clone());
        manager.settings_mut().mcp.enabled = true;
        manager.settings_mut().mcp.port = 8123;
        manager.settings_mut().mcp.policy = "allowlist".to_string();
        manager.settings_mut().mcp.allow = vec!["ls".to_string()];
        manager.save().unwrap();
        let loaded = SettingsManager::from_file(path).unwrap();
        assert!(loaded.settings().mcp.enabled);
        assert_eq!(loaded.settings().mcp.port, 8123);
        assert_eq!(loaded.settings().mcp.policy, "allowlist");
        assert_eq!(loaded.settings().mcp.allow, vec!["ls".to_string()]);
    }

    #[test]
    fn test_old_settings_without_mcp_section_loads_defaults() {
        let temp_dir = TempDir::new().unwrap();
        let path = temp_dir.path().join("settings.yaml");
        let mut value = serde_yaml::to_value(AppSettings::default()).unwrap();
        if let Some(map) = value.as_mapping_mut() {
            map.remove(serde_yaml::Value::String("mcp".to_string()));
        }
        std::fs::write(&path, serde_yaml::to_string(&value).unwrap()).unwrap();
        let loaded = SettingsManager::from_file(path).unwrap();
        assert!(!loaded.settings().mcp.enabled);
        assert_eq!(loaded.settings().mcp.policy, "denylist");
    }

    #[test]
    fn test_old_settings_without_sync_section_loads_defaults() {
        let temp_dir = TempDir::new().unwrap();
        let path = temp_dir.path().join("settings.yaml");
        let mut value = serde_yaml::to_value(AppSettings::default()).unwrap();
        if let Some(map) = value.as_mapping_mut() {
            map.remove(serde_yaml::Value::String("sync".to_string()));
        }
        std::fs::write(&path, serde_yaml::to_string(&value).unwrap()).unwrap();
        let loaded = SettingsManager::from_file(path).unwrap();
        assert_eq!(loaded.settings().sync.namespace, "tabby");
        assert!(!loaded.settings().sync.enabled);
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
