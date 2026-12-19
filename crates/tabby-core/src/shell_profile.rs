use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;

/// Shell type
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShellType {
    Bash,
    Zsh,
    Fish,
    Sh,
    Dash,
    Ksh,
    Csh,
    Tcsh,
    PowerShell,
    PowerShellCore,
    Cmd,
    Wsl,
    Custom,
}

impl ShellType {
    /// Get display name
    pub fn display_name(&self) -> &'static str {
        match self {
            ShellType::Bash => "Bash",
            ShellType::Zsh => "Zsh",
            ShellType::Fish => "Fish",
            ShellType::Sh => "Sh",
            ShellType::Dash => "Dash",
            ShellType::Ksh => "Ksh",
            ShellType::Csh => "Csh",
            ShellType::Tcsh => "Tcsh",
            ShellType::PowerShell => "PowerShell",
            ShellType::PowerShellCore => "PowerShell Core",
            ShellType::Cmd => "Command Prompt",
            ShellType::Wsl => "WSL",
            ShellType::Custom => "Custom",
        }
    }

    /// Check if shell is Unix-like
    pub fn is_unix(&self) -> bool {
        matches!(
            self,
            ShellType::Bash
                | ShellType::Zsh
                | ShellType::Fish
                | ShellType::Sh
                | ShellType::Dash
                | ShellType::Ksh
                | ShellType::Csh
                | ShellType::Tcsh
        )
    }

    /// Check if shell is Windows
    pub fn is_windows(&self) -> bool {
        matches!(
            self,
            ShellType::PowerShell | ShellType::PowerShellCore | ShellType::Cmd | ShellType::Wsl
        )
    }
}

/// Shell profile configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShellProfile {
    pub id: Uuid,
    pub name: String,
    pub shell_type: ShellType,
    pub path: String,
    pub arguments: Vec<String>,
    pub environment: HashMap<String, String>,
    pub working_directory: Option<String>,
    pub use_login_shell: bool,
    pub icon: Option<String>,
    pub color: Option<String>,
}

impl ShellProfile {
    /// Create a new shell profile
    pub fn new(name: String, shell_type: ShellType, path: String) -> Self {
        Self {
            id: Uuid::new_v4(),
            name,
            shell_type,
            path,
            arguments: Vec::new(),
            environment: HashMap::new(),
            working_directory: None,
            use_login_shell: false,
            icon: None,
            color: None,
        }
    }

    /// Create a profile for default shell
    pub fn default_profile() -> Self {
        #[cfg(unix)]
        {
            let shell_path = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string());
            let shell_name = shell_path.rsplit('/').next().unwrap_or("sh").to_string();
            let shell_type = Self::detect_shell_type(&shell_name);

            Self::new(shell_name, shell_type, shell_path)
        }

        #[cfg(windows)]
        {
            Self::new(
                "PowerShell".to_string(),
                ShellType::PowerShell,
                "powershell.exe".to_string(),
            )
        }
    }

    /// Detect shell type from name
    fn detect_shell_type(name: &str) -> ShellType {
        let name_lower = name.to_lowercase();

        if name_lower.contains("bash") {
            ShellType::Bash
        } else if name_lower.contains("zsh") {
            ShellType::Zsh
        } else if name_lower.contains("fish") {
            ShellType::Fish
        } else if name_lower.contains("dash") {
            ShellType::Dash
        } else if name_lower.contains("ksh") {
            ShellType::Ksh
        } else if name_lower.contains("csh") {
            ShellType::Csh
        } else if name_lower.contains("tcsh") {
            ShellType::Tcsh
        } else if name_lower.contains("powershell") || name_lower.contains("pwsh") {
            ShellType::PowerShell
        } else if name_lower.contains("cmd") {
            ShellType::Cmd
        } else if name_lower.contains("wsl") {
            ShellType::Wsl
        } else {
            ShellType::Sh
        }
    }

    /// Add argument
    pub fn add_argument(&mut self, arg: String) {
        self.arguments.push(arg);
    }

    /// Set environment variable
    pub fn set_env(&mut self, key: String, value: String) {
        self.environment.insert(key, value);
    }

    /// Set working directory
    pub fn set_working_directory(&mut self, path: String) {
        self.working_directory = Some(path);
    }

    /// Build command arguments
    pub fn build_command(&self) -> Vec<String> {
        let mut args = Vec::new();

        if self.use_login_shell && self.shell_type.is_unix() {
            args.push("-l".to_string());
        }

        args.extend(self.arguments.clone());

        args
    }
}

/// Shell profile manager
#[derive(Debug)]
pub struct ShellProfileManager {
    profiles: Vec<ShellProfile>,
    default_profile_id: Option<Uuid>,
}

impl ShellProfileManager {
    /// Create a new shell profile manager
    pub fn new() -> Self {
        Self {
            profiles: Vec::new(),
            default_profile_id: None,
        }
    }

    /// Add a profile
    pub fn add_profile(&mut self, profile: ShellProfile) -> Uuid {
        let id = profile.id;
        self.profiles.push(profile);

        // Set as default if first profile
        if self.profiles.len() == 1 {
            self.default_profile_id = Some(id);
        }

        id
    }

    /// Remove a profile
    pub fn remove_profile(&mut self, id: Uuid) -> bool {
        if let Some(pos) = self.profiles.iter().position(|p| p.id == id) {
            self.profiles.remove(pos);

            // Update default if removed
            if self.default_profile_id == Some(id) {
                self.default_profile_id = self.profiles.first().map(|p| p.id);
            }

            true
        } else {
            false
        }
    }

