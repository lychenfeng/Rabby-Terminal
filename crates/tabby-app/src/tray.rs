use anyhow::{Context, Result};
use tabby_core::t;
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

/// Actions that can be triggered from the tray menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    NewTab,
    NewWindow,
    Settings,
    Quit,
}

/// Menu item ids used to dispatch tray actions.
pub const MENU_NEW_TAB: &str = "tray-new-tab";
pub const MENU_NEW_WINDOW: &str = "tray-new-window";
pub const MENU_SETTINGS: &str = "tray-settings";
pub const MENU_QUIT: &str = "tray-quit";

/// A system tray icon with a context menu (FR-PL02 / T-E01).
///
/// The tray runs on the platform's main thread requirement; this wrapper
/// keeps the `TrayIcon` alive and exposes menu event handling.
pub struct TrayManager {
    #[allow(dead_code)]
    tray: TrayIcon,
}

impl TrayManager {
    /// Build and install the tray icon with a context menu.
    ///
    /// Returns the manager (must be kept alive for the tray to persist).
    pub fn install() -> Result<Self> {
        let menu = Menu::new();

        let new_tab = MenuItem::with_id(MENU_NEW_TAB, t!("tray.new_tab"), true, None);
        let new_window = MenuItem::with_id(MENU_NEW_WINDOW, t!("tray.new_window"), true, None);
        let settings = MenuItem::with_id(MENU_SETTINGS, t!("tray.settings"), true, None);
        let quit = MenuItem::with_id(MENU_QUIT, t!("tray.quit"), true, None);
        let separator = PredefinedMenuItem::separator();

        menu.append(&new_tab)
            .context("Failed to append menu item")?;
        menu.append(&new_window)
            .context("Failed to append menu item")?;
        menu.append(&separator)
            .context("Failed to append separator")?;
        menu.append(&settings)
            .context("Failed to append menu item")?;
        menu.append(&quit).context("Failed to append menu item")?;

        // A simple 16x16 icon (solid blue square) as a placeholder.
        let icon = Self::placeholder_icon()?;

        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_icon(icon)
            .with_tooltip("Tabby-Rust")
            .build()
            .context("Failed to build tray icon")?;

        Ok(Self { tray })
    }

    /// Spawn a thread that polls for menu events and dispatches them
    /// to the provided callback. Returns the join handle.
    pub fn spawn_event_listener<F>(callback: F) -> std::thread::JoinHandle<()>
    where
        F: Fn(TrayAction) + Send + Sync + 'static,
    {
        std::thread::spawn(move || {
            let receiver = MenuEvent::receiver();
            loop {
                match receiver.try_recv() {
                    Ok(event) => {
                        let action = match event.id().0.as_str() {
                            MENU_NEW_TAB => Some(TrayAction::NewTab),
                            MENU_NEW_WINDOW => Some(TrayAction::NewWindow),
                            MENU_SETTINGS => Some(TrayAction::Settings),
                            MENU_QUIT => Some(TrayAction::Quit),
                            _ => None,
                        };
                        if let Some(action) = action {
                            callback(action);
                        }
                    }
                    Err(_) => {
                        // No event; sleep briefly to avoid busy-looping.
                        std::thread::sleep(std::time::Duration::from_millis(50));
                    }
                }
            }
        })
    }

    /// Create a simple placeholder icon (solid color square).
    fn placeholder_icon() -> Result<Icon> {
        let size = 16u32;
        // Simple blue-ish square with the Tabby accent color (#007acc).
        let mut rgba = Vec::with_capacity((size * size * 4) as usize);
        for _ in 0..(size * size) {
            rgba.extend_from_slice(&[0x00, 0x7a, 0xcc, 0xff]);
        }
        Icon::from_rgba(rgba, size, size).context("Failed to create tray icon")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tray_action_equality() {
        assert_eq!(TrayAction::NewTab, TrayAction::NewTab);
        assert_ne!(TrayAction::NewTab, TrayAction::Quit);
    }

    #[test]
    fn test_menu_ids_distinct() {
        assert_ne!(MENU_NEW_TAB, MENU_NEW_WINDOW);
        assert_ne!(MENU_SETTINGS, MENU_QUIT);
    }

    #[test]
    fn test_placeholder_icon() {
        let icon = TrayManager::placeholder_icon();
        assert!(icon.is_ok());
    }

    #[test]
    #[ignore] // Requires a running desktop session with a system tray.
    fn test_tray_install() {
        // Only runs on systems with a tray; ignored in CI.
        let _manager = TrayManager::install();
    }
}
