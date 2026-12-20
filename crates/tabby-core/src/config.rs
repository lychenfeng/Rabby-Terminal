use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::group::Group;
use crate::profile::Profile;

/// Application configuration
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub profiles: Vec<Profile>,
    #[serde(default)]
    pub groups: Vec<Group>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_profile_id: Option<String>,
}

impl AppConfig {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_profile(&mut self, profile: Profile) {
        self.profiles.push(profile);
    }

    pub fn find_profile(&self, id: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id.to_string() == id)
    }

    pub fn remove_profile(&mut self, id: &str) -> Option<Profile> {
        if let Some(pos) = self.profiles.iter().position(|p| p.id.to_string() == id) {
            Some(self.profiles.remove(pos))
        } else {
            None
        }
    }

    pub fn profile_count(&self) -> usize {
        self.profiles.len()
    }
}

/// Load configuration from file
pub fn load_config(path: &Path) -> anyhow::Result<AppConfig> {
    if path.exists() {
        let content = std::fs::read_to_string(path)?;
        let config: AppConfig = serde_yaml::from_str(&content)?;
        Ok(config)
    } else {
        Ok(AppConfig::new())
    }
}

/// Save configuration to file
pub fn save_config(path: &Path, config: &AppConfig) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let content = serde_yaml::to_string(config)?;
    std::fs::write(path, content)?;
    Ok(())
}

/// Get default config directory
pub fn get_config_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("tabby-rust")
}

/// Get default config file path
pub fn get_config_path() -> PathBuf {
    get_config_dir().join("config.yaml")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn test_config_save_load() {
        let temp_dir = TempDir::new().unwrap();
        let config_path = temp_dir.path().join("config.yaml");

        let mut config = AppConfig::new();
        config.add_profile(Profile::new_local("Test".to_string()));

        save_config(&config_path, &config).unwrap();
        let loaded = load_config(&config_path).unwrap();

        assert_eq!(loaded.profile_count(), 1);
        assert_eq!(loaded.profiles[0].name, "Test");
    }

    #[test]
    fn test_find_remove_profile() {
        let mut config = AppConfig::new();
        let profile = Profile::new_local("Test".to_string());
        let id = profile.id.to_string();

        config.add_profile(profile);
        assert!(config.find_profile(&id).is_some());

        let removed = config.remove_profile(&id);
        assert!(removed.is_some());
        assert!(config.find_profile(&id).is_none());
    }
}