    /// Get profile by ID
    pub fn get_profile(&self, id: Uuid) -> Option<&ShellProfile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    /// Get profile by ID (mutable)
    pub fn get_profile_mut(&mut self, id: Uuid) -> Option<&mut ShellProfile> {
        self.profiles.iter_mut().find(|p| p.id == id)
    }

    /// Get all profiles
    pub fn profiles(&self) -> &[ShellProfile] {
        &self.profiles
    }

    /// Set default profile
    pub fn set_default(&mut self, id: Uuid) -> bool {
        if self.profiles.iter().any(|p| p.id == id) {
            self.default_profile_id = Some(id);
            true
        } else {
            false
        }
    }

    /// Get default profile
    pub fn default_profile(&self) -> Option<&ShellProfile> {
        self.default_profile_id
            .and_then(|id| self.get_profile(id))
    }

    /// Get default profile (mutable)
    pub fn default_profile_mut(&mut self) -> Option<&mut ShellProfile> {
        let id = self.default_profile_id?;
        self.get_profile_mut(id)
    }

    /// Find profiles by shell type
    pub fn find_by_shell_type(&self, shell_type: ShellType) -> Vec<&ShellProfile> {
        self.profiles
            .iter()
            .filter(|p| p.shell_type == shell_type)
            .collect()
    }

    /// Search profiles by name
    pub fn search(&self, query: &str) -> Vec<&ShellProfile> {
        let query_lower = query.to_lowercase();
        self.profiles
            .iter()
            .filter(|p| p.name.to_lowercase().contains(&query_lower))
            .collect()
    }
}

impl Default for ShellProfileManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_shell_profile_creation() {
        let profile = ShellProfile::new(
            "Test Bash".to_string(),
            ShellType::Bash,
            "/bin/bash".to_string(),
        );

        assert_eq!(profile.name, "Test Bash");
        assert_eq!(profile.shell_type, ShellType::Bash);
        assert_eq!(profile.path, "/bin/bash");
    }

    #[test]
    fn test_shell_type_detection() {
        assert_eq!(ShellType::Bash.display_name(), "Bash");
        assert!(ShellType::Bash.is_unix());
        assert!(!ShellType::Bash.is_windows());

        assert!(ShellType::PowerShell.is_windows());
        assert!(!ShellType::PowerShell.is_unix());
    }

    #[test]
    fn test_shell_profile_manager() {
        let mut manager = ShellProfileManager::new();

        let profile = ShellProfile::new(
            "Test".to_string(),
            ShellType::Bash,
            "/bin/bash".to_string(),
        );

        let id = manager.add_profile(profile);
        assert_eq!(manager.profiles().len(), 1);
        assert!(manager.get_profile(id).is_some());
    }

    #[test]
    fn test_shell_profile_default() {
        let mut manager = ShellProfileManager::new();

        let profile1 = ShellProfile::new(
            "Profile 1".to_string(),
            ShellType::Bash,
            "/bin/bash".to_string(),
        );
        let profile2 = ShellProfile::new(
            "Profile 2".to_string(),
            ShellType::Zsh,
            "/bin/zsh".to_string(),
        );

        let id1 = manager.add_profile(profile1);
        let id2 = manager.add_profile(profile2);

        // First profile should be default
        assert_eq!(manager.default_profile().unwrap().id, id1);

        // Change default
        manager.set_default(id2);
        assert_eq!(manager.default_profile().unwrap().id, id2);
    }

    #[test]
    fn test_shell_profile_search() {
        let mut manager = ShellProfileManager::new();

        manager.add_profile(ShellProfile::new(
            "My Bash".to_string(),
            ShellType::Bash,
            "/bin/bash".to_string(),
        ));
        manager.add_profile(ShellProfile::new(
            "My Zsh".to_string(),
            ShellType::Zsh,
            "/bin/zsh".to_string(),
        ));
        manager.add_profile(ShellProfile::new(
            "Other".to_string(),
            ShellType::Sh,
            "/bin/sh".to_string(),
        ));

        let results = manager.search("my");
        assert_eq!(results.len(), 2);
    }

    #[test]
    fn test_shell_profile_find_by_type() {
        let mut manager = ShellProfileManager::new();

        manager.add_profile(ShellProfile::new(
            "Bash 1".to_string(),
            ShellType::Bash,
            "/bin/bash".to_string(),
        ));
        manager.add_profile(ShellProfile::new(
            "Bash 2".to_string(),
            ShellType::Bash,
            "/usr/bin/bash".to_string(),
        ));
        manager.add_profile(ShellProfile::new(
            "Zsh".to_string(),
            ShellType::Zsh,
            "/bin/zsh".to_string(),
        ));

        let bash_profiles = manager.find_by_shell_type(ShellType::Bash);
        assert_eq!(bash_profiles.len(), 2);
    }

    #[test]
    fn test_shell_profile_command_building() {
        let mut profile = ShellProfile::new(
            "Test".to_string(),
            ShellType::Bash,
            "/bin/bash".to_string(),
        );

        profile.use_login_shell = true;
        profile.add_argument("-c".to_string());
        profile.add_argument("echo hello".to_string());

        let args = profile.build_command();
        assert_eq!(args, vec!["-l", "-c", "echo hello"]);
    }
}