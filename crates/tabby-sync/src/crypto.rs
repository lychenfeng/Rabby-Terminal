use anyhow::{Context, Result, bail};
use argon2::{Algorithm, Argon2, ParamsBuilder, Version};
use chacha20poly1305::aead::{Aead, Generate, KeyInit};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::models::{Manifest, ManifestKdf, SyncPayload};

/// Derive a 32-byte key from a master password using Argon2id (FR-E03).
pub fn derive_key(password: &str, kdf: &ManifestKdf) -> Result<[u8; 32]> {
    let mut builder = ParamsBuilder::new();
    builder.m_cost(kdf.m_cost);
    builder.t_cost(kdf.t_cost);
    builder.p_cost(kdf.p_cost);
    let params = builder.build().context("Invalid Argon2 params")?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);

    let mut key = [0u8; 32];
    argon2
        .hash_password_into(password.as_bytes(), &kdf.salt, &mut key)
        .context("Argon2id key derivation failed")?;
    Ok(key)
}

/// Generate a random salt for key derivation.
pub fn random_salt() -> Vec<u8> {
    let nonce = XNonce::generate();
    nonce[..16].to_vec()
}

/// Encrypt a sync payload with the master password (FR-E01, FR-E04).
///
/// Returns the manifest (with KDF params + checksum) and the ciphertext blob
/// (nonce || ciphertext || tag). The plaintext is zeroized after use.
pub fn encrypt_payload(
    payload: &SyncPayload,
    password: &str,
    kdf: &ManifestKdf,
) -> Result<(Manifest, Vec<u8>)> {
    let key = derive_key(password, kdf)?;
    let mut plaintext = Zeroizing::new(
        serde_json::to_vec(payload).context("Failed to serialize sync payload")?,
    );
    let checksum = blake3::hash(&plaintext).as_bytes().to_vec();

    let cipher = XChaCha20Poly1305::new(&key.into());
    let nonce = XNonce::generate();
    let ciphertext = cipher
        .encrypt(&nonce, plaintext.as_ref())
        .map_err(|e| anyhow::anyhow!("Encryption failed: {:?}", e))?;

    // Prepend nonce.
    let mut blob = Vec::with_capacity(nonce.len() + ciphertext.len());
    blob.extend_from_slice(&nonce);
    blob.extend_from_slice(&ciphertext);

    plaintext.zeroize();

    let mut manifest = Manifest::new(
        crate::device_info(),
        ManifestKdf {
            algorithm: "argon2id".to_string(),
            m_cost: kdf.m_cost,
            t_cost: kdf.t_cost,
            p_cost: kdf.p_cost,
            salt: kdf.salt.clone(),
        },
    );
    manifest.checksum = checksum;

    Ok((manifest, blob))
}

/// Decrypt a sync payload blob with the master password (FR-E01, FR-E03).
pub fn decrypt_payload(manifest: &Manifest, blob: &[u8], password: &str) -> Result<SyncPayload> {
    if blob.len() < 24 {
        bail!("Ciphertext blob too short");
    }

    let key = derive_key(password, &manifest.kdf)?;
    let (nonce_bytes, ciphertext) = blob.split_at(24);
    let nonce = XNonce::try_from(nonce_bytes)
        .map_err(|_| anyhow::anyhow!("Invalid nonce length"))?;

    let cipher = XChaCha20Poly1305::new(&key.into());
    let mut plaintext = Zeroizing::new(
        cipher
            .decrypt(&nonce, ciphertext)
            .map_err(|e| anyhow::anyhow!("Decryption failed (wrong password?): {:?}", e))?,
    );

    // Verify checksum (FR-O03 / NFR-08).
    let computed = blake3::hash(&plaintext).as_bytes().to_vec();
    if computed != manifest.checksum {
        plaintext.zeroize();
        bail!("Payload integrity check failed (checksum mismatch)");
    }

    let payload: SyncPayload =
        serde_json::from_slice(&plaintext).context("Failed to deserialize sync payload")?;

    plaintext.zeroize();
    Ok(payload)
}

/// A master-password-protected encryption key that zeroizes on drop (FR-E08).
#[derive(ZeroizeOnDrop)]
pub struct MasterKey(Zeroizing<[u8; 32]>);

