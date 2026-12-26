use anyhow::{bail, Context, Result};
use rabby_core::profile::{Profile, ProfileOptions};
use rabby_core::t;
use rabby_core::{Account, AccountAuthType, Secret, Tombstone, TombstoneKind, Vault};
use rabby_sync::models::{SecretKind, SecretRecord};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use uuid::Uuid;

const ACCOUNTS_KEY: &str = "accounts";
const VAULT_FILE_NAME: &str = "accounts.vault";

/// Decrypted contents of the account vault.
///
/// Stored as a single encrypted blob inside [`Vault`] (Argon2id +
/// XChaCha20-Poly1305, FR-SEC01/02). Only the non-secret metadata and the
/// password / key passphrase live here; nothing is written to `settings.yaml`.
#[derive(Debug, Default, Serialize, Deserialize)]
struct AccountBundle {
    #[serde(default)]
    accounts: Vec<Account>,
    /// Account id (string) -> password or private key passphrase.
    #[serde(default)]
    secrets: HashMap<String, String>,
    /// Deleted account ids kept until other devices apply the deletion.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    tombstones: Vec<Tombstone>,
}

/// Default path for the encrypted account vault.
pub fn default_vault_path() -> PathBuf {
    crate::portable::data_dir().join(VAULT_FILE_NAME)
}

/// Encrypted storage for saved accounts and their passwords / passphrases.
///
/// The vault is locked on startup and unlocked with the user's master
/// password. Unlock parameters (salt, Argon2id cost) live in the vault file so
/// the same file format works across devices (FR-E03).
pub struct AccountVault {
    vault: Vault,
    unlocked: bool,
    bundle: AccountBundle,
    master_password: Option<String>,
}

impl AccountVault {
    pub fn new(path: PathBuf) -> Self {
        Self {
            vault: Vault::new(path),
            unlocked: false,
            bundle: AccountBundle::default(),
            master_password: None,
        }
    }

    #[allow(dead_code)]
    pub fn path(&self) -> &Path {
        self.vault.path()
    }

    pub fn file_exists(&self) -> bool {
        self.vault.path().exists()
    }

    pub fn is_unlocked(&self) -> bool {
        self.unlocked
    }

    pub fn master_password(&self) -> Option<&str> {
        self.master_password.as_deref()
    }

    /// Read the decrypted account bundle from the underlying vault.
    fn read_bundle(&self) -> Result<AccountBundle> {
        match self.vault.get(ACCOUNTS_KEY) {
            Some(secret) => {
                let json = secret
                    .as_string()
                    .context(t!("account_vault.error.invalid_utf8"))?;
                if json.trim().is_empty() {
                    Ok(AccountBundle::default())
                } else {
                    serde_json::from_str(&json).context(t!("account_vault.error.parse_failed"))
                }
            }
            None => Ok(AccountBundle::default()),
        }
    }

    /// Unlock an existing vault, or create a new one when none exists.
    pub fn unlock(&mut self, password: &str) -> Result<()> {
        if password.is_empty() {
            bail!(t!("account_vault.error.master_password_empty"));
        }
        if self.vault.path().exists() {
            self.vault
                .unlock(password)
                .context(t!("account_vault.error.unlock_failed"))?;
        } else {
            self.vault
                .initialize(password)
                .context(t!("account_vault.error.create_failed"))?;
        }
        self.bundle = self.read_bundle()?;
        self.unlocked = true;
        self.master_password = Some(password.to_string());
        Ok(())
    }

    /// Re-encrypt the vault with a new master password (old password required).
    pub fn rekey(&mut self, old_password: &str, new_password: &str) -> Result<()> {
        if old_password.is_empty() {
            bail!(t!("account_vault.error.master_password_empty"));
        }
        if new_password.is_empty() {
            bail!(t!("account_vault.error.new_password_empty"));
        }
        if old_password == new_password {
            bail!(t!("account_vault.error.new_password_same"));
        }
        self.vault
            .rekey(old_password, new_password)
            .context(t!("account_vault.error.rekey_failed"))?;
        self.bundle = self.read_bundle()?;
        self.unlocked = true;
        self.master_password = Some(new_password.to_string());
        Ok(())
    }

