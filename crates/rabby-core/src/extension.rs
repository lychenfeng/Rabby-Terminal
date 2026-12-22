use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Semantic version for extension API compatibility.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SemVer {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl SemVer {
    pub fn new(major: u32, minor: u32, patch: u32) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }

    /// Check if this version is compatible with a required version.
    /// Compatible if major matches and this version >= required.
    pub fn is_compatible_with(&self, required: &SemVer) -> bool {
        self.major == required.major
            && (self.minor > required.minor
                || (self.minor == required.minor && self.patch >= required.patch))
    }
}

impl std::fmt::Display for SemVer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// The current extension API version.
pub const EXTENSION_API_VERSION: SemVer = SemVer {
    major: 1,
    minor: 0,
    patch: 0,
};

/// A command that an extension can register.
pub struct ExtensionCommand {
    pub id: String,
    pub title: String,
    pub category: String,
    pub handler: Box<dyn Fn() + Send + Sync>,
}

/// A profile provider that an extension can register.
#[derive(Debug, Clone)]
pub struct ProfileProviderInfo {
    pub id: String,
    pub name: String,
    pub description: String,
}

/// A settings page that an extension can register.
#[derive(Debug, Clone)]
pub struct SettingsPageInfo {
    pub id: String,
    pub title: String,
}

/// A theme/color scheme that an extension can register.
#[derive(Debug, Clone)]
pub struct ThemeInfo {
    pub id: String,
    pub name: String,
}

/// The extension host: registry of all extension-provided capabilities.
pub struct ExtensionHost {
    commands: HashMap<String, ExtensionCommand>,
    profile_providers: HashMap<String, ProfileProviderInfo>,
    settings_pages: HashMap<String, SettingsPageInfo>,
    themes: HashMap<String, ThemeInfo>,
    hotkeys: HashMap<String, Vec<String>>, // command_id -> key bindings
}

impl ExtensionHost {
    pub fn new() -> Self {
        Self {
            commands: HashMap::new(),
            profile_providers: HashMap::new(),
            settings_pages: HashMap::new(),
            themes: HashMap::new(),
            hotkeys: HashMap::new(),
        }
    }

    /// Register a command.
    pub fn register_command(&mut self, command: ExtensionCommand) {
        self.commands.insert(command.id.clone(), command);
    }

    /// Register a profile provider.
    pub fn register_profile_provider(&mut self, provider: ProfileProviderInfo) {
        self.profile_providers.insert(provider.id.clone(), provider);
    }

    /// Register a settings page.
    pub fn register_settings_page(&mut self, page: SettingsPageInfo) {
        self.settings_pages.insert(page.id.clone(), page);
    }

    /// Register a theme.
    pub fn register_theme(&mut self, theme: ThemeInfo) {
        self.themes.insert(theme.id.clone(), theme);
    }

    /// Register a hotkey binding for a command.
    pub fn register_hotkey(&mut self, command_id: &str, keys: Vec<String>) {
        self.hotkeys
            .entry(command_id.to_string())
            .or_default()
            .extend(keys);
    }

    /// Get a registered command by id.
    pub fn get_command(&self, id: &str) -> Option<&ExtensionCommand> {
        self.commands.get(id)
    }

    /// List all registered commands.
    pub fn commands(&self) -> impl Iterator<Item = &ExtensionCommand> {
        self.commands.values()
    }

    /// List all registered profile providers.
    pub fn profile_providers(&self) -> impl Iterator<Item = &ProfileProviderInfo> {
        self.profile_providers.values()
    }

    /// List all registered settings pages.
    pub fn settings_pages(&self) -> impl Iterator<Item = &SettingsPageInfo> {
        self.settings_pages.values()
    }

    /// List all registered themes.
    pub fn themes(&self) -> impl Iterator<Item = &ThemeInfo> {
        self.themes.values()
    }

    /// Get hotkey bindings for a command.
    pub fn hotkeys_for(&self, command_id: &str) -> Option<&Vec<String>> {
        self.hotkeys.get(command_id)
    }

    /// Execute a registered command by id.
    pub fn execute_command(&self, id: &str) -> bool {
        if let Some(command) = self.commands.get(id) {
            (command.handler)();
            true
        } else {
            false
        }
    }
}

impl Default for ExtensionHost {
    fn default() -> Self {
        Self::new()
    }
}

/// Trait that extensions implement to register their capabilities.
pub trait Extension: Send + Sync {
    /// The unique identifier of this extension.
    fn id(&self) -> &str;

