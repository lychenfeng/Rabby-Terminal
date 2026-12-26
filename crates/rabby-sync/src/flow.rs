use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

use crate::backend::Backend;
use crate::crypto::{decrypt_payload, encrypt_payload, random_salt};
use crate::layout::{
    history_path, latest_manifest_path, latest_path, prune_history, timestamp_now,
    DEFAULT_HISTORY_LIMIT,
};

use crate::models::{Manifest, ManifestKdf, SyncPayload};
use rabby_core::t;

/// The result of a sync operation.
#[derive(Debug, Clone)]
pub enum SyncResult {
    /// Successfully pushed local state to the backend.
    Pushed { snapshot_path: String },
    /// Successfully pulled remote state and merged locally.
    Pulled { payload: Box<SyncPayload> },
    /// No changes to sync.
    UpToDate,
    /// Remote changes were merged into local state and uploaded (FR-F05).
    Merged {
        report: MergeReport,
        snapshot_path: String,
    },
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
    history_limit: usize,
    status: SyncStatus,
}

impl SyncFlow {
    pub fn new(backend: Box<dyn Backend>, namespace: String, master_password: String) -> Self {
        Self {
            backend,
            namespace,
            master_password,
            history_limit: DEFAULT_HISTORY_LIMIT,
            status: SyncStatus::Disabled,
        }
    }

    /// Configure how many historical snapshots to keep (FR-O02).
    pub fn with_history_limit(mut self, limit: usize) -> Self {
        self.history_limit = limit.max(1);
        self
    }

    /// Enable sync: test the backend and upload the first snapshot (FR-F01).
    pub async fn enable(&mut self, payload: &SyncPayload) -> Result<SyncResult> {
        self.backend
            .test()
            .await
            .context("Backend connectivity test failed")?;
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

        let manifest_json =
            serde_json::to_string_pretty(&manifest).context("Failed to serialize manifest")?;

        let timestamp = timestamp_now();
        let device = crate::device_info();

        // Upload to history first (atomic: temp then rename isn't possible on all
        // backends, so we upload history then latest).
        let hist_path = history_path(&self.namespace, &timestamp, &device.id);
        let hist_manifest_path =
            crate::layout::history_manifest_path(&self.namespace, &timestamp, &device.id);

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

        // Distinguish "no snapshot yet" from connectivity/auth errors.
        let exists = match self.backend.exists(&latest).await {
            Ok(exists) => exists,
            Err(error) => {
                self.status = SyncStatus::Error(error.to_string());
                return Err(error).context("Failed to check remote snapshot");
            }
        };
        if !exists {
            self.status = SyncStatus::Enabled;
            return Ok(SyncResult::UpToDate);
        }

        let remote = match self.backend.get(&latest).await {
            Ok(data) => data,
            Err(error) => {
                self.status = SyncStatus::Error(error.to_string());
                return Err(error).context("Failed to read remote snapshot");
            }
        };
        let manifest_json = match self.backend.get(&latest_manifest).await {
            Ok(data) => data,
            Err(error) => {
                self.status = SyncStatus::Error(error.to_string());
                return Err(error).context("Failed to read remote manifest");
            }
        };
        let manifest: Manifest = match serde_json::from_slice(&manifest_json) {
            Ok(manifest) => manifest,
            Err(error) => {
                self.status =
                    SyncStatus::Error(format!("Failed to parse remote manifest: {error}"));
                return Err(error).context("Failed to parse remote manifest");
            }
        };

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

        let payload = match decrypt_payload(&manifest, &remote, &self.master_password) {
            Ok(payload) => payload,
            Err(error) => {
                self.status = SyncStatus::Error(error.to_string());
                return Err(error).context("Failed to decrypt remote payload");
            }
        };

        self.status = SyncStatus::Enabled;
        Ok(SyncResult::Pulled {
            payload: Box::new(payload),
        })
    }

