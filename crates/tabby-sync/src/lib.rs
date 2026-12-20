pub mod models;
pub mod crypto;
pub mod backend;
pub mod layout;
pub mod keychain;
pub mod flow;
pub mod webdav;
pub mod s3;

pub use models::{DeviceInfo, Group, Manifest, ManifestKdf, SecretKind, SecretRecord, SyncPayload};
pub use backend::{Backend, BackendConfig, LocalDirBackend, create_backend};
pub use layout::{
    DEFAULT_HISTORY_LIMIT, history_manifest_path, history_path, latest_manifest_path,
    latest_path, prune_history, timestamp_now,
};
pub use crypto::{decrypt_payload, derive_key, encrypt_payload, random_salt, MasterKey};
pub use keychain::{CachedMasterPassword, SecretStorage, delete_secret, load_secret, store_secret};
pub use flow::{SyncFlow, SyncResult, SyncStatus};
pub use webdav::WebDavBackend;
pub use s3::S3Backend;

/// Generate device information for the current instance.
pub fn device_info() -> DeviceInfo {
    DeviceInfo {
        id: format!(
            "{}-{}",
            hostname(),
            std::process::id()
        ),
        name: hostname(),
        platform: std::env::consts::OS.to_string(),
    }
}

fn hostname() -> String {
    std::fs::read_to_string("/etc/hostname")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "unknown".to_string())
}