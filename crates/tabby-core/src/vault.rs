use anyhow::{bail, Context, Result};
use argon2::{Algorithm, Argon2, ParamsBuilder, Version};
use chacha20poly1305::aead::{Aead, Generate, KeyInit};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

/// A secret stored in the vault. The plaintext is zeroized on drop.
#[derive(Clone, ZeroizeOnDrop)]
pub struct Secret {
    /// The secret bytes (zeroized on drop).
    value: Zeroizing<Vec<u8>>,
}

impl Secret {
    pub fn new(value: Vec<u8>) -> Self {
        Self {
            value: Zeroizing::new(value),
        }
    }

    pub fn from_string(s: &str) -> Self {
        Self::new(s.as_bytes().to_vec())
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.value
    }

    pub fn as_string(&self) -> Result<String> {
        String::from_utf8(self.value.to_vec()).context("Secret is not valid UTF-8")
    }

    pub fn expose<T, F>(&self, f: F) -> T
    where
        F: FnOnce(&[u8]) -> T,
    {
        f(&self.value)
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret([REDACTED])")
    }
}

/// KDF parameters (stored alongside the encrypted vault for cross-device reproducibility).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KdfParams {
    pub algorithm: String,
    pub m_cost: u32,
    pub t_cost: u32,
    pub p_cost: u32,
    pub salt: Vec<u8>,
}

impl Default for KdfParams {
    fn default() -> Self {
        Self {
            algorithm: "argon2id".to_string(),
            m_cost: 19_456, // 19 MiB (OWASP recommended)
            t_cost: 2,
            p_cost: 1,
            salt: Vec::new(),
        }
    }
}

/// The on-disk vault format (encrypted blob + metadata).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultFile {
    pub version: u32,
    pub kdf: KdfParams,
    /// nonce || ciphertext (XChaCha20-Poly1305, postfix tag).
    pub ciphertext: Vec<u8>,
    /// blake3 checksum of the decrypted plaintext (for integrity verification).
    pub checksum: Vec<u8>,
}

/// An unlocked vault holding decrypted secrets in memory.
pub struct Vault {
    secrets: HashMap<String, Secret>,
    master_key: Option<Zeroizing<[u8; 32]>>,
    path: PathBuf,
    kdf_params: KdfParams,
}

impl Vault {
    /// Create a new vault backed by the given file path (not yet unlocked).
    pub fn new(path: PathBuf) -> Self {
        Self {
            secrets: HashMap::new(),
            master_key: None,
            path,
            kdf_params: KdfParams::default(),
        }
    }

    /// Derive a 32-byte key from the master password using Argon2id.
    fn derive_key(password: &str, params: &KdfParams) -> Result<[u8; 32]> {
        let mut builder = ParamsBuilder::new();
        builder.m_cost(params.m_cost);
        builder.t_cost(params.t_cost);
        builder.p_cost(params.p_cost);
        let argon_params = builder.build().context("Invalid Argon2 params")?;
        let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, argon_params);

