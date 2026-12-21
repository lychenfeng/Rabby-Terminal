pub mod config;
pub mod hotkeys;
pub mod theme;

pub use config::{AppSettings, SettingsManager, SyncSettings};
pub use hotkeys::{HotkeyManager, KeyBinding};
pub use tabby_core::mcp::{check_command, CommandDecision, McpSettings};
pub use theme::{Theme, ThemeManager};
