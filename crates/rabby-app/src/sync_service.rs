use anyhow::{Context, Result};
use rabby_core::t;
use rabby_core::Account;
use rabby_settings::SyncSettings;
use rabby_sync::{create_backend, BackendConfig, SecretStorage, SyncFlow, SyncPayload, SyncResult};
use serde::{Deserialize, Serialize};

/// Single keychain entry holding all sync backend credentials as JSON.
///
/// Keeping them together means macOS only asks for keychain access once
/// instead of once per credential.
pub const STORED_CREDENTIALS_ACCOUNT: &str = "sync-credentials";

/// Legacy per-credential keychain entries, read once for migration.
const LEGACY_CREDENTIAL_ACCOUNTS: &[&str] = &[
    "sync-webdav-password",
    "sync-webdav-token",
    "sync-s3-access-key",
    "sync-s3-secret-key",
];

/// In-memory credentials for sync backends and the master password.
///
/// Backend credentials are persisted to the OS keychain (falling back to a
/// local file with a warning). The master password is never persisted unless
/// the user explicitly opts in elsewhere (FR-E02, FR-E05, FR-E06).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncCredentials {
    pub webdav_password: String,
    pub webdav_token: String,
    pub s3_access_key: String,
    pub s3_secret_key: String,
    pub master_password: String,
    /// Previous master password used to decrypt the remote snapshot during a
    /// master-password rekey (FR-E07). Empty for normal sync actions.
    pub previous_master_password: String,
}

/// The persisted subset of [`SyncCredentials`] (backend credentials only).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredSyncCredentials {
    #[serde(default)]
    pub webdav_password: String,
    #[serde(default)]
    pub webdav_token: String,
    #[serde(default)]
    pub s3_access_key: String,
    #[serde(default)]
    pub s3_secret_key: String,
}