    /// Lock the vault and drop decrypted contents from memory.
    pub fn lock(&mut self) {
        self.vault.lock();
        self.bundle = AccountBundle::default();
        self.unlocked = false;
        self.master_password = None;
    }

    /// Delete the local vault file and drop all decrypted state from memory.
    pub fn delete_local_file(&mut self) -> Result<()> {
        self.lock();
        let path = self.vault.path().to_path_buf();
        if path.exists() {
            std::fs::remove_file(&path)
                .with_context(|| format!("Failed to delete vault file: {path:?}"))?;
        }
        Ok(())
    }

    /// Saved accounts (empty while locked).
    pub fn accounts(&self) -> &[Account] {
        &self.bundle.accounts
    }

    pub fn account_with_secret(&self, account_id: Uuid) -> Option<(&Account, Option<&str>)> {
        let account = self
            .bundle
            .accounts
            .iter()
            .find(|account| account.id == account_id)?;
        let secret = self
            .bundle
            .secrets
            .get(&account_id.to_string())
            .map(String::as_str)
            .filter(|value| !value.is_empty());
        Some((account, secret))
    }

    fn persist(&mut self) -> Result<()> {
        if !self.unlocked {
            bail!(t!("account_vault.error.locked"));
        }
        let json = serde_json::to_string(&self.bundle)
            .context(t!("account_vault.error.serialize_failed"))?;
        self.vault
            .put(ACCOUNTS_KEY, Secret::from_string(&json))
            .context(t!("account_vault.error.write_failed"))?;
        Ok(())
    }

    /// Insert or update an account and its password / passphrase.
    pub fn upsert(&mut self, account: Account, secret: &str) -> Result<()> {
        if !self.unlocked {
            bail!(t!("account_vault.error.locked"));
        }
        self.bundle
            .tombstones
            .retain(|t| !t.matches(TombstoneKind::Account, account.id));
        if let Some(existing) = self
            .bundle
            .accounts
            .iter_mut()
            .find(|existing| existing.id == account.id)
        {
            *existing = account.clone();
        } else {
            self.bundle.accounts.push(account.clone());
        }
        let key = account.id.to_string();
        if secret.is_empty() {
            self.bundle.secrets.remove(&key);
        } else {
            self.bundle.secrets.insert(key, secret.to_string());
        }
        self.persist()
    }

    pub fn delete(&mut self, account_id: Uuid) -> Result<()> {
        if !self.unlocked {
            bail!(t!("account_vault.error.locked"));
        }
        self.bundle
            .accounts
            .retain(|account| account.id != account_id);
        self.bundle.secrets.remove(&account_id.to_string());
        self.bundle
            .tombstones
            .retain(|t| !t.matches(TombstoneKind::Account, account_id));
        self.bundle
            .tombstones
            .push(Tombstone::new(TombstoneKind::Account, account_id));
        self.persist()
    }

    /// Deleted account tombstones for the sync payload.
    pub fn sync_tombstones(&self) -> Vec<Tombstone> {
        self.bundle.tombstones.clone()
    }

    /// Snapshot accounts and their secrets as sync payload records (FR-D02).
    pub fn sync_snapshot(&self) -> (Vec<Account>, Vec<SecretRecord>) {
        let accounts = self.bundle.accounts.clone();
        let mut secrets = Vec::new();
        for account in &accounts {
            let Some(value) = self.bundle.secrets.get(&account.id.to_string()) else {
                continue;
            };
            if value.is_empty() {
                continue;
            }
            let kind = match account.auth_type {
                AccountAuthType::Password => SecretKind::Password,
                AccountAuthType::PrivateKey => SecretKind::PrivateKeyPassphrase,
            };
            secrets.push(SecretRecord {
                id: account.id,
                kind,
                ciphertext: value.as_bytes().to_vec(),
                meta: serde_json::json!({ "account_id": account.id.to_string() }),
            });
        }
        (accounts, secrets)
    }

