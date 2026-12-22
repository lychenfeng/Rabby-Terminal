pub mod account;
pub mod config;
pub mod extension;
pub mod extension_loader;
pub mod group;
pub mod i18n;
pub mod mcp;
pub mod profile;
pub mod redact;
pub mod shell_profile;
pub mod split;
pub mod tab;
pub mod tombstone;
pub mod vault;

pub use account::{Account, AccountAuthType};
pub use extension::{
    check_compatibility, Extension, ExtensionCommand, ExtensionHost, ProfileProviderInfo, SemVer,
    SettingsPageInfo, ThemeInfo, EXTENSION_API_VERSION,
};
pub use extension_loader::{
    default_extension_dir, discover_extensions, load_extensions, DiscoveredExtension,
    ExtensionManifest,
};
pub use group::Group;
pub use redact::{init_global_redactor, redact_message, RedactLayer, Redactor};
pub use shell_profile::{ShellProfile, ShellProfileManager, ShellType};
pub use split::{SplitDirection, SplitNode, SplitPane, SplitTree};
pub use tab::{Tab, TabManager, TabPosition, TabState};
pub use tombstone::{Tombstone, TombstoneKind};
pub use vault::{KdfParams, Secret, Vault, VaultFile};
