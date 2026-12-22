//! The object layout for sync packages (FR-O01..O03).
//!
//! Layout:
//! - `<prefix>/<namespace>/latest.enc` — most recent snapshot
//! - `<prefix>/<namespace>/manifest.json` — manifest for latest
//! - `<prefix>/<namespace>/history/<timestamp>-<device>.enc` — historical snapshots
//! - `<prefix>/<namespace>/history/<timestamp>-<device>.manifest.json`

use chrono::Utc;

/// The number of historical snapshots to retain (FR-O02).
pub const DEFAULT_HISTORY_LIMIT: usize = 10;

/// Generate the path for the latest snapshot.
pub fn latest_path(namespace: &str) -> String {
    format!("{}/latest.enc", namespace)
}

/// Generate the path for the latest manifest.
pub fn latest_manifest_path(namespace: &str) -> String {
    format!("{}/manifest.json", namespace)
}

/// Generate the path for a historical snapshot.
pub fn history_path(namespace: &str, timestamp: &str, device_id: &str) -> String {
    format!("{}/history/{}-{}.enc", namespace, timestamp, device_id)
}

/// Generate the path for a historical manifest.
pub fn history_manifest_path(namespace: &str, timestamp: &str, device_id: &str) -> String {
    format!(
        "{}/history/{}-{}.manifest.json",
        namespace, timestamp, device_id
    )
}

/// Generate a timestamp string for use in history paths.
pub fn timestamp_now() -> String {
    Utc::now().format("%Y%m%dT%H%M%SZ").to_string()
}

/// Determine which history files to prune, keeping at most `limit` most recent.
///
/// Returns the paths to delete (oldest first).
pub fn prune_history(existing: &[String], namespace: &str, limit: usize) -> Vec<String> {
    let mut history: Vec<String> = existing
        .iter()
        .filter(|p| p.starts_with(&format!("{}/history/", namespace)) && p.ends_with(".enc"))
        .cloned()
        .collect();

    if history.len() <= limit {
        return Vec::new();
    }

    // Sort by timestamp (embedded in filename) ascending.
    history.sort();
    let to_remove = history.len() - limit;
    history.drain(..to_remove).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_latest_path() {
        assert_eq!(latest_path("tabby/ns1"), "tabby/ns1/latest.enc");
    }

    #[test]
    fn test_latest_manifest_path() {
        assert_eq!(latest_manifest_path("tabby/ns1"), "tabby/ns1/manifest.json");
    }

    #[test]
    fn test_history_path() {
        assert_eq!(
            history_path("tabby/ns1", "20261220T120000Z", "device-1"),
            "tabby/ns1/history/20261220T120000Z-device-1.enc"
        );
    }

    #[test]
    fn test_history_manifest_path() {
        assert_eq!(
            history_manifest_path("tabby/ns1", "20261220T120000Z", "device-1"),
            "tabby/ns1/history/20261220T120000Z-device-1.manifest.json"
        );
    }

    #[test]
    fn test_timestamp_now_format() {
        let ts = timestamp_now();
        assert_eq!(ts.len(), 16); // YYYYMMDDTHHMMSSZ
        assert!(ts.ends_with('Z'));
    }

    #[test]
    fn test_prune_history_under_limit() {
        let existing = vec![
            "ns/history/20260101T000000Z-dev1.enc".to_string(),
            "ns/history/20260102T000000Z-dev1.enc".to_string(),
        ];
        let to_remove = prune_history(&existing, "ns", 10);
        assert!(to_remove.is_empty());
    }

    #[test]
    fn test_prune_history_over_limit() {
        let existing = vec![
            "ns/history/20260101T000000Z-dev1.enc".to_string(),
            "ns/history/20260102T000000Z-dev1.enc".to_string(),
            "ns/history/20260103T000000Z-dev1.enc".to_string(),
            "ns/history/20260104T000000Z-dev1.enc".to_string(),
        ];
        let to_remove = prune_history(&existing, "ns", 2);
        assert_eq!(to_remove.len(), 2);
        // Oldest should be removed first.
        assert_eq!(to_remove[0], "ns/history/20260101T000000Z-dev1.enc");
        assert_eq!(to_remove[1], "ns/history/20260102T000000Z-dev1.enc");
    }

    #[test]
    fn test_prune_history_ignores_non_history() {
        let existing = vec![
            "ns/latest.enc".to_string(),
            "ns/manifest.json".to_string(),
            "ns/history/20260101T000000Z-dev1.enc".to_string(),
        ];
        let to_remove = prune_history(&existing, "ns", 10);
        assert!(to_remove.is_empty());
    }

    #[test]
    fn test_default_history_limit() {
        assert_eq!(DEFAULT_HISTORY_LIMIT, 10);
    }
}
