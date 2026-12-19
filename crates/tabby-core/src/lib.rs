pub mod profile;
pub mod config;
pub mod tab;
pub mod split;
pub mod shell_profile;

pub use tab::{Tab, TabManager, TabPosition, TabState};
pub use split::{SplitDirection, SplitNode, SplitPane, SplitTree};
pub use shell_profile::{ShellProfile, ShellProfileManager, ShellType};