impl StoredSyncCredentials {
    pub fn from_credentials(credentials: &SyncCredentials) -> Self {
        Self {
            webdav_password: credentials.webdav_password.clone(),
            webdav_token: credentials.webdav_token.clone(),
            s3_access_key: credentials.s3_access_key.clone(),
            s3_secret_key: credentials.s3_secret_key.clone(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.webdav_password.is_empty()
            && self.webdav_token.is_empty()
            && self.s3_access_key.is_empty()
            && self.s3_secret_key.is_empty()
    }

    pub fn into_credentials(self) -> SyncCredentials {
        SyncCredentials {
            webdav_password: self.webdav_password,
            webdav_token: self.webdav_token,
            s3_access_key: self.s3_access_key,
            s3_secret_key: self.s3_secret_key,
            master_password: String::new(),
            previous_master_password: String::new(),
        }
    }
}

/// A user-triggered sync operation from the settings view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncAction {
    TestConnection,
    SyncNow,
    Restore,
    Rekey,
    ResetLocal,
}

#[derive(Debug, Clone)]
pub struct SyncOutcome {
    pub message: String,
    pub state_changed: bool,
    pub settings_changed: bool,
}

/// Convert non-secret settings + in-memory credentials into a backend config.
pub fn build_backend_config(
    settings: &SyncSettings,
    credentials: &SyncCredentials,
) -> Result<BackendConfig> {
    match settings.backend.as_str() {
        "webdav" => {
            let url = settings.webdav_url.trim().to_string();
            if url.is_empty() {
                anyhow::bail!(t!("sync.error.webdav_url_required"));
            }
            if !url.starts_with("http://") && !url.starts_with("https://") {
                anyhow::bail!(t!("sync.error.webdav_url_scheme"));
            }
            let token = credentials.webdav_token.trim().to_string();
            let username = settings.webdav_username.trim().to_string();
            let password = credentials.webdav_password.clone();
            if token.is_empty() && !username.is_empty() && password.is_empty() {
                anyhow::bail!(t!("sync.error.webdav_password_required"));
            }
            Ok(BackendConfig::WebDAV {
                url,
                username: if username.is_empty() {
                    None
                } else {
                    Some(username)
                },
                password: if password.is_empty() {
                    None
                } else {
                    Some(password)
                },
                bearer_token: if token.is_empty() { None } else { Some(token) },
            })
        }
        "s3" => {
            let endpoint = settings.s3_endpoint.trim();
            let endpoint = if endpoint.is_empty() {
                None
            } else {
                Some(endpoint.to_string())
            };
            let region = settings.s3_region.trim();
            let bucket = settings.s3_bucket.trim();
            if region.is_empty() {
                anyhow::bail!(t!("sync.error.s3_region_required"));
            }
            if bucket.is_empty() {
                anyhow::bail!(t!("sync.error.s3_bucket_required"));
            }
            if credentials.s3_access_key.trim().is_empty()
                || credentials.s3_secret_key.trim().is_empty()
            {
                anyhow::bail!(t!("sync.error.s3_keys_required"));
            }
            Ok(BackendConfig::S3 {
                endpoint,
                region: region.to_string(),
                bucket: bucket.to_string(),
                access_key: credentials.s3_access_key.trim().to_string(),
                secret_key: credentials.s3_secret_key.trim().to_string(),
                path_style: settings.s3_path_style,
            })
        }
        "local" => {
            let path = settings.local_path.trim();
            if path.is_empty() {
                anyhow::bail!(t!("sync.error.local_path_required"));
            }
            Ok(BackendConfig::LocalDir {
                path: std::path::PathBuf::from(path),
            })
        }
        other => anyhow::bail!(t!("sync.error.unknown_backend", backend = other)),
    }
}

fn normalized_namespace(settings: &SyncSettings) -> String {
    let trimmed = settings.namespace.trim().trim_matches('/');
    if trimmed.is_empty() {
        "tabby".to_string()
    } else {
        trimmed.to_string()
    }
}

fn ensure_master_password(credentials: &SyncCredentials) -> Result<()> {
    if credentials.master_password.is_empty() {
        anyhow::bail!(t!("sync.error.master_password_required"));
    }
    Ok(())
}

fn merge_changed(report: &rabby_sync::MergeReport) -> bool {
    report.profiles_added > 0
        || report.profiles_updated > 0
        || report.groups_added > 0
        || report.groups_updated > 0
        || report.accounts_added > 0
        || report.accounts_updated > 0
        || report.secrets_added > 0
        || report.secrets_updated > 0
        || report.profiles_removed > 0
        || report.groups_removed > 0
        || report.accounts_removed > 0
        || report.settings_updated
        || report.tombstones_updated
}

/// Execute a sync action on a background runtime. Returns the outcome and the
/// (possibly merged/restored) payload even on failure so callers can inspect it.
pub async fn execute_action(
    action: SyncAction,
    settings: &SyncSettings,
    credentials: &SyncCredentials,
    mut payload: SyncPayload,
) -> (Result<SyncOutcome>, SyncPayload) {
    let result = async {
        let config = build_backend_config(settings, credentials)?;
        let backend = create_backend(&config)?;
        let namespace = normalized_namespace(settings);

        match action {
            SyncAction::TestConnection => {
                backend
                    .test()
                    .await
                    .context(t!("sync.error.connection_test_failed"))?;
                Ok(SyncOutcome {
                    message: t!("sync.status.connection_ok").to_string(),
                    state_changed: false,
                    settings_changed: false,
                })
            }
            SyncAction::SyncNow => {
                ensure_master_password(credentials)?;
                let mut flow =
                    SyncFlow::new(backend, namespace, credentials.master_password.clone())
                        .with_history_limit(settings.history_limit.max(1));
                let result = flow
                    .sync(&mut payload)
                    .await
                    .context(t!("sync.error.sync_failed"))?;
                let (message, state_changed, settings_changed) = match result {
                    SyncResult::Pushed { .. } => (
                        t!("sync.status.initial_snapshot_uploaded").to_string(),
                        false,
                        false,
                    ),
                    SyncResult::Merged { report, .. } => (
                        t!(
                            "sync.status.sync_merged",
                            profiles = report.profiles_added,
                            groups = report.groups_added,
                            accounts = report.accounts_added,
                            secrets = report.secrets_added,
                            profiles_updated = report.profiles_updated,
                            groups_updated = report.groups_updated,
                            accounts_updated = report.accounts_updated,
                            secrets_updated = report.secrets_updated
                        ),
                        merge_changed(&report),
                        report.settings_updated,
                    ),
                    SyncResult::Pulled { payload: remote } => {
                        let report = SyncFlow::merge_payloads(&mut payload, &remote);
                        (
                            t!(
                                "sync.status.pulled",
                                profiles = report.profiles_added,
                                groups = report.groups_added
                            ),
                            merge_changed(&report),
                            report.settings_updated,
                        )
                    }
                    SyncResult::UpToDate => {
                        (t!("sync.status.up_to_date").to_string(), false, false)
                    }
                };
                Ok(SyncOutcome {
                    message,
                    state_changed,
                    settings_changed,
                })
            }
            SyncAction::Restore => {
                ensure_master_password(credentials)?;
                let mut flow =
                    SyncFlow::new(backend, namespace, credentials.master_password.clone());
                let report = flow
                    .restore_into(&mut payload)
                    .await
                    .context(t!("sync.error.restore_failed"))?;
                let state_changed = report.profiles_added > 0
                    || report.profiles_updated > 0
                    || report.groups_added > 0
                    || report.groups_updated > 0
                    || report.accounts_added > 0
                    || report.accounts_updated > 0
                    || report.secrets_added > 0
                    || report.secrets_updated > 0
                    || report.profiles_removed > 0
                    || report.groups_removed > 0
                    || report.accounts_removed > 0
                    || report.settings_updated
                    || report.tombstones_updated;
                Ok(SyncOutcome {
                    message: report.message,
                    state_changed,
                    settings_changed: report.settings_updated,
                })
            }
            SyncAction::Rekey => {
                ensure_master_password(credentials)?;
                if credentials.previous_master_password.is_empty() {
                    anyhow::bail!(t!("sync.error.previous_master_password_required"));
                }
                let mut flow =
                    SyncFlow::new(backend, namespace, credentials.master_password.clone())
                        .with_history_limit(settings.history_limit.max(1));
                let report = flow
                    .rekey(&credentials.previous_master_password, &mut payload)
                    .await
                    .context(t!("sync.error.rekey_failed"))?;
                Ok(SyncOutcome {
                    message: t!("sync.status.rekeyed").to_string(),
                    state_changed: merge_changed(&report),
                    settings_changed: report.settings_updated,
                })
            }
            SyncAction::ResetLocal => {
                ensure_master_password(credentials)?;
                let mut flow =
                    SyncFlow::new(backend, namespace, credentials.master_password.clone());
                let mut remote_only = SyncPayload::new();
                let report = flow
                    .restore_into(&mut remote_only)
                    .await
                    .context(t!("sync.error.restore_failed"))?;
                payload = remote_only;
                Ok(SyncOutcome {
                    message: t!("sync.status.reset_completed").to_string(),
                    state_changed: true,
                    settings_changed: report.settings_updated,
                })
            }
        }
    }
    .await;

    (result, payload)
}

fn store_consolidated_credentials(stored: &StoredSyncCredentials) -> Result<SecretStorage> {
    if stored.is_empty() {
        let mut removals = vec![STORED_CREDENTIALS_ACCOUNT];
        removals.extend_from_slice(LEGACY_CREDENTIAL_ACCOUNTS);
        let _ = rabby_sync::keychain::store_secrets(&[], &removals)?;
        return Ok(SecretStorage::Keyring);
    }
    let json = serde_json::to_string(stored).context("serialize sync credentials")?;
    let storage = rabby_sync::keychain::store_secrets(
        &[(STORED_CREDENTIALS_ACCOUNT, json.as_str())],
        LEGACY_CREDENTIAL_ACCOUNTS,
    )?
    .unwrap_or(SecretStorage::Keyring);
    Ok(storage)
}

/// Persist backend credentials to the keychain (FR-E05).
///
/// All backend credentials live inside the consolidated application secrets
/// keychain entry. Returns `Ok(true)` when the secret fell back to the local
/// file because the OS keychain was unavailable, so the UI can show an
/// explicit warning.
pub fn save_stored_credentials(credentials: &SyncCredentials) -> Result<bool> {
    let stored = StoredSyncCredentials::from_credentials(credentials);
    let storage = store_consolidated_credentials(&stored)?;
    Ok(storage == SecretStorage::File)
}

fn load_legacy_credentials() -> Result<StoredSyncCredentials> {
    let load = |account: &str| -> Result<String> {
        Ok(rabby_sync::load_secret(account)?.unwrap_or_default())
    };
    Ok(StoredSyncCredentials {
        webdav_password: load(LEGACY_CREDENTIAL_ACCOUNTS[0])?,
        webdav_token: load(LEGACY_CREDENTIAL_ACCOUNTS[1])?,
        s3_access_key: load(LEGACY_CREDENTIAL_ACCOUNTS[2])?,
        s3_secret_key: load(LEGACY_CREDENTIAL_ACCOUNTS[3])?,
    })
}

/// Load stored backend credentials (master password is not loaded).
///
/// Prefers the consolidated sync entry; older installs that stored each
/// credential separately are still supported via the keychain migration.
pub fn load_stored_credentials() -> Result<SyncCredentials> {
    if let Some(json) = rabby_sync::load_secret(STORED_CREDENTIALS_ACCOUNT)? {
        match serde_json::from_str::<StoredSyncCredentials>(&json) {
            Ok(stored) => return Ok(stored.into_credentials()),
            Err(error) => {
                tracing::warn!("Ignoring invalid consolidated sync credentials entry: {error}");
                return Ok(SyncCredentials::default());
            }
        }
    }
    Ok(load_legacy_credentials()?.into_credentials())
}

/// Build a sync payload from the current Home state (FR-D01..D03).
pub fn payload_from_state(state: &crate::home::HomeState) -> SyncPayload {
    SyncPayload {
        profiles: state
            .connections
            .iter()
            .map(|item| item.profile.clone())
            .collect(),
        groups: state.groups.clone(),
        accounts: Vec::new(),
        secrets: Vec::new(),
        settings: None,
        tombstones: Vec::new(),
    }
}

/// Build a full sync payload including saved accounts and their secrets.
pub fn build_payload(
    state: &crate::home::HomeState,
    accounts: &[Account],
    secrets: Vec<rabby_sync::SecretRecord>,
    settings: rabby_settings::AppSettings,
    tombstones: Vec<rabby_sync::Tombstone>,
) -> SyncPayload {
    let mut payload = payload_from_state(state);
    payload.accounts = accounts.to_vec();
    payload.secrets = secrets;
    payload.settings = Some(settings);
    payload.tombstones = tombstones;
    payload
}

#[cfg(test)]
mod tests {
    use super::*;
    use rabby_core::profile::Profile;
    use rabby_sync::Group;