    /// Bidirectional sync: pull remote, merge by stable ID, push merged
    /// state back (FR-F05, FR-R02).
    ///
    /// Merge is last-write-wins per entry: matching IDs take the remote
    /// version, new remote entries are appended, and local-only entries are
    /// kept. The merged payload is returned via out-parameter and uploaded so
    /// both sides converge.
    pub async fn sync(&mut self, local: &mut SyncPayload) -> Result<SyncResult> {
        // Try to pull first.
        match self.pull().await {
            Ok(SyncResult::Pulled { payload: remote }) => {
                let report = Self::merge_payloads(local, &remote);
                match self.push(local).await? {
                    SyncResult::Pushed { snapshot_path } => Ok(SyncResult::Merged {
                        report,
                        snapshot_path,
                    }),
                    other => Ok(other),
                }
            }
            Ok(SyncResult::UpToDate) => {
                // No remote snapshot; push local.
                self.push(local).await
            }
            Ok(other) => Ok(other),
            Err(e) => {
                // Backend unreachable (FR-F07): work offline, report error.
                self.status = SyncStatus::Error(e.to_string());
                Err(e)
            }
        }
    }

    /// Re-encrypt the remote latest snapshot with the flow's current master
    /// password (FR-E07).
    ///
    /// Pulls the remote snapshot with `old_password`, merges it into `local`,
    /// pushes the merged payload encrypted with the new password, and prunes
    /// older history snapshots so they are no longer readable with the old
    /// password.
    pub async fn rekey(
        &mut self,
        old_password: &str,
        local: &mut SyncPayload,
    ) -> Result<MergeReport> {
        let new_password = std::mem::replace(&mut self.master_password, old_password.to_string());
        let pulled = self.pull().await;
        self.master_password = new_password;
        let report = match pulled? {
            SyncResult::Pulled { payload: remote } => Self::merge_payloads(local, &remote),
            _ => MergeReport::default(),
        };
        self.push(local).await?;
        let _ = self.prune_history_to(1).await;
        Ok(report)
    }

    /// Prune old history snapshots, keeping at most DEFAULT_HISTORY_LIMIT.
    async fn prune_old_history(&mut self) -> Result<()> {
        self.prune_history_to(self.history_limit).await
    }

    /// Prune history snapshots, keeping at most `limit` most recent ones.
    async fn prune_history_to(&mut self, limit: usize) -> Result<()> {
        let all = self.backend.list(&self.namespace).await?;
        let to_remove = prune_history(&all, &self.namespace, limit);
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
            SyncResult::Pulled { payload } => *payload,
            SyncResult::UpToDate => {
                return Ok(RestoreReport {
                    profiles_added: 0,
                    profiles_updated: 0,
                    groups_added: 0,
                    groups_updated: 0,
                    accounts_added: 0,
                    accounts_updated: 0,
                    secrets_added: 0,
                    secrets_updated: 0,
                    profiles_removed: 0,
                    groups_removed: 0,
                    accounts_removed: 0,
                    settings_updated: false,
                    tombstones_updated: false,
                    message: t!("sync_core.restore_no_snapshot").to_string(),
                })
            }
            _ => {
                return Ok(RestoreReport {
                    profiles_added: 0,
                    profiles_updated: 0,
                    groups_added: 0,
                    groups_updated: 0,
                    accounts_added: 0,
                    accounts_updated: 0,
                    secrets_added: 0,
                    secrets_updated: 0,
                    profiles_removed: 0,
                    groups_removed: 0,
                    accounts_removed: 0,
                    settings_updated: false,
                    tombstones_updated: false,
                    message: t!("sync_core.restore_unexpected").to_string(),
                })
            }
        };

