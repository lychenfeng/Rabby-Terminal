use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Tab position
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TabPosition {
    Top,
    Bottom,
    Left,
    Right,
}

impl Default for TabPosition {
    fn default() -> Self {
        Self::Top
    }
}

/// Tab state
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TabState {
    Active,
    Inactive,
    Closing,
}

/// Terminal tab
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tab {
    pub id: Uuid,
    pub title: String,
    pub profile_id: Option<Uuid>,
    pub state: TabState,
    pub created_at: String,
    pub sort_index: i32,
}

impl Tab {
    /// Create a new tab
    pub fn new(title: String) -> Self {
        let now = chrono::Utc::now().to_rfc3339();
        Self {
            id: Uuid::new_v4(),
            title,
            profile_id: None,
            state: TabState::Inactive,
            created_at: now,
            sort_index: 0,
        }
    }

    /// Create a new tab with profile
    pub fn with_profile(title: String, profile_id: Uuid) -> Self {
        let now = chrono::Utc::now().to_rfc3339();
        Self {
            id: Uuid::new_v4(),
            title,
            profile_id: Some(profile_id),
            state: TabState::Inactive,
            created_at: now,
            sort_index: 0,
        }
    }

    /// Set tab title
    pub fn set_title(&mut self, title: String) {
        self.title = title;
    }

    /// Set tab state
    pub fn set_state(&mut self, state: TabState) {
        self.state = state;
    }

    /// Check if tab is active
    pub fn is_active(&self) -> bool {
        self.state == TabState::Active
    }

    /// Check if tab is closing
    pub fn is_closing(&self) -> bool {
        self.state == TabState::Closing
    }
}

/// Tab manager for handling multiple tabs
#[derive(Debug)]
pub struct TabManager {
    tabs: Vec<Tab>,
    active_tab_index: Option<usize>,
    position: TabPosition,
}

impl TabManager {
    /// Create a new tab manager
    pub fn new() -> Self {
        Self {
            tabs: Vec::new(),
            active_tab_index: None,
            position: TabPosition::default(),
        }
    }

    /// Add a new tab
    pub fn add_tab(&mut self, tab: Tab) -> Uuid {
        let id = tab.id;
        self.tabs.push(tab);

        // If this is the first tab, make it active
        if self.tabs.len() == 1 {
            self.active_tab_index = Some(0);
            if let Some(tab) = self.tabs.first_mut() {
                tab.set_state(TabState::Active);
            }
        }

        id
    }

    /// Close a tab by ID
    pub fn close_tab(&mut self, id: Uuid) -> bool {
        if let Some(index) = self.tabs.iter().position(|t| t.id == id) {
            self.tabs.remove(index);

            // Update active tab index
            if self.tabs.is_empty() {
                self.active_tab_index = None;
            } else if let Some(active) = self.active_tab_index {
                if active >= self.tabs.len() {
                    self.active_tab_index = Some(self.tabs.len() - 1);
                } else if active == index {
                    // Active tab was closed, activate previous or next
                    if self.tabs.is_empty() {
                        self.active_tab_index = None;
                    } else {
                        let new_index = if index > 0 { index - 1 } else { 0 };
                        self.active_tab_index = Some(new_index);
                    }
                } else if active > index {
                    // Active tab index needs adjustment
                    self.active_tab_index = Some(active - 1);
                }
            }

            // Update states
            self.update_tab_states();

            true
        } else {
            false
        }
    }

    /// Switch to tab by ID
    pub fn switch_tab(&mut self, id: Uuid) -> bool {
        if let Some(index) = self.tabs.iter().position(|t| t.id == id) {
            self.active_tab_index = Some(index);
            self.update_tab_states();
            true
        } else {
            false
        }
    }

    /// Switch to next tab
    pub fn next_tab(&mut self) {
        if self.tabs.is_empty() {
            return;
        }

        let current = self.active_tab_index.unwrap_or(0);
        let next = (current + 1) % self.tabs.len();
        self.active_tab_index = Some(next);
        self.update_tab_states();
    }

    /// Switch to previous tab
    pub fn prev_tab(&mut self) {
        if self.tabs.is_empty() {
            return;
        }

        let current = self.active_tab_index.unwrap_or(0);
        let prev = if current == 0 {
            self.tabs.len() - 1
        } else {
            current - 1
        };
        self.active_tab_index = Some(prev);
        self.update_tab_states();
    }

    /// Get active tab
    pub fn active_tab(&self) -> Option<&Tab> {
        self.active_tab_index.and_then(|i| self.tabs.get(i))
    }

    /// Get active tab mutable
    pub fn active_tab_mut(&mut self) -> Option<&mut Tab> {
        self.active_tab_index.and_then(|i| self.tabs.get_mut(i))
    }