        let mut key = [0u8; 32];
        argon2
            .hash_password_into(password.as_bytes(), &params.salt, &mut key)
            .context("Argon2id key derivation failed")?;
        Ok(key)
    }

    /// Generate a random salt.
    fn random_salt() -> Vec<u8> {
        // Use getrandom via the Generate trait on XNonce (24 bytes), truncate to 16.
        let nonce = XNonce::generate();
        nonce[..16].to_vec()
    }

    /// Initialize a new vault with a master password (creates the salt + empty encrypted store).
    pub fn initialize(&mut self, password: &str) -> Result<()> {
        self.kdf_params.salt = Self::random_salt();
        let key = Self::derive_key(password, &self.kdf_params)?;
        let plaintext = serde_json::to_vec(&HashMap::<String, Vec<u8>>::new())
            .context("Failed to serialize empty vault")?;
        let checksum = blake3::hash(&plaintext).as_bytes().to_vec();
        let ciphertext = self.encrypt_with_key(&key, &plaintext)?;

        let vault_file = VaultFile {
            version: 1,
            kdf: self.kdf_params.clone(),
            ciphertext,
            checksum,
        };
        self.write_vault_file(&vault_file)?;
        self.master_key = Some(Zeroizing::new(key));
        Ok(())
    }

    /// Unlock the vault with the master password.
    pub fn unlock(&mut self, password: &str) -> Result<()> {
        let vault_file = self.read_vault_file()?;
        self.kdf_params = vault_file.kdf.clone();
        let key = Self::derive_key(password, &self.kdf_params)?;
        let plaintext = self
            .decrypt_with_key(&key, &vault_file.ciphertext)
            .context("Failed to decrypt vault — wrong master password?")?;

        // Verify checksum.
        let computed = blake3::hash(&plaintext).as_bytes().to_vec();
        if computed != vault_file.checksum {
            bail!("Vault integrity check failed (checksum mismatch)");
        }

        let secrets_map: HashMap<String, Vec<u8>> =
            serde_json::from_slice(&plaintext).context("Failed to deserialize vault")?;
        self.secrets = secrets_map
            .into_iter()
            .map(|(k, v)| (k, Secret::new(v)))
            .collect();
        self.master_key = Some(Zeroizing::new(key));
        Ok(())
    }

    /// Lock the vault (clears the master key and decrypted secrets from memory).
    pub fn lock(&mut self) {
        self.secrets.clear();
        if let Some(mut key) = self.master_key.take() {
            key.zeroize();
        }
    }

    pub fn is_unlocked(&self) -> bool {
        self.master_key.is_some()
    }

    /// Store a secret. Requires the vault to be unlocked. Persists to disk.
    pub fn put(&mut self, key: &str, secret: Secret) -> Result<()> {
        if self.master_key.is_none() {
            bail!("Vault is locked");
        }
        self.secrets.insert(key.to_string(), secret);
        self.persist()?;
        Ok(())
    }

    /// Retrieve a secret. Returns None if not present.
    pub fn get(&self, key: &str) -> Option<&Secret> {
        self.secrets.get(key)
    }

    /// Remove a secret.
    pub fn remove(&mut self, key: &str) -> Option<Secret> {
        let removed = self.secrets.remove(key);
        if removed.is_some() {
            let _ = self.persist();
        }
        removed
    }

    /// List all secret keys.
    pub fn keys(&self) -> Vec<String> {
        self.secrets.keys().cloned().collect()
    }

    /// Re-encrypt the vault with a new master password.
    pub fn rekey(&mut self, old_password: &str, new_password: &str) -> Result<()> {
        // Unlock with old password first.
        self.unlock(old_password)?;
        let key = self.master_key.as_ref().unwrap();

        // Generate new salt and derive new key.
        self.kdf_params.salt = Self::random_salt();
        let new_key = Self::derive_key(new_password, &self.kdf_params)?;

        // Re-encrypt with new key.
        let secrets_map: HashMap<String, Vec<u8>> = self
            .secrets
            .iter()
            .map(|(k, v)| (k.clone(), v.as_bytes().to_vec()))
            .collect();
        let plaintext =
            serde_json::to_vec(&secrets_map).context("Failed to serialize vault for rekey")?;
        let checksum = blake3::hash(&plaintext).as_bytes().to_vec();
        let ciphertext = self.encrypt_with_key(&new_key, &plaintext)?;

        let vault_file = VaultFile {
            version: 1,
            kdf: self.kdf_params.clone(),
            ciphertext,
            checksum,
        };
        self.write_vault_file(&vault_file)?;
        self.master_key = Some(Zeroizing::new(new_key));
        Ok(())
    }

    /// Persist the current secrets to disk (requires unlocked vault).
    fn persist(&self) -> Result<()> {
        let key = self
            .master_key
            .as_ref()
            .context("Vault is locked; cannot persist")?;
        let secrets_map: HashMap<String, Vec<u8>> = self
            .secrets
            .iter()
            .map(|(k, v)| (k.clone(), v.as_bytes().to_vec()))
            .collect();
        let plaintext = serde_json::to_vec(&secrets_map).context("Failed to serialize vault")?;
        let checksum = blake3::hash(&plaintext).as_bytes().to_vec();
        let ciphertext = self.encrypt_with_key(key, &plaintext)?;

        let vault_file = VaultFile {
            version: 1,
            kdf: self.kdf_params.clone(),
            ciphertext,
            checksum,
        };
        self.write_vault_file(&vault_file)
    }

    fn encrypt_with_key(&self, key: &[u8; 32], plaintext: &[u8]) -> Result<Vec<u8>> {
        let cipher = XChaCha20Poly1305::new(key.into());
        let nonce = XNonce::generate();
        let ciphertext = cipher
            .encrypt(&nonce, plaintext)
            .map_err(|e| anyhow::anyhow!("Encryption failed: {:?}", e))?;
        // Prepend nonce.
        let mut result = Vec::with_capacity(nonce.len() + ciphertext.len());
        result.extend_from_slice(&nonce);
        result.extend_from_slice(&ciphertext);
        Ok(result)
    }

    fn decrypt_with_key(&self, key: &[u8; 32], data: &[u8]) -> Result<Vec<u8>> {
        if data.len() < 24 {
            bail!("Ciphertext too short");
        }
        let (nonce_bytes, ciphertext) = data.split_at(24);
        let nonce = XNonce::from_slice(nonce_bytes);
        let cipher = XChaCha20Poly1305::new(key.into());
        cipher
            .decrypt(nonce, ciphertext)
            .map_err(|e| anyhow::anyhow!("Decryption failed: {:?}", e))
    }

    fn read_vault_file(&self) -> Result<VaultFile> {
        if !self.path.exists() {
            bail!("Vault file does not exist: {:?}", self.path);
        }
        let content = std::fs::read_to_string(&self.path)
            .with_context(|| format!("Failed to read vault file: {:?}", self.path))?;
        let vault_file: VaultFile = serde_json::from_str(&content)
            .with_context(|| format!("Failed to parse vault file: {:?}", self.path))?;
        Ok(vault_file)
    }

    fn write_vault_file(&self, vault_file: &VaultFile) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("Failed to create vault directory: {:?}", parent))?;
        }
        let content =
            serde_json::to_string_pretty(vault_file).context("Failed to serialize vault file")?;
        std::fs::write(&self.path, content)
            .with_context(|| format!("Failed to write vault file: {:?}", self.path))?;
        Ok(())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Vault {
    fn drop(&mut self) {
        self.lock();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn temp_vault() -> (TempDir, Vault) {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("vault.json");
        let vault = Vault::new(path);
        (dir, vault)
    }

    #[test]
    fn test_vault_initialize_and_unlock() {
        let (_dir, mut vault) = temp_vault();
        vault.initialize("master-password-123").unwrap();
        assert!(vault.path().exists());

        let mut vault2 = Vault::new(vault.path().to_path_buf());
        vault2.unlock("master-password-123").unwrap();
        assert!(vault2.is_unlocked());
    }

    #[test]
    fn test_vault_wrong_password() {
        let (_dir, mut vault) = temp_vault();
        vault.initialize("correct-password").unwrap();

        let mut vault2 = Vault::new(vault.path().to_path_buf());
        assert!(vault2.unlock("wrong-password").is_err());
    }

    #[test]
    fn test_vault_put_get() {
        let (_dir, mut vault) = temp_vault();
        vault.initialize("password").unwrap();
        vault
            .put("ssh-password", Secret::from_string("s3cret"))
            .unwrap();

        let secret = vault.get("ssh-password").unwrap();
        assert_eq!(secret.as_string().unwrap(), "s3cret");
    }

    #[test]
    fn test_vault_persistence() {
        let (_dir, mut vault) = temp_vault();
        vault.initialize("password").unwrap();
        vault.put("key1", Secret::from_string("value1")).unwrap();
        vault.put("key2", Secret::from_string("value2")).unwrap();

        // Re-open and unlock.
        let mut vault2 = Vault::new(vault.path().to_path_buf());
        vault2.unlock("password").unwrap();
        assert_eq!(vault2.get("key1").unwrap().as_string().unwrap(), "value1");
        assert_eq!(vault2.get("key2").unwrap().as_string().unwrap(), "value2");
    }

    #[test]
    fn test_vault_remove() {
        let (_dir, mut vault) = temp_vault();
        vault.initialize("password").unwrap();
        vault.put("key", Secret::from_string("value")).unwrap();
        assert!(vault.get("key").is_some());

        vault.remove("key");
        assert!(vault.get("key").is_none());
    }

    #[test]
    fn test_vault_lock_clears_secrets() {
        let (_dir, mut vault) = temp_vault();
        vault.initialize("password").unwrap();
        vault.put("key", Secret::from_string("value")).unwrap();
        assert!(vault.is_unlocked());

        vault.lock();
        assert!(!vault.is_unlocked());
        assert!(vault.get("key").is_none());
    }

    #[test]
    fn test_vault_rekey() {
        let (_dir, mut vault) = temp_vault();
        vault.initialize("old-password").unwrap();
        vault.put("key", Secret::from_string("value")).unwrap();

        vault.rekey("old-password", "new-password").unwrap();

        // Old password should no longer work.
        let mut vault2 = Vault::new(vault.path().to_path_buf());
        assert!(vault2.unlock("old-password").is_err());

        // New password should work.
        let mut vault3 = Vault::new(vault.path().to_path_buf());
        vault3.unlock("new-password").unwrap();
        assert_eq!(vault3.get("key").unwrap().as_string().unwrap(), "value");
    }

    #[test]
    fn test_vault_put_while_locked_fails() {
        let (_dir, vault) = temp_vault();
        let mut vault = vault;
        // Not initialized/unlocked.
        assert!(vault.put("key", Secret::from_string("value")).is_err());
    }

    #[test]
    fn test_secret_debug_redacted() {
        let secret = Secret::from_string("super-secret");
        let debug = format!("{:?}", secret);
        assert!(debug.contains("REDACTED"));
        assert!(!debug.contains("super-secret"));
    }

    #[test]
    fn test_vault_keys() {
        let (_dir, mut vault) = temp_vault();
        vault.initialize("password").unwrap();
        vault.put("a", Secret::from_string("1")).unwrap();
        vault.put("b", Secret::from_string("2")).unwrap();
        let mut keys = vault.keys();
        keys.sort();
        assert_eq!(keys, vec!["a".to_string(), "b".to_string()]);
    }
}