        Ok(RestoreReport {
            profiles_added: payload.profiles.len(),
            profiles_updated: 0,
            groups_added: payload.groups.len(),
            groups_updated: 0,
            accounts_added: payload.accounts.len(),
            accounts_updated: 0,
            secrets_added: payload.secrets.len(),
            secrets_updated: 0,
            profiles_removed: 0,
            groups_removed: 0,
            accounts_removed: 0,
            settings_updated: payload.settings.is_some(),
            tombstones_updated: false,
            message: t!(
                "sync_core.restored_counts",
                profiles = payload.profiles.len(),
                groups = payload.groups.len(),
                accounts = payload.accounts.len(),
                secrets = payload.secrets.len()
            ),
        })
    }

    /// Pull the latest remote payload and merge it into `local` (FR-R01..R03).
    ///
    /// Unlike [`Self::restore`], this applies the merge in place so the caller
    /// can persist the restored profiles, groups and secrets.
    pub async fn restore_into(&mut self, local: &mut SyncPayload) -> Result<RestoreReport> {
        match self.pull().await? {
            SyncResult::Pulled { payload } => {
                let merge = Self::merge_payloads(local, &payload);
                Ok(RestoreReport {
                    profiles_added: merge.profiles_added,
                    profiles_updated: merge.profiles_updated,
                    groups_added: merge.groups_added,
                    groups_updated: merge.groups_updated,
                    accounts_added: merge.accounts_added,
                    accounts_updated: merge.accounts_updated,
                    secrets_added: merge.secrets_added,
                    secrets_updated: merge.secrets_updated,
                    profiles_removed: merge.profiles_removed,
                    groups_removed: merge.groups_removed,
                    accounts_removed: merge.accounts_removed,
                    settings_updated: merge.settings_updated,
                    tombstones_updated: merge.tombstones_updated,
                    message: t!(
                        "sync_core.restore_summary",
                        profiles = merge.profiles_added,
                        profiles_updated = merge.profiles_updated,
                        groups = merge.groups_added,
                        groups_updated = merge.groups_updated,
                        accounts = merge.accounts_added,
                        accounts_updated = merge.accounts_updated,
                        secrets = merge.secrets_added,
                        secrets_updated = merge.secrets_updated
                    ),
                })
            }
            SyncResult::UpToDate => Ok(RestoreReport {
                message: t!("sync_core.no_remote_snapshot").to_string(),
                ..RestoreReport::default()
            }),
            _ => Ok(RestoreReport {
                message: t!("sync_core.unexpected_result").to_string(),
                ..RestoreReport::default()
            }),
        }
    }

    /// Merge a remote payload into local state idempotently (FR-R02).
    ///
    /// Entries are matched by stable UUID; existing entries are updated,
    /// new entries are appended. Tombstones from either side remove matching
    /// entries so deletions propagate instead of resurrecting deleted items.
    pub fn merge_payloads(local: &mut SyncPayload, remote: &SyncPayload) -> MergeReport {
        let mut report = MergeReport::default();

        // Union deletion tombstones from both sides, keeping the newest record
        // for each entity id.
        let tombstones_before = local.tombstones.clone();
        for remote_tombstone in &remote.tombstones {
            if let Some(existing) = local
                .tombstones
                .iter_mut()
                .find(|t| t.kind == remote_tombstone.kind && t.id == remote_tombstone.id)
            {
                if remote_tombstone.is_newer_than(existing) {
                    *existing = remote_tombstone.clone();
                }
            } else {
                local.tombstones.push(remote_tombstone.clone());
            }
        }
        report.tombstones_updated = local.tombstones != tombstones_before;

        let local_profile_ids: HashSet<uuid::Uuid> = local.profiles.iter().map(|p| p.id).collect();
        let local_group_ids: HashSet<uuid::Uuid> = local.groups.iter().map(|g| g.id).collect();
        let local_account_ids: HashSet<uuid::Uuid> = local.accounts.iter().map(|a| a.id).collect();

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

        // Merge profiles by id, keeping the most recently edited version.
        for remote_profile in &remote.profiles {
            match local
                .profiles
                .iter_mut()
                .find(|p| p.id == remote_profile.id)
            {
                Some(existing) => {
                    if !is_remote_newer(&existing.updated_at, &remote_profile.updated_at) {
                        continue;
                    }
                    *existing = remote_profile.clone();
                    report.profiles_updated += 1;
                }
                None => {
                    local.profiles.push(remote_profile.clone());
                    report.profiles_added += 1;
                }
            }
        }

        // Merge accounts by id.
        for remote_account in &remote.accounts {
            match local
                .accounts
                .iter_mut()
                .find(|a| a.id == remote_account.id)
            {
                Some(existing) => {
                    *existing = remote_account.clone();
                    report.accounts_updated += 1;
                }
                None => {
                    local.accounts.push(remote_account.clone());
                    report.accounts_added += 1;
                }
            }
        }

        // Merge secrets by id.
        for remote_secret in &remote.secrets {
            match local.secrets.iter_mut().find(|s| s.id == remote_secret.id) {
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

        // Merge settings: last local change wins. Equal timestamps fall back
        // to comparing contents so legacy snapshots (missing `updated_at`)
        // still restore their settings to a fresh device.
        match (&mut local.settings, &remote.settings) {
            (Some(local_settings), Some(remote_settings)) => {
                let remote_wins = remote_settings.updated_at > local_settings.updated_at
                    || (remote_settings.updated_at == local_settings.updated_at
                        && remote_settings != local_settings);
                if remote_wins {
                    *local_settings = remote_settings.clone();
                    report.settings_updated = true;
                }
            }
            (None, Some(remote_settings)) => {
                local.settings = Some(remote_settings.clone());
                report.settings_updated = true;
            }
            _ => {}
        }

        // Apply tombstones after merging so deletions win over pending edits.
        let deleted_profile_ids: HashSet<uuid::Uuid> = local
            .tombstones
            .iter()
            .filter(|t| t.kind == crate::models::TombstoneKind::Profile)
            .map(|t| t.id)
            .collect();
        local
            .profiles
            .retain(|profile| !deleted_profile_ids.contains(&profile.id));
        report.profiles_removed = local_profile_ids
            .iter()
            .filter(|id| deleted_profile_ids.contains(id))
            .count();

        let deleted_group_ids: HashSet<uuid::Uuid> = local
            .tombstones
            .iter()
            .filter(|t| t.kind == crate::models::TombstoneKind::Group)
            .map(|t| t.id)
            .collect();
        local
            .groups
            .retain(|group| !deleted_group_ids.contains(&group.id));
        report.groups_removed = local_group_ids
            .iter()
            .filter(|id| deleted_group_ids.contains(id))
            .count();
        for profile in &mut local.profiles {
            if let Some(group_id) = profile.group_id {
                if deleted_group_ids.contains(&group_id) {
                    profile.group_id = None;
                }
            }
        }

        let deleted_account_ids: HashSet<uuid::Uuid> = local
            .tombstones
            .iter()
            .filter(|t| t.kind == crate::models::TombstoneKind::Account)
            .map(|t| t.id)
            .collect();
        local
            .accounts
            .retain(|account| !deleted_account_ids.contains(&account.id));
        local
            .secrets
            .retain(|secret| !deleted_account_ids.contains(&secret.id));
        report.accounts_removed = local_account_ids
            .iter()
            .filter(|id| deleted_account_ids.contains(id))
            .count();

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
    pub accounts_added: usize,
    pub accounts_updated: usize,
    pub secrets_added: usize,
    pub secrets_updated: usize,
    pub profiles_removed: usize,
    pub groups_removed: usize,
    pub accounts_removed: usize,
    pub settings_updated: bool,
    pub tombstones_updated: bool,
    pub message: String,
}

/// Whether a remote profile's `updated_at` is at least as new as the local one.
///
/// Timestamps are RFC3339 strings; parsing them keeps cross-timezone offsets
/// comparable. Unparseable values fall back to string order.
fn is_remote_newer(local_updated_at: &str, remote_updated_at: &str) -> bool {
    match (
        chrono::DateTime::parse_from_rfc3339(local_updated_at),
        chrono::DateTime::parse_from_rfc3339(remote_updated_at),
    ) {
        (Ok(local), Ok(remote)) => remote >= local,
        _ => remote_updated_at >= local_updated_at,
    }
}

/// Report of a payload merge (FR-R02).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MergeReport {
    pub profiles_added: usize,
    pub profiles_updated: usize,
    pub groups_added: usize,
    pub groups_updated: usize,
    pub accounts_added: usize,
    pub accounts_updated: usize,
    pub secrets_added: usize,
    pub secrets_updated: usize,
    pub profiles_removed: usize,
    pub groups_removed: usize,
    pub accounts_removed: usize,
    pub settings_updated: bool,
    pub tombstones_updated: bool,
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

        // Try to pull with a different flow (wrong password) on the same dir.
        let backend2 = LocalDirBackend::new(dir.path().to_path_buf());
        let mut flow2 = SyncFlow::new(
            Box::new(backend2),
            "test-ns".to_string(),
            "wrong-password".to_string(),
        );
        assert!(flow2.pull().await.is_err());
    }

    #[tokio::test]
    async fn test_sync_flow_rekey() {
        let dir = TempDir::new().unwrap();
        let backend = LocalDirBackend::new(dir.path().to_path_buf());
        let mut flow = SyncFlow::new(
            Box::new(backend),
            "rekey-ns".to_string(),
            "old-password".to_string(),
        );
        flow.enable(&test_payload()).await.unwrap();

        let backend2 = LocalDirBackend::new(dir.path().to_path_buf());
        let mut new_flow = SyncFlow::new(
            Box::new(backend2),
            "rekey-ns".to_string(),
            "new-password".to_string(),
        );
        let mut local = SyncPayload::new();
        local.groups.push(Group::new("Local Group"));
        new_flow.rekey("old-password", &mut local).await.unwrap();

        assert!(flow.pull().await.is_err());

        let mut reopened = SyncFlow::new(
            Box::new(LocalDirBackend::new(dir.path().to_path_buf())),
            "rekey-ns".to_string(),
            "new-password".to_string(),
        );
        match reopened.pull().await.unwrap() {
            SyncResult::Pulled { payload } => {
                assert!(payload.groups.iter().any(|g| g.name == "Local Group"));
                assert!(payload.groups.iter().any(|g| g.name == "Test"));
            }
            other => panic!("Expected Pulled result, got {:?}", other),
        }

        // History snapshots from the old password are pruned.
        let all = new_flow.backend.list("rekey-ns").await.unwrap();
        let history_count = all
            .iter()
            .filter(|p| p.contains("/history/") && p.ends_with(".enc"))
            .count();
        assert_eq!(history_count, 1);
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
        let mut payload = test_payload();
        let result = flow.sync(&mut payload).await.unwrap();
        assert!(matches!(result, SyncResult::Pushed { .. }));
    }

    #[tokio::test]
    async fn test_sync_flow_sync_merges_remote_entries() {
        let dir = TempDir::new().unwrap();
        let backend = LocalDirBackend::new(dir.path().to_path_buf());
        let mut flow = SyncFlow::new(
            Box::new(backend),
            "merge-ns".to_string(),
            "password".to_string(),
        );

        let mut remote_payload = test_payload();
        remote_payload.groups.push(Group::new("Remote Only"));
        flow.enable(&remote_payload).await.unwrap();

        let mut local = SyncPayload::new();
        local.groups.push(Group::new("Local Only"));
        let result = flow.sync(&mut local).await.unwrap();
        match result {
            SyncResult::Merged { report, .. } => {
                assert_eq!(report.groups_added, 2);
                assert_eq!(report.groups_updated, 0);
            }
            other => panic!("Expected Merged result, got {:?}", other),
        }
        assert_eq!(local.groups.len(), 3);

        // Remote now contains merged state.
        match flow.pull().await.unwrap() {
            SyncResult::Pulled { payload } => {
                assert_eq!(payload.groups.len(), 3);
                assert!(payload.groups.iter().any(|g| g.name == "Local Only"));
            }
            other => panic!("Expected Pulled result, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn test_restore_into_applies_merge() {
        let dir = TempDir::new().unwrap();
        let backend = LocalDirBackend::new(dir.path().to_path_buf());
        let mut flow = SyncFlow::new(
            Box::new(backend),
            "restore-into-ns".to_string(),
            "password".to_string(),
        );

        let mut remote = test_payload();
        remote.groups.push(Group::new("Second"));
        flow.enable(&remote).await.unwrap();

        let mut local = SyncPayload::new();
        local.groups.push(Group::new("Local Group"));
        let report = flow.restore_into(&mut local).await.unwrap();
        assert_eq!(report.groups_added, 2);
        assert_eq!(local.groups.len(), 3);

        // Restoring again is idempotent.
        let report = flow.restore_into(&mut local).await.unwrap();
        assert_eq!(report.groups_added, 0);
        assert_eq!(report.groups_updated, 2);
        assert_eq!(local.groups.len(), 3);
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
        use rabby_core::profile::Profile;

        let mut local = SyncPayload::new();
        local.groups.push(Group::new("Local Group"));
        local
            .profiles
            .push(Profile::new_local("Local Profile".to_string()));

        let mut remote = SyncPayload::new();
        // Same group id as local? No — different ids, so it's added.
        remote.groups.push(Group::new("Remote Group"));
        remote
            .profiles
            .push(Profile::new_local("Remote Profile".to_string()));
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
    fn test_merge_payloads_keeps_profile_icon() {
        use rabby_core::profile::Profile;

        let mut local = SyncPayload::new();
        let mut local_profile = Profile::new_ssh("Box".to_string(), "example.com".to_string());
        let profile_id = local_profile.id;
        local_profile.icon = Some("linux".to_string());
        local.profiles.push(local_profile);

        let mut remote = SyncPayload::new();
        let mut remote_profile =
            Profile::new_ssh("Box renamed".to_string(), "example.com".to_string());
        remote_profile.id = profile_id;
        remote_profile.icon = Some("debian".to_string());
        remote.profiles.push(remote_profile);

        let report = SyncFlow::merge_payloads(&mut local, &remote);
        assert_eq!(report.profiles_updated, 1);
        assert_eq!(local.profiles.len(), 1);
        assert_eq!(local.profiles[0].name, "Box renamed");
        assert_eq!(local.profiles[0].icon.as_deref(), Some("debian"));
    }

    #[test]
    fn test_merge_payloads_keeps_newer_local_profile() {
        use rabby_core::profile::Profile;

        let mut local = SyncPayload::new();
        let mut local_profile = Profile::new_ssh("Box".to_string(), "example.com".to_string());
        local_profile.updated_at = "2026-12-21T10:00:00+00:00".to_string();
        local_profile.icon = Some("ubuntu".to_string());
        local_profile.group_id = Some(uuid::Uuid::new_v4());
        let profile_id = local_profile.id;
        local.profiles.push(local_profile);

        let mut remote = SyncPayload::new();
        let mut remote_profile = Profile::new_ssh("Box".to_string(), "example.com".to_string());
        remote_profile.id = profile_id;
        remote_profile.updated_at = "2026-12-21T09:00:00+00:00".to_string();
        remote.profiles.push(remote_profile);

        let report = SyncFlow::merge_payloads(&mut local, &remote);
        assert_eq!(report.profiles_updated, 0);
        assert_eq!(local.profiles[0].icon.as_deref(), Some("ubuntu"));
        assert!(local.profiles[0].group_id.is_some());
    }

    #[test]
    fn test_merge_payloads_accounts_idempotent() {
        use crate::models::Account;

        let mut local = SyncPayload::new();
        local
            .accounts
            .push(Account::new("Local".to_string(), "local".to_string()));

        let mut remote = SyncPayload::new();
        remote
            .accounts
            .push(Account::new("Remote".to_string(), "remote".to_string()));

        let report = SyncFlow::merge_payloads(&mut local, &remote);
        assert_eq!(report.accounts_added, 1);
        assert_eq!(report.accounts_updated, 0);
        assert_eq!(local.accounts.len(), 2);

        let report = SyncFlow::merge_payloads(&mut local, &remote);
        assert_eq!(report.accounts_added, 0);
        assert_eq!(report.accounts_updated, 1);
        assert_eq!(local.accounts.len(), 2);
    }

    #[test]
    fn test_merge_payloads_updates_existing() {
        use crate::models::Group;

        let mut local = SyncPayload::new();
        let group = Group::new("Old Name");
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
    #[test]
    fn test_merge_payloads_settings_last_write_wins() {
        let mut local = SyncPayload::new();
        let mut local_settings = rabby_settings::AppSettings::default();
        local_settings.terminal.line_height = 1.5;
        local_settings.updated_at = 10;
        local.settings = Some(local_settings);

        let mut remote = SyncPayload::new();
        let mut remote_settings = rabby_settings::AppSettings::default();
        remote_settings.terminal.line_height = 2.0;
        remote_settings.updated_at = 20;
        remote.settings = Some(remote_settings);

        let report = SyncFlow::merge_payloads(&mut local, &remote);
        assert!(report.settings_updated);
        assert_eq!(local.settings.as_ref().unwrap().terminal.line_height, 2.0);

        let mut older_remote = SyncPayload::new();
        let mut older_settings = rabby_settings::AppSettings::default();
        older_settings.terminal.line_height = 1.1;
        older_settings.updated_at = 30;
        older_remote.settings = Some(older_settings);
        let report = SyncFlow::merge_payloads(&mut local, &older_remote);
        assert!(report.settings_updated);
        assert_eq!(local.settings.as_ref().unwrap().terminal.line_height, 1.1);

        let mut stale_remote = SyncPayload::new();
        let mut stale_settings = rabby_settings::AppSettings::default();
        stale_settings.terminal.line_height = 1.0;
        stale_settings.updated_at = 5;
        stale_remote.settings = Some(stale_settings);
        let report = SyncFlow::merge_payloads(&mut local, &stale_remote);
        assert!(!report.settings_updated);
        assert_eq!(local.settings.as_ref().unwrap().terminal.line_height, 1.1);
    }

    #[test]
    fn test_merge_payloads_adopts_remote_settings_when_local_missing() {
        let mut local = SyncPayload::new();
        let mut remote = SyncPayload::new();
        let mut remote_settings = rabby_settings::AppSettings::default();
        remote_settings.appearance.theme = "light".to_string();
        remote.settings = Some(remote_settings);

        let report = SyncFlow::merge_payloads(&mut local, &remote);
        assert!(report.settings_updated);
        assert_eq!(local.settings.as_ref().unwrap().appearance.theme, "light");
    }

    #[test]
    fn test_merge_payloads_local_deletion_removes_remote_profile() {
        use crate::models::{Tombstone, TombstoneKind};
        use rabby_core::profile::Profile;

        let mut local = SyncPayload::new();
        let profile_id = uuid::Uuid::new_v4();
        local
            .tombstones
            .push(Tombstone::new(TombstoneKind::Profile, profile_id));

        let mut remote = SyncPayload::new();
        let mut remote_profile = Profile::new_ssh("Box".to_string(), "example.com".to_string());
        remote_profile.id = profile_id;
        remote.profiles.push(remote_profile);

        let report = SyncFlow::merge_payloads(&mut local, &remote);
        assert!(local.profiles.is_empty());
        assert_eq!(local.tombstones.len(), 1);
        assert_eq!(report.profiles_removed, 0);
    }

    #[test]
    fn test_merge_payloads_remote_tombstone_removes_local_profile() {
        use crate::models::{Tombstone, TombstoneKind};
        use rabby_core::profile::Profile;

        let mut local = SyncPayload::new();
        let profile = Profile::new_ssh("Box".to_string(), "example.com".to_string());
        let profile_id = profile.id;
        local.profiles.push(profile);

        let mut remote = SyncPayload::new();
        remote
            .tombstones
            .push(Tombstone::new(TombstoneKind::Profile, profile_id));

        let report = SyncFlow::merge_payloads(&mut local, &remote);
        assert!(local.profiles.is_empty());
        assert_eq!(report.profiles_removed, 1);
        assert!(report.tombstones_updated);
        assert_eq!(local.tombstones.len(), 1);
    }

    #[test]
    fn test_merge_payloads_account_tombstone_removes_account_and_secret() {
        use crate::models::{Account, SecretKind, SecretRecord, Tombstone, TombstoneKind};

        let mut local = SyncPayload::new();
        let account = Account::new("Ops".to_string(), "deploy".to_string());
        let account_id = account.id;
        local.accounts.push(account);
        local
            .secrets
            .push(SecretRecord::new(SecretKind::Password, vec![1, 2, 3]));

        let mut remote = SyncPayload::new();
        let mut tombstone = Tombstone::new(TombstoneKind::Account, account_id);
        tombstone.deleted_at = "2026-01-01T00:00:00+00:00".to_string();
        remote.tombstones.push(tombstone);
        // Ensure the secret id matches the account id for this test fixture.
        local.secrets[0].id = account_id;

        let report = SyncFlow::merge_payloads(&mut local, &remote);
        assert!(local.accounts.is_empty());
        assert!(local.secrets.is_empty());
        assert_eq!(report.accounts_removed, 1);
    }
}
