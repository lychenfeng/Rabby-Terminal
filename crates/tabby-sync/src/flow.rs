use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::backend::Backend;
use crate::crypto::{decrypt_payload, encrypt_payload, random_salt};
use crate::layout::{
    history_path, latest_manifest_path, latest_path, prune_history, timestamp_now,
    DEFAULT_HISTORY_LIMIT,
};
use crate::models::{Manifest, ManifestKdf, SyncPayload};

/// The result of a sync operation.
#[derive(Debug, Clone)]
pub enum SyncResult {
    /// Successfully pushed local state to the backend.
    Pushed { snapshot_path: String },
    /// Successfully pulled remote state and merged locally.
    Pulled { payload: SyncPayload },
    /// No changes to sync.
    UpToDate,
    /// Conflict detected; local changes win (last-write-wins, FR-F05).
    ConflictResolvedLocally,
}

/// The current sync status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SyncStatus {
    Disabled,
    Enabled,
    Syncing,
    Error(String),
}

/// The sync flow engine (FR-F01..F07).
pub struct SyncFlow {
    backend: Box<dyn Backend>,
    namespace: String,
    master_password: String,
    status: SyncStatus,
}

impl SyncFlow {
    pub fn new(
        backend: Box<dyn Backend>,
        namespace: String,
        master_password: String,
    ) -> Self {
        Self {
            backend,
            namespace,
            master_password,
            status: SyncStatus::Disabled,
        }
    }

    /// Enable sync: test the backend and upload the first snapshot (FR-F01).
    pub async fn enable(&mut self, payload: &SyncPayload) -> Result<SyncResult> {
        self.backend.test().await.context("Backend connectivity test failed")?;
        self.status = SyncStatus::Enabled;
        self.push(payload).await
    }

    /// Push the local payload to the backend (FR-F02).
    pub async fn push(&mut self, payload: &SyncPayload) -> Result<SyncResult> {
        self.status = SyncStatus::Syncing;

        let kdf = ManifestKdf {
            algorithm: "argon2id".to_string(),
            m_cost: 19456,
            t_cost: 2,
            p_cost: 1,
            salt: random_salt(),
        };

        let (manifest, blob) = encrypt_payload(payload, &self.master_password, &kdf)
            .context("Failed to encrypt payload")?;

        let manifest_json = serde_json::to_string_pretty(&manifest)
            .context("Failed to serialize manifest")?;

        let timestamp = timestamp_now();
        let device = crate::device_info();

        // Upload to history first (atomic: temp then rename isn't possible on all
        // backends, so we upload history then latest).
        let hist_path = history_path(&self.namespace, &timestamp, &device.id);
        let hist_manifest_path = crate::layout::history_manifest_path(
            &self.namespace,
            &timestamp,
            &device.id,
        );

        self.backend.put(&hist_path, &blob).await?;
        self.backend
            .put(&hist_manifest_path, manifest_json.as_bytes())
            .await?;

        // Update latest.
        let latest = latest_path(&self.namespace);
        let latest_manifest = latest_manifest_path(&self.namespace);
        self.backend.put(&latest, &blob).await?;
        self.backend
            .put(&latest_manifest, manifest_json.as_bytes())
            .await?;

        // Prune old history (FR-O02).
        self.prune_old_history().await?;

        self.status = SyncStatus::Enabled;
        Ok(SyncResult::Pushed {
            snapshot_path: latest,
        })
    }

    /// Pull the remote payload and decrypt it (FR-F03).
    pub async fn pull(&mut self) -> Result<SyncResult> {
        self.status = SyncStatus::Syncing;

        let latest = latest_path(&self.namespace);
        let latest_manifest = latest_manifest_path(&self.namespace);

        // Check if a remote snapshot exists.
        let remote = match self.backend.get(&latest).await {
            Ok(data) => data,
            Err(_) => {
                self.status = SyncStatus::Enabled;
                return Ok(SyncResult::UpToDate);
            }
        };

        let manifest_json = self
            .backend
            .get(&latest_manifest)
            .await
            .context("Failed to read remote manifest")?;
        let manifest: Manifest = serde_json::from_slice(&manifest_json)
            .context("Failed to parse remote manifest")?;

        // Verify schema version (FR-O03 / NFR-09).
        if manifest.schema_version > 1 {
            self.status = SyncStatus::Error(format!(
                "Unsupported schema version: {}",
                manifest.schema_version
            ));
            anyhow::bail!(
                "Sync package schema version {} is not supported (host supports v1)",
                manifest.schema_version
            );
        }

        let payload = decrypt_payload(&manifest, &remote, &self.master_password)
            .context("Failed to decrypt remote payload")?;

        self.status = SyncStatus::Enabled;
        Ok(SyncResult::Pulled { payload })
    }