    /// The display name of this extension.
    fn name(&self) -> &str;

    /// The version of this extension.
    fn version(&self) -> SemVer;

    /// The minimum extension API version this extension requires.
    fn required_api_version(&self) -> SemVer;

    /// Register this extension's capabilities with the host.
    fn register(&self, host: &mut ExtensionHost);
}

/// Check if an extension is compatible with the current API version.
pub fn check_compatibility(extension: &dyn Extension) -> Result<(), String> {
    let required = extension.required_api_version();
    if !EXTENSION_API_VERSION.is_compatible_with(&required) {
        return Err(format!(
            "Extension '{}' requires API version {} but host provides {}",
            extension.id(),
            required,
            EXTENSION_API_VERSION
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestExtension;

    impl Extension for TestExtension {
        fn id(&self) -> &str {
            "test-extension"
        }
        fn name(&self) -> &str {
            "Test Extension"
        }
        fn version(&self) -> SemVer {
            SemVer::new(1, 0, 0)
        }
        fn required_api_version(&self) -> SemVer {
            SemVer::new(1, 0, 0)
        }
        fn register(&self, host: &mut ExtensionHost) {
            host.register_command(ExtensionCommand {
                id: "test.hello".to_string(),
                title: "Hello".to_string(),
                category: "Test".to_string(),
                handler: Box::new(|| {}),
            });
            host.register_profile_provider(ProfileProviderInfo {
                id: "test.provider".to_string(),
                name: "Test Provider".to_string(),
                description: "A test profile provider".to_string(),
            });
        }
    }

    #[test]
    fn test_semver_compatibility() {
        let v100 = SemVer::new(1, 0, 0);
        let v101 = SemVer::new(1, 0, 1);
        let v110 = SemVer::new(1, 1, 0);
        let v200 = SemVer::new(2, 0, 0);

        assert!(v101.is_compatible_with(&v100));
        assert!(v110.is_compatible_with(&v100));
        assert!(v100.is_compatible_with(&v100));
        assert!(!v200.is_compatible_with(&v100)); // major mismatch
        assert!(!v100.is_compatible_with(&v110)); // this < required
    }

    #[test]
    fn test_extension_host_register_and_execute() {
        let mut host = ExtensionHost::new();
        let ext = TestExtension;
        ext.register(&mut host);

        assert!(host.get_command("test.hello").is_some());
        assert!(host.execute_command("test.hello"));
        assert!(!host.execute_command("nonexistent"));
    }

    #[test]
    fn test_extension_host_profile_provider() {
        let mut host = ExtensionHost::new();
        let ext = TestExtension;
        ext.register(&mut host);

        let providers: Vec<_> = host.profile_providers().collect();
        assert_eq!(providers.len(), 1);
        assert_eq!(providers[0].id, "test.provider");
    }

    #[test]
    fn test_compatibility_check() {
        let ext = TestExtension;
        assert!(check_compatibility(&ext).is_ok());
    }

    #[test]
    fn test_compatibility_check_fail() {
        struct IncompatibleExtension;
        impl Extension for IncompatibleExtension {
            fn id(&self) -> &str {
                "incompatible"
            }
            fn name(&self) -> &str {
                "Incompatible"
            }
            fn version(&self) -> SemVer {
                SemVer::new(99, 0, 0)
            }
            fn required_api_version(&self) -> SemVer {
                SemVer::new(99, 0, 0)
            }
            fn register(&self, _host: &mut ExtensionHost) {}
        }

        let ext = IncompatibleExtension;
        assert!(check_compatibility(&ext).is_err());
    }

    #[test]
    fn test_hotkey_registration() {
        let mut host = ExtensionHost::new();
        host.register_hotkey("test.hello", vec!["cmd-shift-h".to_string()]);
        assert_eq!(
            host.hotkeys_for("test.hello"),
            Some(&vec!["cmd-shift-h".to_string()])
        );
    }

    #[test]
    fn test_settings_page_and_theme() {
        let mut host = ExtensionHost::new();
        host.register_settings_page(SettingsPageInfo {
            id: "test.settings".to_string(),
            title: "Test Settings".to_string(),
        });
        host.register_theme(ThemeInfo {
            id: "test.theme".to_string(),
            name: "Test Theme".to_string(),
        });

        assert_eq!(host.settings_pages().count(), 1);
        assert_eq!(host.themes().count(), 1);
    }

    #[test]
    fn test_semver_display() {
        assert_eq!(SemVer::new(1, 2, 3).to_string(), "1.2.3");
    }
}
