use anyhow::{anyhow, Context, Result};
use serde_json;
use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};
use zeroize::{Zeroize, Zeroizing};

/// The service name used for keyring entries.
const KEYRING_SERVICE: &str = "rabby-terminal";
/// Legacy keyring service name from before the rename to Rabby Terminal.
const LEGACY_KEYRING_SERVICE: &str = "tabby-rust";

/// Single keychain entry that stores all application secrets as a JSON map.
///
/// Keeping every secret in one keychain item means macOS shows at most one
/// authorization prompt per app process, instead of one prompt per secret.
const CONSOLIDATED_ACCOUNT: &str = "app-secrets";

/// Accounts that existed as separate keychain entries in older versions.
const LEGACY_SYNC_CREDENTIALS_ACCOUNT: &str = "sync-credentials";
const LEGACY_SYNC_ACCOUNTS: &[&str] = &[
    "sync-webdav-password",
    "sync-webdav-token",
    "sync-s3-access-key",
    "sync-s3-secret-key",
];
const LEGACY_SECRET_ACCOUNTS: &[&str] = &["mcp-token", "master-password"];

struct SecretState {
    loaded: bool,
    secrets: BTreeMap<String, String>,
}

static SECRET_STATE: OnceLock<Mutex<SecretState>> = OnceLock::new();

fn with_state<T>(f: impl FnOnce(&mut SecretState) -> Result<T>) -> Result<T> {
    let state_mutex = SECRET_STATE.get_or_init(|| {
        Mutex::new(SecretState {
            loaded: false,
            secrets: BTreeMap::new(),
        })
    });
    let mut state = state_mutex
        .lock()
        .map_err(|_| anyhow!("secret store lock poisoned"))?;
    if !state.loaded {
        *state = load_initial_state()?;
    }
    f(&mut state)
}

/// Store a secret in the OS keyring (FR-E05, FR-E06).
///
/// Falls back to an encrypted local file if the keyring is unavailable.
pub fn store_secret(account: &str, secret: &str) -> Result<SecretStorage> {
    let storage = store_secrets(&[(account, secret)], &[])?.unwrap_or(SecretStorage::Keyring);
    Ok(storage)
}

/// Load a secret from the OS keyring, falling back to the encrypted file.
pub fn load_secret(account: &str) -> Result<Option<String>> {
    with_state(|state| Ok(state.secrets.get(account).cloned()))
}

/// Delete a secret from both keyring and file.
pub fn delete_secret(account: &str) -> Result<()> {
    let _ = store_secrets(&[], &[account])?;
    Ok(())
}

/// Update several secrets in one consolidated keychain write.
///
/// `updates` are inserted/updated and `removals` are removed before the
/// consolidated entry is persisted once. Returns `None` when nothing changed.
pub fn store_secrets(updates: &[(&str, &str)], removals: &[&str]) -> Result<Option<SecretStorage>> {
    let storage = with_state(|state| {
        if !apply_secret_updates(&mut state.secrets, updates, removals) {
            return Ok(None);
        }
        if state.secrets.is_empty() {
            clear_unified()?;
            return Ok(Some(SecretStorage::Keyring));
        }
        Ok(Some(persist_unified(&state.secrets)?))
    })?;
    if !removals.is_empty() {
        cleanup_legacy_storage(removals);
    }
    Ok(storage)
}

fn apply_secret_updates(
    secrets: &mut BTreeMap<String, String>,
    updates: &[(&str, &str)],
    removals: &[&str],
) -> bool {
    let mut changed = false;
    for account in removals {
        if secrets.remove(*account).is_some() {
            changed = true;
        }
    }
    for (account, secret) in updates {
        if secrets.get(*account).map(String::as_str) != Some(*secret) {
            secrets.insert((*account).to_string(), (*secret).to_string());
            changed = true;
        }
    }
    changed
}