    fn local_settings(path: &std::path::Path) -> SyncSettings {
        SyncSettings {
            backend: "local".to_string(),
            local_path: path.to_string_lossy().to_string(),
            namespace: "test-ns".to_string(),
            ..Default::default()
        }
    }

    fn test_credentials() -> SyncCredentials {
        SyncCredentials {
            master_password: "master-password".to_string(),
            ..SyncCredentials::default()
        }
    }

    #[test]
    fn test_stored_sync_credentials_roundtrip() {
        let credentials = SyncCredentials {
            webdav_password: "webdav-password".to_string(),
            webdav_token: "webdav-token".to_string(),
            s3_access_key: "access".to_string(),
            s3_secret_key: "secret".to_string(),
            master_password: "master-password".to_string(),
            ..SyncCredentials::default()
        };
        let stored = StoredSyncCredentials::from_credentials(&credentials);
        let json = serde_json::to_string(&stored).unwrap();
        let decoded: StoredSyncCredentials = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, stored);

        let restored = decoded.into_credentials();
        assert_eq!(restored.webdav_password, "webdav-password");
        assert_eq!(restored.webdav_token, "webdav-token");
        assert_eq!(restored.s3_access_key, "access");
        assert_eq!(restored.s3_secret_key, "secret");
        assert!(restored.master_password.is_empty());
    }

