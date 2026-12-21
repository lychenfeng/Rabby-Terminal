use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Known host entry
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnownHostEntry {
    pub hostname: String,
    pub key_type: String,
    pub key: String,
    pub timestamp: Option<String>,
}

/// Known hosts manager
#[derive(Debug)]
pub struct KnownHosts {
    entries: HashMap<String, Vec<KnownHostEntry>>,
    path: Option<PathBuf>,
}

impl KnownHosts {
    /// Create a new empty known hosts manager
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
            path: None,
        }
    }

    /// Create from file
    pub fn from_file(path: PathBuf) -> Result<Self> {
        let mut known_hosts = Self {
            entries: HashMap::new(),
            path: Some(path.clone()),
        };

        if path.exists() {
            known_hosts.load()?;
        }

        Ok(known_hosts)
    }

    /// Load known hosts from file
    pub fn load(&mut self) -> Result<()> {
        let path = self.path.as_ref().context("No path specified")?;

        if !path.exists() {
            return Ok(());
        }

        let content = std::fs::read_to_string(path).context("Failed to read known_hosts file")?;

        for line in content.lines() {
            let line = line.trim();

            // Skip empty lines and comments
            if line.is_empty() || line.starts_with('#') {
                continue;
            }

            // Parse line: hostname keytype key
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 3 {
                let entry = KnownHostEntry {
                    hostname: parts[0].to_string(),
                    key_type: parts[1].to_string(),
                    key: parts[2].to_string(),
                    timestamp: None,
                };

                self.entries
                    .entry(entry.hostname.clone())
                    .or_insert_with(Vec::new)
                    .push(entry);
            }
        }

        Ok(())
    }

    /// Save known hosts to file
    pub fn save(&self) -> Result<()> {
        let path = self.path.as_ref().context("No path specified")?;

        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .context("Failed to create directory for known_hosts")?;
        }

        let mut content = String::new();

        for (hostname, entries) in &self.entries {
            for entry in entries {
                content.push_str(&format!(
                    "{} {} {}\n",
                    entry.hostname, entry.key_type, entry.key
                ));
            }
        }

        std::fs::write(path, content).context("Failed to write known_hosts file")?;

        Ok(())
    }

    /// Add a host key
    pub fn add_host_key(&mut self, hostname: String, key_type: String, key: String) {
        let entry = KnownHostEntry {
            hostname: hostname.clone(),
            key_type,
            key,
            timestamp: Some(chrono::Utc::now().to_rfc3339()),
        };

        self.entries
            .entry(hostname)
            .or_insert_with(Vec::new)
            .push(entry);
    }

    /// Remove a host key
    pub fn remove_host_key(&mut self, hostname: &str, key: &str) -> bool {
        if let Some(entries) = self.entries.get_mut(hostname) {
            let initial_len = entries.len();
            entries.retain(|e| e.key != key);
            entries.len() != initial_len
        } else {
            false
        }
    }

    /// Check if host key exists
    pub fn has_host_key(&self, hostname: &str, key: &str) -> bool {
        self.entries
            .get(hostname)
            .map(|entries| entries.iter().any(|e| e.key == key))
            .unwrap_or(false)
    }

    /// Get host keys for hostname
    pub fn get_host_keys(&self, hostname: &str) -> Vec<&KnownHostEntry> {
        self.entries
            .get(hostname)
            .map(|entries| entries.iter().collect())
            .unwrap_or_default()
    }

    /// Verify host key
    pub fn verify_host_key(
        &self,
        hostname: &str,
        key_type: &str,
        key: &str,
    ) -> HostKeyVerification {
        if let Some(entries) = self.entries.get(hostname) {
            for entry in entries {
                if entry.key_type == key_type && entry.key == key {
                    return HostKeyVerification::Match;
                }
            }
            HostKeyVerification::Mismatch
        } else {
            HostKeyVerification::Unknown
        }
    }

    /// Get all hostnames
    pub fn hostnames(&self) -> Vec<&String> {
        self.entries.keys().collect()
    }

    /// Get entry count
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Check if empty
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Clear all entries
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

/// Host key verification result
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostKeyVerification {
    /// Host key matches known key
    Match,
    /// Host key doesn't match (potential MITM)
    Mismatch,
    /// Host key not in known_hosts
    Unknown,
}

impl Default for KnownHosts {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn test_known_hosts_creation() {
        let known_hosts = KnownHosts::new();
        assert!(known_hosts.is_empty());
    }

    #[test]
    fn test_add_host_key() {
        let mut known_hosts = KnownHosts::new();

        known_hosts.add_host_key(
            "example.com".to_string(),
            "ssh-rsa".to_string(),
            "AAAAB3NzaC1yc2E...".to_string(),
        );

        assert_eq!(known_hosts.len(), 1);
        assert!(known_hosts.has_host_key("example.com", "AAAAB3NzaC1yc2E..."));
    }

    #[test]
    fn test_remove_host_key() {
        let mut known_hosts = KnownHosts::new();

        known_hosts.add_host_key(
            "example.com".to_string(),
            "ssh-rsa".to_string(),
            "AAAAB3NzaC1yc2E...".to_string(),
        );

        assert!(known_hosts.remove_host_key("example.com", "AAAAB3NzaC1yc2E..."));
        assert!(!known_hosts.has_host_key("example.com", "AAAAB3NzaC1yc2E..."));
    }

    #[test]
    fn test_verify_host_key() {
        let mut known_hosts = KnownHosts::new();

        known_hosts.add_host_key(
            "example.com".to_string(),
            "ssh-rsa".to_string(),
            "AAAAB3NzaC1yc2E...".to_string(),
        );

        assert_eq!(
            known_hosts.verify_host_key("example.com", "ssh-rsa", "AAAAB3NzaC1yc2E..."),
            HostKeyVerification::Match
        );

        assert_eq!(
            known_hosts.verify_host_key("example.com", "ssh-rsa", "different-key"),
            HostKeyVerification::Mismatch
        );

        assert_eq!(
            known_hosts.verify_host_key("unknown.com", "ssh-rsa", "key"),
            HostKeyVerification::Unknown
        );
    }

    #[test]
    fn test_save_load() {
        let temp_dir = TempDir::new().unwrap();
        let path = temp_dir.path().join("known_hosts");

        let mut known_hosts = KnownHosts::new();
        known_hosts.path = Some(path.clone());

        known_hosts.add_host_key(
            "example.com".to_string(),
            "ssh-rsa".to_string(),
            "AAAAB3NzaC1yc2E...".to_string(),
        );

        known_hosts.save().unwrap();

        let mut loaded = KnownHosts::from_file(path).unwrap();
        assert_eq!(loaded.len(), 1);
        assert!(loaded.has_host_key("example.com", "AAAAB3NzaC1yc2E..."));
    }

    #[test]
    fn test_get_host_keys() {
        let mut known_hosts = KnownHosts::new();

        known_hosts.add_host_key(
            "example.com".to_string(),
            "ssh-rsa".to_string(),
            "key1".to_string(),
        );

        known_hosts.add_host_key(
            "example.com".to_string(),
            "ssh-ed25519".to_string(),
            "key2".to_string(),
        );

        let keys = known_hosts.get_host_keys("example.com");
        assert_eq!(keys.len(), 2);
    }
}