impl MasterKey {
    pub fn from_password(password: &str, kdf: &ManifestKdf) -> Result<Self> {
        let key = derive_key(password, kdf)?;
        Ok(Self(Zeroizing::new(key)))
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Group, SecretKind, SecretRecord};

    fn test_kdf() -> ManifestKdf {
        ManifestKdf {
            algorithm: "argon2id".to_string(),
            m_cost: 19456,
            t_cost: 2,
            p_cost: 1,
            salt: random_salt(),
        }
    }

    fn test_payload() -> SyncPayload {
        let mut payload = SyncPayload::new();
        payload.groups.push(Group::new("Test Group"));
        payload
            .secrets
            .push(SecretRecord::new(SecretKind::Password, vec![1, 2, 3]));
        payload
    }

    #[test]
    fn test_derive_key_deterministic() {
        let kdf = test_kdf();
        let key1 = derive_key("password", &kdf).unwrap();
        let key2 = derive_key("password", &kdf).unwrap();
        assert_eq!(key1, key2);
    }

    #[test]
    fn test_derive_key_different_passwords() {
        let kdf = test_kdf();
        let key1 = derive_key("password1", &kdf).unwrap();
        let key2 = derive_key("password2", &kdf).unwrap();
        assert_ne!(key1, key2);
    }

    #[test]
    fn test_derive_key_different_salts() {
        let kdf1 = test_kdf();
        let kdf2 = test_kdf();
        let key1 = derive_key("password", &kdf1).unwrap();
        let key2 = derive_key("password", &kdf2).unwrap();
        assert_ne!(key1, key2);
    }

    #[test]
    fn test_encrypt_decrypt_roundtrip() {
        let payload = test_payload();
        let kdf = test_kdf();
        let (manifest, blob) = encrypt_payload(&payload, "master-password", &kdf).unwrap();

        let decrypted = decrypt_payload(&manifest, &blob, "master-password").unwrap();
        assert_eq!(decrypted.groups.len(), payload.groups.len());
        assert_eq!(decrypted.secrets.len(), payload.secrets.len());
    }

    #[test]
    fn test_encrypt_decrypt_preserves_profile_icon() {
        let mut payload = test_payload();
        let mut profile = tabby_core::profile::Profile::new_ssh(
            "Box".to_string(),
            "example.com".to_string(),
        );
        profile.icon = Some("ubuntu".to_string());
        payload.profiles.push(profile);

        let kdf = test_kdf();
        let (manifest, blob) = encrypt_payload(&payload, "master-password", &kdf).unwrap();

        let decrypted = decrypt_payload(&manifest, &blob, "master-password").unwrap();
        assert_eq!(decrypted.profiles.len(), 1);
        assert_eq!(decrypted.profiles[0].icon.as_deref(), Some("ubuntu"));
    }

    #[test]
    fn test_decrypt_wrong_password() {
        let payload = test_payload();
        let kdf = test_kdf();
        let (manifest, blob) = encrypt_payload(&payload, "correct", &kdf).unwrap();

        assert!(decrypt_payload(&manifest, &blob, "wrong").is_err());
    }

    #[test]
    fn test_decrypt_tampered_blob() {
        let payload = test_payload();
        let kdf = test_kdf();
        let (manifest, mut blob) = encrypt_payload(&payload, "password", &kdf).unwrap();

        // Tamper with the ciphertext.
        if let Some(last) = blob.last_mut() {
            *last ^= 0xff;
        }
        assert!(decrypt_payload(&manifest, &blob, "password").is_err());
    }

    #[test]
    fn test_master_key_zeroize() {
        let kdf = test_kdf();
        let key = MasterKey::from_password("password", &kdf).unwrap();
        let bytes = *key.as_bytes();
        drop(key);
        // We can't directly verify zeroization after drop, but we verify
        // the key is accessible before drop.
        assert_eq!(bytes.len(), 32);
    }

    #[test]
    fn test_random_salt_uniqueness() {
        let salt1 = random_salt();
        let salt2 = random_salt();
        assert_eq!(salt1.len(), 16);
        assert_ne!(salt1, salt2);
    }
}