    /// Apply accounts and secrets restored from a sync payload (FR-R01..R03).
    ///
    /// If the vault does not exist yet (fresh device restore), it is created
    /// with the sync master password so the restored accounts remain locally
    /// encrypted.
    pub fn apply_synced(
        &mut self,
        mut accounts: Vec<Account>,
        secrets: &[SecretRecord],
        tombstones: &[Tombstone],
        master_password: &str,
    ) -> Result<()> {
        if !self.unlocked {
            if master_password.is_empty() {
                bail!(t!("account_vault.error.locked_no_password"));
            }
            self.unlock(master_password)?;
        }
        let mut merged_tombstones = self.bundle.tombstones.clone();
        for tombstone in tombstones {
            if tombstone.kind != TombstoneKind::Account {
                continue;
            }
            if let Some(existing) = merged_tombstones
                .iter_mut()
                .find(|t| t.kind == tombstone.kind && t.id == tombstone.id)
            {
                if tombstone.is_newer_than(existing) {
                    *existing = tombstone.clone();
                }
            } else {
                merged_tombstones.push(tombstone.clone());
            }
        }
        accounts.retain(|account| {
            !merged_tombstones
                .iter()
                .any(|t| t.matches(TombstoneKind::Account, account.id))
        });
        let mut secret_map: HashMap<String, String> = HashMap::new();
        for record in secrets {
            if !matches!(
                record.kind,
                SecretKind::Password | SecretKind::PrivateKeyPassphrase
            ) {
                continue;
            }
            if !accounts.iter().any(|account| account.id == record.id) {
                continue;
            }
            let value = String::from_utf8(record.ciphertext.clone())
                .context(t!("account_vault.error.secrets_invalid_utf8"))?;
            if !value.is_empty() {
                secret_map.insert(record.id.to_string(), value);
            }
        }
        for account in &accounts {
            let key = account.id.to_string();
            if let std::collections::hash_map::Entry::Vacant(entry) = secret_map.entry(key.clone())
            {
                if let Some(existing) = self.bundle.secrets.get(&key) {
                    if !existing.is_empty() {
                        entry.insert(existing.clone());
                    }
                }
            }
        }
        self.bundle = AccountBundle {
            accounts,
            secrets: secret_map,
            tombstones: merged_tombstones,
        };
        self.persist()
    }
}

/// Apply a saved account's fields onto a profile clone (pure helper).
pub fn apply_account_to_profile(
    profile: &Profile,
    account: &Account,
    secret: Option<String>,
) -> Profile {
    let mut resolved = profile.clone();
    if let ProfileOptions::Ssh(ssh) = &mut resolved.options {
        ssh.user = Some(account.username.clone());
        match account.auth_type {
            AccountAuthType::Password => {
                ssh.password = secret.filter(|value| !value.is_empty());
                ssh.private_key_path = None;
                ssh.private_key_passphrase = None;
            }
            AccountAuthType::PrivateKey => {
                ssh.private_key_path = account.private_key_path.clone();
                ssh.private_key_passphrase = secret.filter(|value| !value.is_empty());
                ssh.password = None;
            }
        }
    }
    resolved
}