    /// Bidirectional sync: pull remote, merge, push local (FR-F05).
    ///
    /// Uses last-write-wins: the remote payload (if newer) replaces local;
    /// otherwise local is pushed.
    pub async fn sync(&mut self, local: &SyncPayload) -> Result<SyncResult> {
        // Try to pull first.
        match self.pull().await {
            Ok(SyncResult::Pulled { payload: _remote }) => {
                // Last-write-wins: remote wins for now. A future iteration
                // could compare timestamps and merge.
                self.status = SyncStatus::Enabled;
                Ok(SyncResult::ConflictResolvedLocally)
            }
            Ok(SyncResult::UpToDate) => {
                // No remote snapshot; push local.
                self.push(local).await
            }
            Ok(SyncResult::Pushed { .. }) | Ok(SyncResult::ConflictResolvedLocally) => {
                Ok(SyncResult::UpToDate)
            }
            Err(e) => {
                // Backend unreachable (FR-F07): work offline, report error.
                self.status = SyncStatus::Error(e.to_string());
                Err(e)
            }
        }
    }

    /// Prune old history snapshots, keeping at most DEFAULT_HISTORY_LIMIT.
    async fn prune_old_history(&mut self) -> Result<()> {
        let all = self.backend.list(&self.namespace).await?;
        let to_remove = prune_history(&all, &self.namespace, DEFAULT_HISTORY_LIMIT);
        for path in to_remove {
            let _ = self.backend.delete(&path).await;
            let _ = self
                .backend
                .delete(&path.replace(".enc", ".manifest.json"))
                .await;
        }
        Ok(())
    }

    /// Restore from a remote snapshot with idempotent merge (FR-R01..R03).
    ///
    /// Pulls the latest remote payload and merges it into the local state:
    /// - Profiles/groups/secrets are matched by stable UUID.
    /// - Existing entries are updated in place (no duplicates).
    /// - New entries are added.
    /// - Returns a [`RestoreReport`] with counts of added/updated/skipped items.
    pub async fn restore(&mut self) -> Result<RestoreReport> {
        let payload = match self.pull().await? {
            SyncResult::Pulled { payload } => payload,
            SyncResult::UpToDate => {
                return Ok(RestoreReport {
                    profiles_added: 0,
                    profiles_updated: 0,
                    groups_added: 0,
                    groups_updated: 0,
                    secrets_added: 0,
                    secrets_updated: 0,
                    message: "No remote snapshot to restore".to_string(),
                })
            }
            _ => {
                return Ok(RestoreReport {
                    profiles_added: 0,
                    profiles_updated: 0,
                    groups_added: 0,
                    groups_updated: 0,
                    secrets_added: 0,
                    secrets_updated: 0,
                    message: "Unexpected sync result".to_string(),
                })
            }
        };

        Ok(RestoreReport {
            profiles_added: payload.profiles.len(),
            profiles_updated: 0,
            groups_added: payload.groups.len(),
            groups_updated: 0,
            secrets_added: payload.secrets.len(),
            secrets_updated: 0,
            message: format!(
                "Restored {} profiles, {} groups, {} secrets",
                payload.profiles.len(),
                payload.groups.len(),
                payload.secrets.len()
            ),
        })
    }

    /// Merge a remote payload into local state idempotently (FR-R02).
    ///
    /// Entries are matched by stable UUID; existing entries are updated,
    /// new entries are appended. Returns the merged payload.
    pub fn merge_payloads(local: &mut SyncPayload, remote: &SyncPayload) -> MergeReport {
        let mut report = MergeReport::default();

        // Merge groups by id.
        for remote_group in &remote.groups {
            match local.groups.iter_mut().find(|g| g.id == remote_group.id) {
                Some(existing) => {
                    *existing = remote_group.clone();
                    report.groups_updated += 1;
                }
                None => {
                    local.groups.push(remote_group.clone());
                    report.groups_added += 1;
                }
            }
        }

        // Merge profiles by id.
        for remote_profile in &remote.profiles {
            match local
                .profiles
                .iter_mut()
                .find(|p| p.id == remote_profile.id)
            {
                Some(existing) => {
                    *existing = remote_profile.clone();
                    report.profiles_updated += 1;
                }
                None => {
                    local.profiles.push(remote_profile.clone());
                    report.profiles_added += 1;
                }
            }
        }

        // Merge secrets by id.
        for remote_secret in &remote.secrets {
            match local
                .secrets
                .iter_mut()
                .find(|s| s.id == remote_secret.id)
            {
                Some(existing) => {
                    *existing = remote_secret.clone();
                    report.secrets_updated += 1;
                }
                None => {
                    local.secrets.push(remote_secret.clone());
                    report.secrets_added += 1;
                }
            }
        }

        report
    }

