use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The kind of entity a [`Tombstone`] refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TombstoneKind {
    Profile,
    Group,
    Account,
}

/// A record of a locally deleted entity.
///
/// Tombstones travel with sync payloads so deletions propagate to other
/// devices instead of being resurrected from the remote snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tombstone {
    pub kind: TombstoneKind,
    pub id: Uuid,
    pub deleted_at: String,
}

impl Tombstone {
    pub fn new(kind: TombstoneKind, id: Uuid) -> Self {
        Self {
            kind,
            id,
            deleted_at: chrono::Utc::now().to_rfc3339(),
        }
    }

    pub fn matches(&self, kind: TombstoneKind, id: Uuid) -> bool {
        self.kind == kind && self.id == id
    }

    /// Whether this tombstone was recorded later than `other`.
    pub fn is_newer_than(&self, other: &Self) -> bool {
        match (
            chrono::DateTime::parse_from_rfc3339(&self.deleted_at),
            chrono::DateTime::parse_from_rfc3339(&other.deleted_at),
        ) {
            (Ok(this), Ok(other)) => this > other,
            _ => self.deleted_at > other.deleted_at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tombstone_creation_and_match() {
        let id = Uuid::new_v4();
        let tombstone = Tombstone::new(TombstoneKind::Profile, id);
        assert!(tombstone.matches(TombstoneKind::Profile, id));
        assert!(!tombstone.matches(TombstoneKind::Group, id));
    }

    #[test]
    fn test_tombstone_newer_comparison() {
        let id = Uuid::new_v4();
        let mut older = Tombstone::new(TombstoneKind::Profile, id);
        older.deleted_at = "2026-01-01T00:00:00+00:00".to_string();
        let mut newer = Tombstone::new(TombstoneKind::Profile, id);
        newer.deleted_at = "2026-01-02T00:00:00+00:00".to_string();
        assert!(newer.is_newer_than(&older));
        assert!(!older.is_newer_than(&newer));
    }
}