    /// Get tab by ID
    pub fn get_tab(&self, id: Uuid) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.id == id)
    }

    /// Get all tabs
    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    /// Get tab count
    pub fn tab_count(&self) -> usize {
        self.tabs.len()
    }

    /// Set tab position
    pub fn set_position(&mut self, position: TabPosition) {
        self.position = position;
    }

    /// Get tab position
    pub fn position(&self) -> TabPosition {
        self.position
    }

    /// Reorder tabs
    pub fn reorder_tab(&mut self, from_index: usize, to_index: usize) {
        if from_index < self.tabs.len() && to_index < self.tabs.len() {
            let tab = self.tabs.remove(from_index);
            self.tabs.insert(to_index, tab);

            // Update active tab index if needed
            if let Some(active) = self.active_tab_index {
                if active == from_index {
                    self.active_tab_index = Some(to_index);
                } else if from_index < active && active <= to_index {
                    self.active_tab_index = Some(active - 1);
                } else if to_index <= active && active < from_index {
                    self.active_tab_index = Some(active + 1);
                }
            }
        }
    }

    /// Update tab states based on active index
    fn update_tab_states(&mut self) {
        for (index, tab) in self.tabs.iter_mut().enumerate() {
            if Some(index) == self.active_tab_index {
                tab.set_state(TabState::Active);
            } else {
                tab.set_state(TabState::Inactive);
            }
        }
    }

    /// Close all tabs
    pub fn close_all_tabs(&mut self) {
        self.tabs.clear();
        self.active_tab_index = None;
    }
}

impl Default for TabManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tab_creation() {
        let tab = Tab::new("Test Tab".to_string());
        assert_eq!(tab.title, "Test Tab");
        assert_eq!(tab.state, TabState::Inactive);
    }

    #[test]
    fn test_tab_manager_add() {
        let mut manager = TabManager::new();
        let tab = Tab::new("Tab 1".to_string());
        let id = manager.add_tab(tab);

        assert_eq!(manager.tab_count(), 1);
        assert!(manager.get_tab(id).is_some());
    }

    #[test]
    fn test_tab_manager_close() {
        let mut manager = TabManager::new();
        let tab1 = Tab::new("Tab 1".to_string());
        let tab2 = Tab::new("Tab 2".to_string());

        let id1 = manager.add_tab(tab1);
        let id2 = manager.add_tab(tab2);

        assert_eq!(manager.tab_count(), 2);

        manager.close_tab(id1);
        assert_eq!(manager.tab_count(), 1);
        assert!(manager.get_tab(id1).is_none());
        assert!(manager.get_tab(id2).is_some());
    }

    #[test]
    fn test_tab_manager_switch() {
        let mut manager = TabManager::new();
        let tab1 = Tab::new("Tab 1".to_string());
        let tab2 = Tab::new("Tab 2".to_string());

        let id1 = manager.add_tab(tab1);
        let id2 = manager.add_tab(tab2);

        // First tab should be active
        assert!(manager.active_tab().unwrap().is_active());

        // Switch to second tab
        manager.switch_tab(id2);

        // The active tab should now be tab2 and it should be active
        let active = manager.active_tab().unwrap();
        assert_eq!(active.id, id2);
        assert!(active.is_active());

        // Tab1 should now be inactive
        let tab1 = manager.get_tab(id1).unwrap();
        assert!(!tab1.is_active());
    }

    #[test]
    fn test_tab_manager_next_prev() {
        let mut manager = TabManager::new();
        let tab1 = Tab::new("Tab 1".to_string());
        let tab2 = Tab::new("Tab 2".to_string());
        let tab3 = Tab::new("Tab 3".to_string());

        manager.add_tab(tab1);
        manager.add_tab(tab2);
        manager.add_tab(tab3);

        // Should start at first tab
        assert_eq!(manager.active_tab().unwrap().title, "Tab 1");

        manager.next_tab();
        assert_eq!(manager.active_tab().unwrap().title, "Tab 2");

        manager.next_tab();
        assert_eq!(manager.active_tab().unwrap().title, "Tab 3");

        manager.next_tab(); // Should wrap to first
        assert_eq!(manager.active_tab().unwrap().title, "Tab 1");

        manager.prev_tab(); // Should wrap to last
        assert_eq!(manager.active_tab().unwrap().title, "Tab 3");
    }

    #[test]
    fn test_tab_position() {
        let mut manager = TabManager::new();
        assert_eq!(manager.position(), TabPosition::Top);

        manager.set_position(TabPosition::Bottom);
        assert_eq!(manager.position(), TabPosition::Bottom);
    }

    #[test]
    fn test_reorder_tabs() {
        let mut manager = TabManager::new();
        let tab1 = Tab::new("Tab 1".to_string());
        let tab2 = Tab::new("Tab 2".to_string());
        let tab3 = Tab::new("Tab 3".to_string());

        manager.add_tab(tab1);
        manager.add_tab(tab2);
        manager.add_tab(tab3);

        // Reorder: move first to last
        manager.reorder_tab(0, 2);

        assert_eq!(manager.tabs()[0].title, "Tab 2");
        assert_eq!(manager.tabs()[1].title, "Tab 3");
        assert_eq!(manager.tabs()[2].title, "Tab 1");
    }

    #[test]
    fn test_close_all() {
        let mut manager = TabManager::new();
        manager.add_tab(Tab::new("Tab 1".to_string()));
        manager.add_tab(Tab::new("Tab 2".to_string()));

        assert_eq!(manager.tab_count(), 2);

        manager.close_all_tabs();
        assert_eq!(manager.tab_count(), 0);
        assert!(manager.active_tab().is_none());
    }
}