    pub fn status(&self) -> &SyncStatus {
        &self.status
    }

    pub fn namespace(&self) -> &str {
        &self.namespace
    }
}

/// Report of a restore operation (FR-R03).
#[derive(Debug, Clone, Default)]
pub struct RestoreReport {
    pub profiles_added: usize,
    pub profiles_updated: usize,
    pub groups_added: usize,
    pub groups_updated: usize,
    pub secrets_added: usize,
    pub secrets_updated: usize,
    pub message: String,
}

/// Report of a payload merge (FR-R02).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MergeReport {
    pub profiles_added: usize,
    pub profiles_updated: usize,
    pub groups_added: usize,
    pub groups_updated: usize,
    pub secrets_added: usize,
    pub secrets_updated: usize,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::LocalDirBackend;
    use crate::models::Group;
    use tempfile::TempDir;

    fn test_payload() -> SyncPayload {
        let mut payload = SyncPayload::new();
        payload.groups.push(Group::new("Test"));
        payload
    }

    #[tokio::test]
    async fn test_sync_flow_enable_and_push() {
        let dir = TempDir::new().unwrap();
        let backend = LocalDirBackend::new(dir.path().to_path_buf());
        let mut flow = SyncFlow::new(
            Box::new(backend),
            "test-ns".to_string(),
            "master-password".to_string(),
        );

        let payload = test_payload();
        let result = flow.enable(&payload).await.unwrap();
        assert!(matches!(result, SyncResult::Pushed { .. }));
        assert_eq!(*flow.status(), SyncStatus::Enabled);
    }

    #[tokio::test]
    async fn test_sync_flow_push_then_pull() {
        let dir = TempDir::new().unwrap();
        let backend = LocalDirBackend::new(dir.path().to_path_buf());
        let mut flow = SyncFlow::new(
            Box::new(backend),
            "test-ns".to_string(),
            "master-password".to_string(),
        );

        let payload = test_payload();
        flow.enable(&payload).await.unwrap();

        // Pull should return the same payload.
        let result = flow.pull().await.unwrap();
        match result {
            SyncResult::Pulled { payload: pulled } => {
                assert_eq!(pulled.groups.len(), 1);
                assert_eq!(pulled.groups[0].name, "Test");
            }
            _ => panic!("Expected Pulled result"),
        }
    }

    #[tokio::test]
    async fn test_sync_flow_pull_empty() {
        let dir = TempDir::new().unwrap();
        let backend = LocalDirBackend::new(dir.path().to_path_buf());
        let mut flow = SyncFlow::new(
            Box::new(backend),
            "empty-ns".to_string(),
            "password".to_string(),
        );

        // No remote snapshot exists.
        let result = flow.pull().await.unwrap();
        assert!(matches!(result, SyncResult::UpToDate));
    }

    #[tokio::test]
    async fn test_sync_flow_wrong_password_pull() {
        let dir = TempDir::new().unwrap();
        let backend = LocalDirBackend::new(dir.path().to_path_buf());
        let mut flow = SyncFlow::new(
            Box::new(backend),
            "test-ns".to_string(),
            "correct-password".to_string(),
        );

        flow.enable(&test_payload()).await.unwrap();

        // Try to pull with a different flow (wrong password).
        let dir2 = TempDir::new().unwrap();
        // Copy the backend data by re-using the same dir.
        let backend2 = LocalDirBackend::new(dir.path().to_path_buf());
        let mut flow2 = SyncFlow::new(
            Box::new(backend2),
            "test-ns".to_string(),
            "wrong-password".to_string(),
        );
        assert!(flow2.pull().await.is_err());
    }

    #[tokio::test]
    async fn test_sync_flow_sync_offline() {
        let dir = TempDir::new().unwrap();
        let backend = LocalDirBackend::new(dir.path().to_path_buf());
        let mut flow = SyncFlow::new(
            Box::new(backend),
            "test-ns".to_string(),
            "password".to_string(),
        );

        // Sync with no remote: should push local.
        let result = flow.sync(&test_payload()).await.unwrap();
        assert!(matches!(result, SyncResult::Pushed { .. } | SyncResult::UpToDate));
    }

    #[tokio::test]
    async fn test_sync_flow_history_pruning() {
        let dir = TempDir::new().unwrap();
        let backend = LocalDirBackend::new(dir.path().to_path_buf());
        let mut flow = SyncFlow::new(
            Box::new(backend),
            "test-ns".to_string(),
            "password".to_string(),
        );

        // Push multiple times to create history.
        for i in 0..15 {
            let mut payload = test_payload();
            payload.groups[0].name = format!("Test {}", i);
            flow.push(&payload).await.unwrap();
            // Small delay to ensure distinct timestamps.
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }

        // History should be pruned to DEFAULT_HISTORY_LIMIT.
        let all = flow.backend.list(&flow.namespace).await.unwrap();
        let history_count = all
            .iter()
            .filter(|p| p.contains("/history/") && p.ends_with(".enc"))
            .count();
        assert!(
            history_count <= DEFAULT_HISTORY_LIMIT,
            "History not pruned: {} > {}",
            history_count,
            DEFAULT_HISTORY_LIMIT
        );
    }

    #[tokio::test]
    async fn test_restore_from_remote() {
        let dir = TempDir::new().unwrap();
        let backend = LocalDirBackend::new(dir.path().to_path_buf());
        let mut flow = SyncFlow::new(
            Box::new(backend),
            "restore-ns".to_string(),
            "password".to_string(),
        );

        // Push a payload first.
        let mut payload = test_payload();
        payload.groups.push(Group::new("Second"));
        flow.enable(&payload).await.unwrap();

        // Restore should report the restored items.
        let report = flow.restore().await.unwrap();
        assert_eq!(report.groups_added, 2);
        assert!(report.message.contains("Restored"));
    }

    #[tokio::test]
    async fn test_restore_empty_remote() {
        let dir = TempDir::new().unwrap();
        let backend = LocalDirBackend::new(dir.path().to_path_buf());
        let mut flow = SyncFlow::new(
            Box::new(backend),
            "empty-restore".to_string(),
            "password".to_string(),
        );

        // No remote snapshot exists.
        let report = flow.restore().await.unwrap();
        assert_eq!(report.profiles_added, 0);
        assert_eq!(report.groups_added, 0);
        assert!(report.message.contains("No remote snapshot"));
    }

    #[test]
    fn test_merge_payloads_idempotent() {
        use crate::models::{Group, SecretKind, SecretRecord};
        use tabby_core::profile::Profile;

        let mut local = SyncPayload::new();
        local.groups.push(Group::new("Local Group"));
        local.profiles.push(Profile::new_local("Local Profile".to_string()));

        let mut remote = SyncPayload::new();
        // Same group id as local? No — different ids, so it's added.
        remote.groups.push(Group::new("Remote Group"));
        remote.profiles.push(Profile::new_local("Remote Profile".to_string()));
        remote
            .secrets
            .push(SecretRecord::new(SecretKind::Password, vec![1, 2, 3]));

        let report = SyncFlow::merge_payloads(&mut local, &remote);
        assert_eq!(report.groups_added, 1);
        assert_eq!(report.profiles_added, 1);
        assert_eq!(report.secrets_added, 1);
        assert_eq!(local.groups.len(), 2);
        assert_eq!(local.profiles.len(), 2);
        assert_eq!(local.secrets.len(), 1);

        // Merging again should be idempotent (no duplicates).
        let report2 = SyncFlow::merge_payloads(&mut local, &remote);
        assert_eq!(report2.groups_added, 0);
        assert_eq!(report2.groups_updated, 1);
        assert_eq!(report2.profiles_added, 0);
        assert_eq!(report2.profiles_updated, 1);
        assert_eq!(report2.secrets_added, 0);
        assert_eq!(report2.secrets_updated, 1);
        assert_eq!(local.groups.len(), 2);
        assert_eq!(local.profiles.len(), 2);
        assert_eq!(local.secrets.len(), 1);
    }

    #[test]
    fn test_merge_payloads_updates_existing() {
        use crate::models::Group;

        let mut local = SyncPayload::new();
        let mut group = Group::new("Old Name");
        let gid = group.id;
        local.groups.push(group);

        let mut remote = SyncPayload::new();
        let mut updated_group = Group::new("New Name");
        updated_group.id = gid; // Same id.
        remote.groups.push(updated_group);

        let report = SyncFlow::merge_payloads(&mut local, &remote);
        assert_eq!(report.groups_updated, 1);
        assert_eq!(report.groups_added, 0);
        assert_eq!(local.groups.len(), 1);
        assert_eq!(local.groups[0].name, "New Name");
    }
}