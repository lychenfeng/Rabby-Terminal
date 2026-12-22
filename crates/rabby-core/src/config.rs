use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::group::Group;
use crate::profile::Profile;
use crate::tombstone::{Tombstone, TombstoneKind};

/// Application configuration
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub profiles: Vec<Profile>,
    #[serde(default)]
    pub groups: Vec<Group>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_profile_id: Option<String>,
    /// Deleted profile/group ids kept until other devices apply the deletion.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tombstones: Vec<Tombstone>,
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

    pub fn record_tombstone(&mut self, kind: TombstoneKind, id: uuid::Uuid) {
        self.tombstones.retain(|t| !t.matches(kind, id));
        self.tombstones.push(Tombstone::new(kind, id));
    }

    pub fn clear_tombstone(&mut self, kind: TombstoneKind, id: uuid::Uuid) {
        self.tombstones.retain(|t| !t.matches(kind, id));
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

/// User-facing application display name.
pub const APP_DISPLAY_NAME: &str = "Rabby Terminal";
/// Directory name used for user data (config, secrets, extensions).
pub const APP_DIR_NAME: &str = "rabby-terminal";
/// Legacy data directory name from before the rename to Rabby Terminal.
pub const LEGACY_APP_DIR_NAME: &str = "tabby-rust";

/// Resolve `<base>/<APP_DIR_NAME>`, migrating a legacy `tabby-rust` directory
/// into it on first run. The legacy directory is copied (not removed) so an
/// older build can still read its data.
pub fn app_data_dir_in(base: &Path) -> PathBuf {
    let new_dir = base.join(APP_DIR_NAME);
    let legacy_dir = base.join(LEGACY_APP_DIR_NAME);
    if !new_dir.exists() && legacy_dir.is_dir() {
        match copy_dir_recursive(&legacy_dir, &new_dir) {
            Ok(()) => tracing::info!(
                "Migrated legacy data directory {:?} -> {:?}",
                legacy_dir,
                new_dir
            ),
            Err(e) => tracing::warn!(
                "Failed to migrate legacy data directory {:?} -> {:?}: {}",
                legacy_dir,
                new_dir,
                e
            ),
        }
    }
    new_dir
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let target = dst.join(entry.file_name());
        if file_type.is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else if file_type.is_file() {
            std::fs::copy(entry.path(), &target)?;
        }
        // Symlinks and special files are intentionally skipped.
    }
    Ok(())
}

/// Get default config directory
pub fn get_config_dir() -> PathBuf {
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    app_data_dir_in(&base)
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
    fn test_app_data_dir_migrates_legacy_dir() {
        let temp = TempDir::new().unwrap();
        let legacy = temp.path().join(LEGACY_APP_DIR_NAME);
        std::fs::create_dir_all(legacy.join("nested")).unwrap();
        std::fs::write(legacy.join("settings.yaml"), "a: 1").unwrap();
        std::fs::write(legacy.join("nested").join("file.txt"), "hello").unwrap();

        let dir = app_data_dir_in(temp.path());
        assert_eq!(dir, temp.path().join(APP_DIR_NAME));
        assert_eq!(
            std::fs::read_to_string(dir.join("settings.yaml")).unwrap(),
            "a: 1"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("nested").join("file.txt")).unwrap(),
            "hello"
        );
        assert!(legacy.is_dir(), "legacy directory should be kept");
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