    #[test]
    fn test_stored_sync_credentials_empty() {
        assert!(StoredSyncCredentials::default().is_empty());
        let stored = StoredSyncCredentials {
            s3_secret_key: "secret".to_string(),
            ..Default::default()
        };
        assert!(!stored.is_empty());
    }

    #[test]
    fn test_build_backend_config_webdav() {
        let settings = SyncSettings {
            webdav_url: "https://dav.example.com/dav".to_string(),
            webdav_username: "alice".to_string(),
            ..Default::default()
        };
        let credentials = SyncCredentials {
            webdav_password: "secret".to_string(),
            ..SyncCredentials::default()
        };
        let config = build_backend_config(&settings, &credentials).unwrap();
        match config {
            BackendConfig::WebDAV {
                url,
                username,
                password,
                bearer_token,
            } => {
                assert_eq!(url, "https://dav.example.com/dav");
                assert_eq!(username.as_deref(), Some("alice"));
                assert_eq!(password.as_deref(), Some("secret"));
                assert!(bearer_token.is_none());
            }
            _ => panic!("expected WebDAV config"),
        }
    }

    #[test]
    fn test_build_backend_config_webdav_prefers_bearer_token() {
        let settings = SyncSettings {
            webdav_url: "https://dav.example.com".to_string(),
            ..Default::default()
        };
        let credentials = SyncCredentials {
            webdav_password: "secret".to_string(),
            webdav_token: "token".to_string(),
            ..SyncCredentials::default()
        };
        let config = build_backend_config(&settings, &credentials).unwrap();
        match config {
            BackendConfig::WebDAV { bearer_token, .. } => {
                assert_eq!(bearer_token.as_deref(), Some("token"));
            }
            _ => panic!("expected WebDAV config"),
        }
    }

