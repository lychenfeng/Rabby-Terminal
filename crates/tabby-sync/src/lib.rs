pub mod backend;
pub mod crypto;
pub mod flow;
pub mod keychain;
pub mod layout;
pub mod models;
pub mod s3;
pub mod webdav;

pub use backend::{create_backend, Backend, BackendConfig, LocalDirBackend};
pub use crypto::{decrypt_payload, derive_key, encrypt_payload, random_salt, MasterKey};
pub use flow::{MergeReport, RestoreReport, SyncFlow, SyncResult, SyncStatus};
pub use keychain::{delete_secret, load_secret, store_secret, CachedMasterPassword, SecretStorage};
pub use layout::{
    history_manifest_path, history_path, latest_manifest_path, latest_path, prune_history,
    timestamp_now, DEFAULT_HISTORY_LIMIT,
};
pub use models::{
    Account, AccountAuthType, DeviceInfo, Group, Manifest, ManifestKdf, SecretKind, SecretRecord,
    SyncPayload, Tombstone, TombstoneKind,
};
pub use s3::S3Backend;
pub use webdav::WebDavBackend;

/// Generate device information for the current instance.
pub fn device_info() -> DeviceInfo {
    DeviceInfo {
        id: format!("{}-{}", hostname(), std::process::id()),
        name: hostname(),
        platform: std::env::consts::OS.to_string(),
    }
}

fn hostname() -> String {
    std::fs::read_to_string("/etc/hostname")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "unknown".to_string())
}
