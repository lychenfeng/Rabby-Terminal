use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Key modifier
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Modifier {
    Ctrl,
    Shift,
    Alt,
    Super,
}

/// Key binding
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct KeyBinding {
    pub key: String,
    pub modifiers: Vec<Modifier>,
    pub command: String,
}

impl KeyBinding {
    pub fn new(key: String, modifiers: Vec<Modifier>, command: String) -> Self {
        Self {
            key,
            modifiers,
            command,
        }
    }

    pub fn with_modifiers(mut self, modifiers: Vec<Modifier>) -> Self {
        self.modifiers = modifiers;
        self
    }

    /// Check if this binding matches a key press
    pub fn matches(&self, key: &str, modifiers: &[Modifier]) -> bool {
        self.key.eq_ignore_ascii_case(key)
            && self.modifiers.len() == modifiers.len()
            && self.modifiers.iter().all(|m| modifiers.contains(m))
    }
}

/// Hotkey manager
#[derive(Debug)]
pub struct HotkeyManager {
    bindings: Vec<KeyBinding>,
    command_map: HashMap<String, Vec<KeyBinding>>,
}

impl HotkeyManager {
    pub fn new() -> Self {
        Self {
            bindings: Vec::new(),
            command_map: HashMap::new(),
        }
    }

    /// Add a key binding
    pub fn add_binding(&mut self, binding: KeyBinding) {
        let command = binding.command.clone();
        self.command_map
            .entry(command)
            .or_insert_with(Vec::new)
            .push(binding.clone());
        self.bindings.push(binding);
    }

    /// Remove a key binding
    pub fn remove_binding(&mut self, command: &str) -> bool {
        if let Some(bindings) = self.command_map.remove(command) {
            self.bindings.retain(|b| b.command != command);
            true
        } else {
            false
        }
    }

    /// Get bindings for a command
    pub fn get_bindings(&self, command: &str) -> Vec<&KeyBinding> {
        self.command_map
            .get(command)
            .map(|bindings| bindings.iter().collect())
            .unwrap_or_default()
    }

    /// Find binding for a key press
    pub fn find_binding(&self, key: &str, modifiers: &[Modifier]) -> Option<&KeyBinding> {
        self.bindings
            .iter()
            .find(|binding| binding.matches(key, modifiers))
    }

    /// Get all bindings
    pub fn bindings(&self) -> &[KeyBinding] {
        &self.bindings
    }

    /// Get all commands
    pub fn commands(&self) -> Vec<&String> {
        self.command_map.keys().collect()
    }

    /// Clear all bindings
    pub fn clear(&mut self) {
        self.bindings.clear();
        self.command_map.clear();
    }
}

impl Default for HotkeyManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_key_binding_creation() {
        let binding = KeyBinding::new(
            "n".to_string(),
            vec![Modifier::Ctrl],
            "new_tab".to_string(),
        );

        assert_eq!(binding.key, "n");
        assert_eq!(binding.modifiers.len(), 1);
        assert_eq!(binding.command, "new_tab");
    }

    #[test]
    fn test_key_binding_matches() {
        let binding = KeyBinding::new(
            "n".to_string(),
            vec![Modifier::Ctrl],
            "new_tab".to_string(),
        );

        assert!(binding.matches("n", &[Modifier::Ctrl]));
        assert!(!binding.matches("n", &[Modifier::Shift]));
        assert!(!binding.matches("m", &[Modifier::Ctrl]));
    }

    #[test]
    fn test_hotkey_manager() {
        let mut manager = HotkeyManager::new();

        let binding = KeyBinding::new(
            "n".to_string(),
            vec![Modifier::Ctrl],
            "new_tab".to_string(),
        );

        manager.add_binding(binding);

        assert_eq!(manager.bindings().len(), 1);
        assert_eq!(manager.commands().len(), 1);
    }

    #[test]
    fn test_find_binding() {
        let mut manager = HotkeyManager::new();

        manager.add_binding(KeyBinding::new(
            "n".to_string(),
            vec![Modifier::Ctrl],
            "new_tab".to_string(),
        ));

        manager.add_binding(KeyBinding::new(
            "w".to_string(),
            vec![Modifier::Ctrl],
            "close_tab".to_string(),
        ));

        let found = manager.find_binding("n", &[Modifier::Ctrl]);
        assert!(found.is_some());
        assert_eq!(found.unwrap().command, "new_tab");
    }

    #[test]
    fn test_remove_binding() {
        let mut manager = HotkeyManager::new();

        manager.add_binding(KeyBinding::new(
            "n".to_string(),
            vec![Modifier::Ctrl],
            "new_tab".to_string(),
        ));

        assert!(manager.remove_binding("new_tab"));
        assert_eq!(manager.bindings().len(), 0);
    }

    #[test]
    fn test_get_bindings() {
        let mut manager = HotkeyManager::new();

        manager.add_binding(KeyBinding::new(
            "n".to_string(),
            vec![Modifier::Ctrl],
            "new_tab".to_string(),
        ));

        manager.add_binding(KeyBinding::new(
            "t".to_string(),
            vec![Modifier::Ctrl],
            "new_tab".to_string(),
        ));

        let bindings = manager.get_bindings("new_tab");
        assert_eq!(bindings.len(), 2);
    }
}