    #[test]
    fn test_build_backend_config_webdav_validation() {
        let mut settings = SyncSettings::default();
        let credentials = SyncCredentials::default();
        assert!(build_backend_config(&settings, &credentials).is_err());

        settings.webdav_url = "dav.example.com".to_string();
        assert!(build_backend_config(&settings, &credentials).is_err());

        settings.webdav_url = "https://dav.example.com".to_string();
        settings.webdav_username = "alice".to_string();
        assert!(build_backend_config(&settings, &credentials).is_err());
    }

    #[test]
    fn test_build_backend_config_s3() {
        let settings = SyncSettings {
            backend: "s3".to_string(),
            s3_endpoint: "https://r2.example.com".to_string(),
            s3_region: "auto".to_string(),
            s3_bucket: "rabby-sync".to_string(),
            s3_path_style: false,
            ..Default::default()
        };
        let credentials = SyncCredentials {
            s3_access_key: "access".to_string(),
            s3_secret_key: "secret".to_string(),
            ..SyncCredentials::default()
        };
        let config = build_backend_config(&settings, &credentials).unwrap();
        match config {
            BackendConfig::S3 {
                endpoint,
                region,
                bucket,
                access_key,
                secret_key,
                path_style,
            } => {
                assert_eq!(endpoint.as_deref(), Some("https://r2.example.com"));
                assert_eq!(region, "auto");
                assert_eq!(bucket, "rabby-sync");
                assert_eq!(access_key, "access");
                assert_eq!(secret_key, "secret");
                assert!(!path_style);
            }
            _ => panic!("expected S3 config"),
        }
    }

