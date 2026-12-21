use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub use tabby_core::{Account, AccountAuthType, Group, Tombstone, TombstoneKind};

/// The kind of a secret.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SecretKind {
    Password,
    PrivateKey,
    PrivateKeyPassphrase,
    Totp,
}

/// An encrypted secret (FR-D02). Stored as ciphertext; plaintext never leaves
/// the client in unencrypted form.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecretRecord {
    pub id: Uuid,
    pub kind: SecretKind,
    /// AEAD ciphertext (nonce || ciphertext || tag).
    pub ciphertext: Vec<u8>,
    /// Non-sensitive metadata (e.g. key fingerprint, algorithm).
    #[serde(default)]
    pub meta: serde_json::Value,
}

impl SecretRecord {
    pub fn new(kind: SecretKind, ciphertext: Vec<u8>) -> Self {
        Self {
            id: Uuid::new_v4(),
            kind,
            ciphertext,
            meta: serde_json::Value::Null,
        }
    }

    pub fn with_meta(mut self, meta: serde_json::Value) -> Self {
        self.meta = meta;
        self
    }
}

/// Device information recorded in the manifest (FR-O01).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub platform: String,
}

/// KDF parameters recorded in the manifest (FR-E03).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManifestKdf {
    pub algorithm: String,
    pub m_cost: u32,
    pub t_cost: u32,
    pub p_cost: u32,
    pub salt: Vec<u8>,
}

/// The sync package manifest (FR-O01, FR-O03).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub schema_version: u32,
    pub payload_version: u32,
    pub created_at: String,
    pub device: DeviceInfo,
    pub kdf: ManifestKdf,
    pub cipher: String,
    /// blake3 checksum of the decrypted plaintext payload.
    pub checksum: Vec<u8>,
}

impl Manifest {
    pub fn new(device: DeviceInfo, kdf: ManifestKdf) -> Self {
        Self {
            schema_version: 1,
            payload_version: 1,
            created_at: chrono::Utc::now().to_rfc3339(),
            device,
            kdf,
            cipher: "xchacha20poly1305".to_string(),
            checksum: Vec::new(),
        }
    }
}

/// The full sync payload: profiles + groups + secrets + settings (FR-D01..D05).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncPayload {
    #[serde(default)]
    pub profiles: Vec<tabby_core::profile::Profile>,
    #[serde(default)]
    pub groups: Vec<Group>,
    #[serde(default)]
    pub accounts: Vec<Account>,
    #[serde(default)]
    pub secrets: Vec<SecretRecord>,
    /// Non-secret application settings (FR-D04, FR-D05).
    #[serde(default)]
    pub settings: Option<tabby_settings::AppSettings>,
    /// Deleted entity ids so deletions propagate across devices.
    #[serde(default)]
    pub tombstones: Vec<Tombstone>,
}

impl SyncPayload {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.profiles.is_empty()
            && self.groups.is_empty()
            && self.accounts.is_empty()
            && self.secrets.is_empty()
            && self.settings.is_none()
            && self.tombstones.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_group_creation() {
        let group = Group::new("Production")
            .with_icon("server")
            .with_color("#ff0000");
        assert_eq!(group.name, "Production");
        assert_eq!(group.icon.as_deref(), Some("server"));
        assert_eq!(group.color.as_deref(), Some("#ff0000"));
    }

    #[test]
    fn test_secret_record() {
        let secret = SecretRecord::new(SecretKind::Password, vec![1, 2, 3]);
        assert_eq!(secret.kind, SecretKind::Password);
        assert_eq!(secret.ciphertext, vec![1, 2, 3]);
    }

    #[test]
    fn test_sync_payload_empty() {
        let payload = SyncPayload::new();
        assert!(payload.is_empty());
    }

    #[test]
    fn test_sync_payload_serde() {
        let mut payload = SyncPayload::new();
        payload.groups.push(Group::new("Test"));
        payload
            .secrets
            .push(SecretRecord::new(SecretKind::Password, vec![4, 5, 6]));

        let json = serde_json::to_string(&payload).unwrap();
        let deserialized: SyncPayload = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized.groups.len(), 1);
        assert_eq!(deserialized.secrets.len(), 1);
    }

    #[test]
    fn test_sync_payload_accounts_serde() {
        let mut payload = SyncPayload::new();
        payload
            .accounts
            .push(Account::new("Ops".to_string(), "deploy".to_string()));
        assert!(!payload.is_empty());
        let json = serde_json::to_string(&payload).unwrap();
        let decoded: SyncPayload = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.accounts.len(), 1);
        assert_eq!(decoded.accounts[0].username, "deploy");
    }

    #[test]
    fn test_manifest_creation() {
        let device = DeviceInfo {
            id: "device-1".to_string(),
            name: "Test Device".to_string(),
            platform: "macos".to_string(),
        };
        let kdf = ManifestKdf {
            algorithm: "argon2id".to_string(),
            m_cost: 19456,
            t_cost: 2,
            p_cost: 1,
            salt: vec![0; 16],
        };
        let manifest = Manifest::new(device, kdf);
        assert_eq!(manifest.schema_version, 1);
        assert_eq!(manifest.cipher, "xchacha20poly1305");
    }

    #[test]
    fn test_secret_kind_serde() {
        let json = serde_json::to_string(&SecretKind::PrivateKey).unwrap();
        assert_eq!(json, "\"privatekey\"");
        let deserialized: SecretKind = serde_json::from_str("\"totp\"").unwrap();
        assert_eq!(deserialized, SecretKind::Totp);
    }
}
