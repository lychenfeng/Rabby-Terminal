pub mod profile;
pub mod group;
pub mod config;
pub mod tab;
pub mod split;
pub mod shell_profile;
pub mod vault;
pub mod extension;
pub mod extension_loader;
pub mod redact;

pub use tab::{Tab, TabManager, TabPosition, TabState};
pub use group::Group;
pub use split::{SplitDirection, SplitNode, SplitPane, SplitTree};
pub use shell_profile::{ShellProfile, ShellProfileManager, ShellType};
pub use vault::{KdfParams, Secret, Vault, VaultFile};
pub use extension::{
    Extension, ExtensionCommand, ExtensionHost, ProfileProviderInfo, SemVer, SettingsPageInfo,
    ThemeInfo, EXTENSION_API_VERSION, check_compatibility,
};
pub use extension_loader::{
    DiscoveredExtension, ExtensionManifest, default_extension_dir, discover_extensions,
    load_extensions,
};
pub use redact::{Redactor, RedactLayer, init_global_redactor, redact_message};