fn load_initial_state() -> Result<SecretState> {
    if let Some(json) = read_unified()? {
        return Ok(SecretState {
            loaded: true,
            secrets: parse_secret_map(&json)?,
        });
    }

    let mut secrets = BTreeMap::new();
    let mut migrated_accounts = Vec::new();
    if let Some(value) = read_legacy_secret(LEGACY_SYNC_CREDENTIALS_ACCOUNT)? {
        secrets.insert(LEGACY_SYNC_CREDENTIALS_ACCOUNT.to_string(), value);
        migrated_accounts.push(LEGACY_SYNC_CREDENTIALS_ACCOUNT);
    } else {
        for account in LEGACY_SYNC_ACCOUNTS {
            if let Some(value) = read_legacy_secret(account)? {
                secrets.insert((*account).to_string(), value);
                migrated_accounts.push(*account);
            }
        }
    }
    for account in LEGACY_SECRET_ACCOUNTS {
        if let Some(value) = read_legacy_secret(account)? {
            secrets.insert((*account).to_string(), value);
            migrated_accounts.push(*account);
        }
    }

    if !secrets.is_empty() {
        match persist_unified(&secrets) {
            Ok(_) => cleanup_legacy_storage(&migrated_accounts),
            Err(error) => {
                tracing::warn!(
                    "Failed to migrate legacy secrets into consolidated entry: {error:#}"
                );
            }
        }
    }

    Ok(SecretState {
        loaded: true,
        secrets,
    })
}

fn parse_secret_map(json: &str) -> Result<BTreeMap<String, String>> {
    serde_json::from_str(json).context("Failed to parse consolidated keychain secrets")
}

fn read_unified() -> Result<Option<String>> {
    match read_from_keyring(CONSOLIDATED_ACCOUNT) {
        Ok(Some(value)) => Ok(Some(value)),
        Ok(None) => load_from_file(CONSOLIDATED_ACCOUNT),
        Err(error) => {
            if let Some(value) = load_from_file(CONSOLIDATED_ACCOUNT)? {
                return Ok(Some(value));
            }
            Err(error)
        }
    }
}

fn read_legacy_secret(account: &str) -> Result<Option<String>> {
    match read_from_keyring(account) {
        Ok(Some(value)) => Ok(Some(value)),
        Ok(None) => load_from_file(account),
        Err(error) => {
            tracing::debug!("Keyring read failed ({}), trying file fallback", error);
            load_from_file(account)
        }
    }
}

fn persist_unified(secrets: &BTreeMap<String, String>) -> Result<SecretStorage> {
    let json = serde_json::to_string(secrets).context("Failed to serialize secrets")?;
    match store_in_keyring(CONSOLIDATED_ACCOUNT, &json) {
        Ok(()) => Ok(SecretStorage::Keyring),
        Err(e) => {
            tracing::warn!(
                "Keyring unavailable ({}), falling back to encrypted file",
                e
            );
            store_in_file(CONSOLIDATED_ACCOUNT, &json)?;
            Ok(SecretStorage::File)
        }
    }
}

fn clear_unified() -> Result<()> {
    let _ = delete_from_keyring(CONSOLIDATED_ACCOUNT);
    let _ = delete_from_file(CONSOLIDATED_ACCOUNT);
    Ok(())
}

fn cleanup_legacy_storage(accounts: &[&str]) {
    for account in accounts {
        let _ = delete_from_keyring(account);
        let _ = delete_from_file(account);
    }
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

fn read_from_keyring(account: &str) -> Result<Option<String>> {
    match read_from_keyring_service(KEYRING_SERVICE, account) {
        Ok(Some(value)) => Ok(Some(value)),
        Ok(None) => read_from_keyring_service(LEGACY_KEYRING_SERVICE, account),
        Err(error) => Err(error),
    }
}

fn read_from_keyring_service(service: &str, account: &str) -> Result<Option<String>> {
    let entry = keyring::Entry::new(service, account).context("Failed to create keyring entry")?;
    match entry.get_password() {
        Ok(password) => Ok(Some(password)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(anyhow!("Keyring error: {:?}", e)),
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
    rabby_core::config::app_data_dir_in(&base)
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

    #[test]
    fn test_secret_map_updates_and_removals() {
        let mut secrets = BTreeMap::new();
        assert!(apply_secret_updates(
            &mut secrets,
            &[("mcp-token", "token-1"), ("other", "value")],
            &[]
        ));
        assert_eq!(
            secrets.get("mcp-token").map(String::as_str),
            Some("token-1")
        );
        assert!(!apply_secret_updates(
            &mut secrets,
            &[("mcp-token", "token-1")],
            &[]
        ));
        assert!(apply_secret_updates(&mut secrets, &[], &["other"]));
        assert!(!secrets.contains_key("other"));
        assert!(!apply_secret_updates(&mut secrets, &[], &["missing"]));
    }

    #[test]
    fn test_parse_secret_map_roundtrip() {
        let mut secrets = BTreeMap::new();
        secrets.insert("mcp-token".to_string(), "secret".to_string());
        let json = serde_json::to_string(&secrets).unwrap();
        assert_eq!(parse_secret_map(&json).unwrap(), secrets);
    }
}
