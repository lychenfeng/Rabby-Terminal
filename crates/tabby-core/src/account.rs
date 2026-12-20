use crate::t;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// How an account authenticates to SSH servers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AccountAuthType {
    /// Username + password.
    #[default]
    Password,
    /// Username + private key file (with optional key passphrase).
    PrivateKey,
}

impl AccountAuthType {
    pub fn label(&self) -> &'static str {
        match self {
            AccountAuthType::Password => t!("core.account.auth_password"),
            AccountAuthType::PrivateKey => t!("core.account.auth_private_key"),
        }
    }

    pub fn next(&self) -> Self {
        match self {
            AccountAuthType::Password => AccountAuthType::PrivateKey,
            AccountAuthType::PrivateKey => AccountAuthType::Password,
        }
    }
}

/// A saved account that SSH connections can reference.
///
/// Only non-secret metadata is serialized into configuration or the sync
/// payload. The password / private key passphrase is stored in the OS keychain
/// keyed by `id` (FR-E05, FR-D02) and travels only inside the locally encrypted
/// sync package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub id: Uuid,
    pub name: String,
    pub username: String,
    #[serde(default)]
    pub auth_type: AccountAuthType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub private_key_path: Option<String>,
}

impl Account {
    pub fn new(name: String, username: String) -> Self {
        Self {
            id: Uuid::new_v4(),
            name,
            username,
            auth_type: AccountAuthType::Password,
            private_key_path: None,
        }
    }

    pub fn with_auth_type(mut self, auth_type: AccountAuthType) -> Self {
        self.auth_type = auth_type;
        self
    }

    pub fn with_private_key_path(mut self, path: Option<String>) -> Self {
        self.private_key_path = path;
        self
    }

    /// Short summary shown in account lists.
    pub fn summary(&self) -> String {
        match self.auth_type {
            AccountAuthType::Password => {
                t!("core.account.summary_password", username = self.username)
            }
            AccountAuthType::PrivateKey => match &self.private_key_path {
                Some(path) if !path.is_empty() => {
                    t!(
                        "core.account.summary_private_key",
                        username = self.username,
                        path = path
                    )
                }
                _ => t!(
                    "core.account.summary_private_key_only",
                    username = self.username
                ),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_account_creation() {
        let account = Account::new("Ops".to_string(), "deploy".to_string());
        assert_eq!(account.name, "Ops");
        assert_eq!(account.username, "deploy");
        assert_eq!(account.auth_type, AccountAuthType::Password);
        assert!(account.private_key_path.is_none());
    }

    #[test]
    fn test_account_serde_roundtrip() {
        let account = Account::new("Admin".to_string(), "root".to_string())
            .with_auth_type(AccountAuthType::PrivateKey)
            .with_private_key_path(Some("~/.ssh/id_ed25519".to_string()));
        let json = serde_json::to_string(&account).unwrap();
        let decoded: Account = serde_json::from_str(&json).unwrap();
        assert_eq!(account, decoded);
    }

    #[test]
    fn test_account_serde_defaults_auth_type() {
        let id = Uuid::new_v4();
        let json = format!(r#"{{"id":"{}","name":"A","username":"u"}}"#, id);
        let decoded: Account = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.auth_type, AccountAuthType::Password);
        assert!(decoded.private_key_path.is_none());
    }

    #[test]
    fn test_account_summary() {
        let password = Account::new("P".to_string(), "alice".to_string());
        assert!(password.summary().contains("alice"));
        let key = password
            .clone()
            .with_auth_type(AccountAuthType::PrivateKey)
            .with_private_key_path(Some("~/.ssh/id_rsa".to_string()));
        assert!(key.summary().contains("~/.ssh/id_rsa"));
    }

    #[test]
    fn test_auth_type_toggle() {
        assert_eq!(
            AccountAuthType::Password.next(),
            AccountAuthType::PrivateKey
        );
        assert_eq!(
            AccountAuthType::PrivateKey.next(),
            AccountAuthType::Password
        );
    }
}