    #[test]
    fn test_build_backend_config_s3_validation() {
        let mut settings = SyncSettings {
            backend: "s3".to_string(),
            ..Default::default()
        };
        let mut credentials = SyncCredentials::default();
        assert!(build_backend_config(&settings, &credentials).is_err());
        settings.s3_bucket = "bucket".to_string();
        assert!(build_backend_config(&settings, &credentials).is_err());
        credentials.s3_access_key = "access".to_string();
        credentials.s3_secret_key = "secret".to_string();
        assert!(build_backend_config(&settings, &credentials).is_ok());
    }

    #[test]
    fn test_build_backend_config_unknown_backend() {
        let settings = SyncSettings {
            backend: "ftp".to_string(),
            ..Default::default()
        };
        assert!(build_backend_config(&settings, &SyncCredentials::default()).is_err());
    }

    #[tokio::test]
    async fn test_execute_action_local_roundtrip() {
        let dir = tempfile::TempDir::new().unwrap();
        let settings = local_settings(dir.path());
        let credentials = test_credentials();

        let mut payload = SyncPayload::new();
        payload
            .profiles
            .push(Profile::new_local("Local Shell".to_string()));
        payload.groups.push(Group::new("Work"));

        let (result, _) = execute_action(
            SyncAction::TestConnection,
            &settings,
            &credentials,
            payload.clone(),
        )
        .await;
        let outcome = result.unwrap();
        assert!(outcome.message.contains("Connection succeeded"));

        let (result, payload_after) = execute_action(
            SyncAction::SyncNow,
            &settings,
            &credentials,
            payload.clone(),
        )
        .await;
        let outcome = result.unwrap();
        assert!(outcome.message.contains("Uploaded"), "{}", outcome.message);
        assert!(!outcome.state_changed);
        assert_eq!(payload_after.profiles.len(), 1);

        let mut other = SyncPayload::new();
        other.groups.push(Group::new("Existing"));
        let (result, restored) =
            execute_action(SyncAction::Restore, &settings, &credentials, other).await;
        let outcome = result.unwrap();
        assert!(outcome.state_changed, "{}", outcome.message);
        assert_eq!(restored.profiles.len(), 1);
        assert_eq!(restored.groups.len(), 2);
    }