/// Resolve a profile's selected account into transient SSH credentials.
///
/// The returned clone is never persisted; secrets stay in the unlocked vault.
pub fn resolve_profile_with_account(profile: &Profile, vault: &AccountVault) -> Result<Profile> {
    let account_id = match &profile.options {
        ProfileOptions::Ssh(ssh) => ssh.account_id,
        _ => None,
    };
    let Some(account_id) = account_id else {
        return Ok(profile.clone());
    };
    if !vault.is_unlocked() {
        bail!(t!("account_vault.error.locked_unlock_in_settings"));
    }
    let (account, secret) = vault.account_with_secret(account_id).with_context(|| {
        t!(
            "account_vault.error.account_reference_missing",
            id = account_id
        )
    })?;
    Ok(apply_account_to_profile(
        profile,
        account,
        secret.map(str::to_string),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rabby_core::profile::ProfileOptions;

    #[test]
    fn test_apply_password_account() {
        let mut profile = Profile::new_ssh("Box".to_string(), "example.com".to_string());
        if let ProfileOptions::Ssh(ssh) = &mut profile.options {
            ssh.account_id = Some(Uuid::new_v4());
            ssh.password = Some("old".to_string());
            ssh.private_key_path = Some("/old/key".to_string());
        }
        let account = Account::new("Ops".to_string(), "deploy".to_string());
        let resolved = apply_account_to_profile(&profile, &account, Some("s3cret".to_string()));
        let ProfileOptions::Ssh(ssh) = &resolved.options else {
            panic!("expected ssh profile");
        };
        assert_eq!(ssh.user.as_deref(), Some("deploy"));
        assert_eq!(ssh.password.as_deref(), Some("s3cret"));
        assert!(ssh.private_key_path.is_none());
        assert!(ssh.private_key_passphrase.is_none());
    }

    #[test]
    fn test_apply_private_key_account() {
        let profile = Profile::new_ssh("Box".to_string(), "example.com".to_string());
        let account = Account::new("Admin".to_string(), "root".to_string())
            .with_auth_type(AccountAuthType::PrivateKey)
            .with_private_key_path(Some("~/.ssh/id_ed25519".to_string()));
        let resolved = apply_account_to_profile(&profile, &account, Some("pp".to_string()));
        let ProfileOptions::Ssh(ssh) = &resolved.options else {
            panic!("expected ssh profile");
        };
        assert_eq!(ssh.user.as_deref(), Some("root"));
        assert_eq!(ssh.private_key_path.as_deref(), Some("~/.ssh/id_ed25519"));
        assert_eq!(ssh.private_key_passphrase.as_deref(), Some("pp"));
        assert!(ssh.password.is_none());
    }

    #[test]
    fn test_resolve_profile_without_account_is_identity() {
        let dir = tempfile::TempDir::new().unwrap();
        let vault = AccountVault::new(dir.path().join("accounts.vault"));
        let profile = Profile::new_ssh("Box".to_string(), "example.com".to_string());
        let resolved = resolve_profile_with_account(&profile, &vault).unwrap();
        let ProfileOptions::Ssh(ssh) = &resolved.options else {
            panic!("expected ssh profile");
        };
        assert!(ssh.account_id.is_none());
        assert!(ssh.password.is_none());
    }

    #[test]
    fn test_resolve_profile_missing_account_errors() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut vault = AccountVault::new(dir.path().join("accounts.vault"));
        vault.unlock("master-pw").unwrap();
        let mut profile = Profile::new_ssh("Box".to_string(), "example.com".to_string());
        if let ProfileOptions::Ssh(ssh) = &mut profile.options {
            ssh.account_id = Some(Uuid::new_v4());
        }
        assert!(resolve_profile_with_account(&profile, &vault).is_err());
    }

    #[test]
    fn test_vault_encrypts_and_persists_accounts() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("accounts.vault");
        let mut vault = AccountVault::new(path.clone());
        assert!(!vault.file_exists());
        vault.unlock("master-pw").unwrap();
        assert!(vault.file_exists());
        let account = Account::new("Ops".to_string(), "deploy".to_string());
        let account_id = account.id;
        vault.upsert(account.clone(), "s3cret-password").unwrap();

        // On-disk vault must not contain plaintext account name or password.
        let raw = std::fs::read(&path).unwrap();
        let raw_text = String::from_utf8_lossy(&raw);
        assert!(!raw_text.contains("s3cret-password"));
        assert!(!raw_text.contains("deploy"));

        // A fresh instance stays locked until the correct password is given.
        let mut reloaded = AccountVault::new(path.clone());
        assert!(!reloaded.is_unlocked());
        assert!(reloaded.accounts().is_empty());
        assert!(reloaded.unlock("wrong-pw").is_err());
        assert!(!reloaded.is_unlocked());
        reloaded.unlock("master-pw").unwrap();
        let (account, secret) = reloaded.account_with_secret(account_id).unwrap();
        assert_eq!(account.username, "deploy");
        assert_eq!(secret, Some("s3cret-password"));
    }

    #[test]
    fn test_vault_delete_local_file() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("accounts.vault");
        let mut vault = AccountVault::new(path.clone());
        vault.unlock("master-pw").unwrap();
        vault
            .upsert(Account::new("A".to_string(), "a".to_string()), "pw")
            .unwrap();
        assert!(path.exists());

        vault.delete_local_file().unwrap();
        assert!(!path.exists());
        assert!(!vault.file_exists());
        assert!(!vault.is_unlocked());
        assert!(vault.accounts().is_empty());
        assert!(vault.master_password().is_none());
    }

    #[test]
    fn test_vault_lock_clears_memory() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut vault = AccountVault::new(dir.path().join("accounts.vault"));
        vault.unlock("master-pw").unwrap();
        vault
            .upsert(Account::new("A".to_string(), "a".to_string()), "pw")
            .unwrap();
        assert_eq!(vault.accounts().len(), 1);
        vault.lock();
        assert!(!vault.is_unlocked());
        assert!(vault.accounts().is_empty());
        assert!(vault.master_password().is_none());
    }

    #[test]
    fn test_vault_delete_account_persists() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("accounts.vault");
        let mut vault = AccountVault::new(path.clone());
        vault.unlock("master-pw").unwrap();
        let account = Account::new("A".to_string(), "a".to_string());
        let id = account.id;
        vault.upsert(account, "pw").unwrap();
        vault.delete(id).unwrap();

        let mut reloaded = AccountVault::new(path);
        reloaded.unlock("master-pw").unwrap();
        assert!(reloaded.accounts().is_empty());
    }

    #[test]
    fn test_vault_sync_snapshot_and_apply() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut source = AccountVault::new(dir.path().join("source.vault"));
        source.unlock("master-pw").unwrap();
        let account = Account::new("Ops".to_string(), "deploy".to_string());
        let id = account.id;
        source.upsert(account, "pw-123").unwrap();
        let (accounts, secrets) = source.sync_snapshot();
        assert_eq!(accounts.len(), 1);
        assert_eq!(secrets.len(), 1);
        assert_eq!(secrets[0].id, id);
        assert_eq!(secrets[0].ciphertext, b"pw-123");

        // Fresh device: applying the snapshot creates a local encrypted vault.
        let target_path = dir.path().join("target.vault");
        let mut target = AccountVault::new(target_path.clone());
        target
            .apply_synced(accounts.clone(), &secrets, &[], "master-pw")
            .unwrap();
        assert!(target.is_unlocked());
        assert!(target_path.exists());
        let (restored, secret) = target.account_with_secret(id).unwrap();
        assert_eq!(restored.username, "deploy");
        assert_eq!(secret, Some("pw-123"));

        // Re-open target with the same master password.
        let mut reopened = AccountVault::new(target_path);
        reopened.unlock("master-pw").unwrap();
        assert_eq!(reopened.accounts().len(), 1);
    }

    #[test]
    fn test_vault_rekey_preserves_accounts() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("accounts.vault");
        let mut vault = AccountVault::new(path.clone());
        vault.unlock("old-pw").unwrap();
        let account = Account::new("Ops".to_string(), "deploy".to_string());
        let account_id = account.id;
        vault.upsert(account, "s3cret").unwrap();

        vault.rekey("old-pw", "new-pw").unwrap();
        assert_eq!(vault.master_password(), Some("new-pw"));
        assert_eq!(vault.accounts().len(), 1);
        let (_, secret) = vault.account_with_secret(account_id).unwrap();
        assert_eq!(secret, Some("s3cret"));

        let mut reopened = AccountVault::new(path.clone());
        assert!(reopened.unlock("old-pw").is_err());
        reopened.unlock("new-pw").unwrap();
        let (account, secret) = reopened.account_with_secret(account_id).unwrap();
        assert_eq!(account.username, "deploy");
        assert_eq!(secret, Some("s3cret"));
    }

    #[test]
    fn test_vault_rekey_validates_passwords() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut vault = AccountVault::new(dir.path().join("accounts.vault"));
        vault.unlock("old-pw").unwrap();
        vault
            .upsert(Account::new("A".to_string(), "a".to_string()), "pw")
            .unwrap();

        assert!(vault.rekey("wrong-pw", "new-pw").is_err());
        assert!(vault.rekey("old-pw", "").is_err());
        assert!(vault.rekey("old-pw", "old-pw").is_err());
        assert!(vault.unlock("new-pw").is_err());
        assert!(vault.unlock("old-pw").is_ok());
    }

    #[test]
    fn test_vault_rekey_while_locked() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("accounts.vault");
        let mut vault = AccountVault::new(path.clone());
        vault.unlock("old-pw").unwrap();
        let account = Account::new("A".to_string(), "a".to_string());
        let id = account.id;
        vault.upsert(account, "pw").unwrap();
        vault.lock();

        let mut locked_vault = AccountVault::new(path.clone());
        locked_vault.rekey("old-pw", "new-pw").unwrap();
        assert!(locked_vault.is_unlocked());
        assert_eq!(locked_vault.accounts().len(), 1);

        let mut reopened = AccountVault::new(path);
        reopened.unlock("new-pw").unwrap();
        assert_eq!(reopened.account_with_secret(id).unwrap().1, Some("pw"));
    }

    #[test]
    fn test_resolve_profile_uses_vault_secret() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut vault = AccountVault::new(dir.path().join("accounts.vault"));
        vault.unlock("master-pw").unwrap();
        let account = Account::new("Ops".to_string(), "deploy".to_string());
        let account_id = account.id;
        vault.upsert(account, "top-secret").unwrap();
        let mut profile = Profile::new_ssh("Box".to_string(), "example.com".to_string());
        if let ProfileOptions::Ssh(ssh) = &mut profile.options {
            ssh.account_id = Some(account_id);
        }
        let resolved = resolve_profile_with_account(&profile, &vault).unwrap();
        let ProfileOptions::Ssh(ssh) = &resolved.options else {
            panic!("expected ssh profile");
        };
        assert_eq!(ssh.user.as_deref(), Some("deploy"));
        assert_eq!(ssh.password.as_deref(), Some("top-secret"));
    }
    #[test]
    fn test_vault_delete_tombstone_removes_restored_account() {
        use rabby_core::TombstoneKind;

        let dir = tempfile::TempDir::new().unwrap();
        let mut vault = AccountVault::new(dir.path().join("accounts.vault"));
        vault.unlock("master-pw").unwrap();
        let account = Account::new("A".to_string(), "a".to_string());
        let id = account.id;
        vault.upsert(account.clone(), "pw").unwrap();
        vault.delete(id).unwrap();
        let tombstones = vault.sync_tombstones();
        assert_eq!(tombstones.len(), 1);
        assert!(tombstones[0].matches(TombstoneKind::Account, id));

        vault
            .apply_synced(vec![account], &[], &tombstones, "master-pw")
            .unwrap();
        assert!(vault.accounts().is_empty());
        assert_eq!(vault.sync_tombstones().len(), 1);
    }

    #[test]
    fn test_vault_upsert_clears_tombstone() {
        use rabby_core::{Tombstone, TombstoneKind};

        let dir = tempfile::TempDir::new().unwrap();
        let mut vault = AccountVault::new(dir.path().join("accounts.vault"));
        vault.unlock("master-pw").unwrap();
        let account = Account::new("A".to_string(), "a".to_string());
        let id = account.id;
        vault
            .apply_synced(
                vec![],
                &[],
                &[Tombstone::new(TombstoneKind::Account, id)],
                "master-pw",
            )
            .unwrap();
        assert_eq!(vault.sync_tombstones().len(), 1);
        vault.upsert(account, "pw").unwrap();
        assert!(vault.sync_tombstones().is_empty());
    }
}
