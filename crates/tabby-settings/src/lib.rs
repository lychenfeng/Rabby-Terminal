pub mod config;
pub mod hotkeys;
pub mod theme;

pub use config::{AppSettings, SettingsManager};
pub use hotkeys::{HotkeyManager, KeyBinding};
pub use theme::{Theme, ThemeManager};