    #[tokio::test]
    async fn test_execute_action_requires_master_password() {
        let dir = tempfile::TempDir::new().unwrap();
        let settings = local_settings(dir.path());
        let credentials = SyncCredentials::default();
        let (result, _) = execute_action(
            SyncAction::SyncNow,
            &settings,
            &credentials,
            SyncPayload::new(),
        )
        .await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_execute_action_wrong_master_password_on_restore() {
        let dir = tempfile::TempDir::new().unwrap();
        let settings = local_settings(dir.path());
        let credentials = test_credentials();
        let (result, payload) = execute_action(
            SyncAction::SyncNow,
            &settings,
            &credentials,
            SyncPayload::new(),
        )
        .await;
        assert!(result.is_ok(), "{:?}", payload.is_empty());

        let wrong = SyncCredentials {
            master_password: "wrong".to_string(),
            ..SyncCredentials::default()
        };
        let (result, _) =
            execute_action(SyncAction::Restore, &settings, &wrong, SyncPayload::new()).await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_execute_action_reset_local_restores_remote_only() {
        let dir = tempfile::TempDir::new().unwrap();
        let settings = local_settings(dir.path());
        let credentials = test_credentials();

        let mut remote = SyncPayload::new();
        remote.groups.push(Group::new("Remote"));
        let (result, _) =
            execute_action(SyncAction::SyncNow, &settings, &credentials, remote).await;
        assert!(result.is_ok());

        let mut local = SyncPayload::new();
        local.groups.push(Group::new("Local Bad Data"));
        let (result, restored) =
            execute_action(SyncAction::ResetLocal, &settings, &credentials, local).await;
        let outcome = result.unwrap();
        assert!(outcome.state_changed);
        assert_eq!(restored.groups.len(), 1);
        assert_eq!(restored.groups[0].name, "Remote");
    }

    #[tokio::test]
    async fn test_execute_action_reset_local_fails_on_wrong_password() {
        let dir = tempfile::TempDir::new().unwrap();
        let settings = local_settings(dir.path());
        let credentials = test_credentials();
        let mut remote = SyncPayload::new();
        remote.groups.push(Group::new("Remote"));
        let (result, _) =
            execute_action(SyncAction::SyncNow, &settings, &credentials, remote).await;
        assert!(result.is_ok());

        let wrong = SyncCredentials {
            master_password: "wrong".to_string(),
            ..SyncCredentials::default()
        };
        let (result, _) = execute_action(
            SyncAction::ResetLocal,
            &settings,
            &wrong,
            SyncPayload::new(),
        )
        .await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_execute_action_rekey_reencrypts_remote() {
        let dir = tempfile::TempDir::new().unwrap();
        let settings = local_settings(dir.path());
        let old_credentials = test_credentials();
        let mut payload = SyncPayload::new();
        payload.groups.push(Group::new("Work"));
        let (result, _) =
            execute_action(SyncAction::SyncNow, &settings, &old_credentials, payload).await;
        assert!(result.is_ok());

        let new_credentials = SyncCredentials {
            master_password: "new-master-password".to_string(),
            previous_master_password: old_credentials.master_password.clone(),
            ..SyncCredentials::default()
        };
        let mut local = SyncPayload::new();
        local.groups.push(Group::new("Local"));
        let (result, merged) =
            execute_action(SyncAction::Rekey, &settings, &new_credentials, local).await;
        let outcome = result.unwrap();
        assert!(outcome.state_changed);
        assert_eq!(merged.groups.len(), 2);

        let (result, _) = execute_action(
            SyncAction::Restore,
            &settings,
            &old_credentials,
            SyncPayload::new(),
        )
        .await;
        assert!(result.is_err());

        let (result, restored) = execute_action(
            SyncAction::Restore,
            &settings,
            &new_credentials,
            SyncPayload::new(),
        )
        .await;
        assert!(result.is_ok());
        assert_eq!(restored.groups.len(), 2);
    }
    #[tokio::test]
    async fn test_execute_action_syncs_newer_remote_settings() {
        let dir = tempfile::TempDir::new().unwrap();
        let settings = local_settings(dir.path());
        let credentials = test_credentials();

        let mut remote_payload = SyncPayload::new();
        let mut remote_settings = rabby_settings::AppSettings::default();
        remote_settings.terminal.line_height = 2.2;
        remote_settings.updated_at = 1_000;
        remote_payload.settings = Some(remote_settings);
        let (result, _) =
            execute_action(SyncAction::SyncNow, &settings, &credentials, remote_payload).await;
        assert!(result.is_ok());

        let mut local_payload = SyncPayload::new();
        let local_settings = rabby_settings::AppSettings {
            updated_at: 500,
            ..Default::default()
        };
        local_payload.settings = Some(local_settings);
        let (result, payload_after) =
            execute_action(SyncAction::SyncNow, &settings, &credentials, local_payload).await;
        let outcome = result.unwrap();
        assert!(outcome.settings_changed);
        let merged = payload_after.settings.unwrap();
        assert_eq!(merged.terminal.line_height, 2.2);
    }
}
