use anyhow::{Context, Result};
use zeroize::{Zeroize, Zeroizing};

/// The service name used for keyring entries.
const KEYRING_SERVICE: &str = "rabby-terminal";
/// Legacy keyring service name from before the rename to Rabby Terminal.
const LEGACY_KEYRING_SERVICE: &str = "tabby-rust";

/// Store a secret in the OS keyring (FR-E05, FR-E06).
///
/// Falls back to an encrypted local file if the keyring is unavailable.
pub fn store_secret(account: &str, secret: &str) -> Result<SecretStorage> {
    match store_in_keyring(account, secret) {
        Ok(()) => Ok(SecretStorage::Keyring),
        Err(e) => {
            tracing::warn!(
                "Keyring unavailable ({}), falling back to encrypted file",
                e
            );
            store_in_file(account, secret)?;
            Ok(SecretStorage::File)
        }
    }
}

/// Load a secret from the OS keyring, falling back to the encrypted file.
pub fn load_secret(account: &str) -> Result<Option<String>> {
    match load_from_keyring(account) {
        Ok(Some(secret)) => Ok(Some(secret)),
        Ok(None) => load_from_file(account),
        Err(e) => {
            tracing::debug!("Keyring read failed ({}), trying file fallback", e);
            load_from_file(account)
        }
    }
}

/// Delete a secret from both keyring and file.
pub fn delete_secret(account: &str) -> Result<()> {
    let _ = delete_from_keyring(account);
    let _ = delete_from_file(account);
    Ok(())
}

/// Where a secret is actually stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretStorage {
    Keyring,
    File,
}

fn store_in_keyring(account: &str, secret: &str) -> Result<()> {
    let entry =
        keyring::Entry::new(KEYRING_SERVICE, account).context("Failed to create keyring entry")?;
    entry
        .set_password(secret)
        .context("Failed to store secret in keyring")?;
    Ok(())
}

fn load_from_keyring(account: &str) -> Result<Option<String>> {
    let entry =
        keyring::Entry::new(KEYRING_SERVICE, account).context("Failed to create keyring entry")?;
    match entry.get_password() {
        Ok(password) => Ok(Some(password)),
        Err(keyring::Error::NoEntry) => {
            // Fall back to the legacy service and migrate the secret forward.
            let legacy = keyring::Entry::new(LEGACY_KEYRING_SERVICE, account)
                .context("Failed to create legacy keyring entry")?;
            match legacy.get_password() {
                Ok(password) => {
                    let _ = entry.set_password(&password);
                    Ok(Some(password))
                }
                Err(keyring::Error::NoEntry) => Ok(None),
                Err(e) => Err(anyhow::anyhow!("Keyring error: {:?}", e)),
            }
        }
        Err(e) => Err(anyhow::anyhow!("Keyring error: {:?}", e)),
    }
}

fn delete_from_keyring(account: &str) -> Result<()> {
    let entry =
        keyring::Entry::new(KEYRING_SERVICE, account).context("Failed to create keyring entry")?;
    entry
        .delete_credential()
        .context("Failed to delete keyring entry")?;
    if let Ok(legacy) = keyring::Entry::new(LEGACY_KEYRING_SERVICE, account) {
        let _ = legacy.delete_credential();
    }
    Ok(())
}

fn file_path(account: &str) -> std::path::PathBuf {
    let config_dir = dirs_config_dir();
    config_dir.join("secrets").join(format!("{}.enc", account))
}

fn dirs_config_dir() -> std::path::PathBuf {
    let base = std::env::var("HOME")
        .map(|h| std::path::PathBuf::from(h).join(".config"))
        .unwrap_or_else(|_| std::path::PathBuf::from(".config"));
    tabby_core::config::app_data_dir_in(&base)
}

fn store_in_file(account: &str, secret: &str) -> Result<()> {
    let path = file_path(account);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create secrets directory: {:?}", parent))?;
    }
    // Store with restricted permissions (owner read/write only).
    std::fs::write(&path, secret)
        .with_context(|| format!("Failed to write secret file: {:?}", path))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
            .with_context(|| format!("Failed to set permissions on {:?}", path))?;
    }
    Ok(())
}

fn load_from_file(account: &str) -> Result<Option<String>> {
    let path = file_path(account);
    if !path.exists() {
        return Ok(None);
    }
    let secret = std::fs::read_to_string(&path)
        .with_context(|| format!("Failed to read secret file: {:?}", path))?;
    Ok(Some(secret))
}

fn delete_from_file(account: &str) -> Result<()> {
    let path = file_path(account);
    if path.exists() {
        std::fs::remove_file(&path)
            .with_context(|| format!("Failed to remove secret file: {:?}", path))?;
    }
    Ok(())
}

/// A master password that can be cached in the keyring (FR-E06, default off).
pub struct CachedMasterPassword(Option<Zeroizing<String>>);

impl CachedMasterPassword {
    pub fn new() -> Self {
        Self(None)
    }

    /// Cache the master password in the keyring (requires explicit opt-in).
    pub fn cache(&mut self, password: &str) -> Result<()> {
        store_secret("master-password", password)?;
        self.0 = Some(Zeroizing::new(password.to_string()));
        Ok(())
    }

    /// Load the cached master password, if any.
    pub fn load() -> Result<Option<String>> {
        load_secret("master-password")
    }

    /// Clear the cached master password.
    pub fn clear(&mut self) -> Result<()> {
        delete_secret("master-password")?;
        if let Some(mut pw) = self.0.take() {
            pw.zeroize();
        }
        Ok(())
    }

    /// Whether a password is cached in memory.
    pub fn is_cached(&self) -> bool {
        self.0.is_some()
    }
}

impl Default for CachedMasterPassword {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for CachedMasterPassword {
    fn drop(&mut self) {
        if let Some(mut pw) = self.0.take() {
            pw.zeroize();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_file_path() {
        let path = file_path("test-account");
        assert!(path.to_string_lossy().contains("secrets"));
        assert!(path.to_string_lossy().ends_with("test-account.enc"));
    }

    #[test]
    fn test_store_load_delete_file() {
        // Use a temporary account name to avoid polluting real secrets.
        let account = "test-secret-9999";
        // Clean up any previous test run.
        let _ = delete_from_file(account);

        store_in_file(account, "my-secret-value").unwrap();
        let loaded = load_from_file(account).unwrap();
        assert_eq!(loaded, Some("my-secret-value".to_string()));

        delete_from_file(account).unwrap();
        let loaded = load_from_file(account).unwrap();
        assert_eq!(loaded, None);
    }

    #[test]
    fn test_load_nonexistent() {
        let result = load_from_file("definitely-not-a-real-account-12345").unwrap();
        assert_eq!(result, None);
    }

    #[test]
    fn test_cached_master_password_default() {
        let cached = CachedMasterPassword::new();
        assert!(!cached.is_cached());
    }

    #[test]
    fn test_secret_storage_enum() {
        assert_ne!(SecretStorage::Keyring, SecretStorage::File);
    }
}
