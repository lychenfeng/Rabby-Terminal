use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Connection profile type
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum ProfileType {
    Local,
    Ssh,
    Serial,
    Telnet,
}

/// SSH connection options
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SshOptions {
    pub host: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub private_key_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jump_host: Option<String>,
    /// Saved account used for authentication; resolved at connect time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<Uuid>,
    /// Transient key passphrase resolved from a saved account. Never serialized.
    #[serde(skip)]
    pub private_key_passphrase: Option<String>,
}

/// Serial connection options
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SerialOptions {
    pub port: String,
    pub baud_rate: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_bits: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_bits: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parity: Option<String>,
}

/// Telnet connection options
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelnetOptions {
    pub host: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
}

/// Profile type-specific options
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ProfileOptions {
    Local {
        #[serde(skip_serializing_if = "Option::is_none")]
        command: Option<String>,
    },
    Ssh(SshOptions),
    Serial(SerialOptions),
    Telnet(TelnetOptions),
}

/// A connection profile
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Profile {
    pub id: Uuid,
    pub name: String,
    /// Built-in icon id selected for this profile; `None` falls back to the
    /// connection type icon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(flatten)]
    pub options: ProfileOptions,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_id: Option<Uuid>,
    pub sort_index: i32,
    pub created_at: String,
    pub updated_at: String,
}

impl Profile {
    pub fn new_local(name: String) -> Self {
        let now = chrono::Utc::now().to_rfc3339();
        Self {
            id: Uuid::new_v4(),
            name,
            icon: None,
            options: ProfileOptions::Local { command: None },
            group_id: None,
            sort_index: 0,
            created_at: now.clone(),
            updated_at: now,
        }
    }

    pub fn new_ssh(name: String, host: String) -> Self {
        let now = chrono::Utc::now().to_rfc3339();
        Self {
            id: Uuid::new_v4(),
            name,
            icon: None,
            options: ProfileOptions::Ssh(SshOptions {
                host,
                ..Default::default()
            }),
            group_id: None,
            sort_index: 0,
            created_at: now.clone(),
            updated_at: now,
        }
    }

    pub fn profile_type(&self) -> ProfileType {
        match &self.options {
            ProfileOptions::Local { .. } => ProfileType::Local,
            ProfileOptions::Ssh(_) => ProfileType::Ssh,
            ProfileOptions::Serial(_) => ProfileType::Serial,
            ProfileOptions::Telnet(_) => ProfileType::Telnet,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_profile_serialization() {
        let profile = Profile::new_local("Test Local".to_string());
        let json = serde_json::to_string(&profile).unwrap();
        let deserialized: Profile = serde_json::from_str(&json).unwrap();
        assert_eq!(profile.name, deserialized.name);
        assert_eq!(profile.profile_type(), ProfileType::Local);
    }

    #[test]
    fn test_ssh_account_link_serializes_without_passphrase() {
        let mut profile = Profile::new_ssh("Box".to_string(), "example.com".to_string());
        let account_id = Uuid::new_v4();
        if let ProfileOptions::Ssh(ref mut ssh) = profile.options {
            ssh.account_id = Some(account_id);
            ssh.private_key_passphrase = Some("transient-passphrase".to_string());
        }
        let json = serde_json::to_string(&profile).unwrap();
        assert!(json.contains(&account_id.to_string()));
        assert!(!json.contains("transient-passphrase"));
        let decoded: Profile = serde_json::from_str(&json).unwrap();
        let ProfileOptions::Ssh(ssh) = decoded.options else {
            panic!("expected ssh profile");
        };
        assert_eq!(ssh.account_id, Some(account_id));
        assert!(ssh.private_key_passphrase.is_none());
    }

    #[test]
    fn test_profile_icon_round_trips_and_defaults_when_absent() {
        let mut profile = Profile::new_ssh("Box".to_string(), "example.com".to_string());
        profile.icon = Some("ubuntu".to_string());
        let json = serde_json::to_string(&profile).unwrap();
        let decoded: Profile = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.icon.as_deref(), Some("ubuntu"));

        let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
        value.as_object_mut().unwrap().remove("icon");
        let legacy: Profile = serde_json::from_value(value).unwrap();
        assert!(legacy.icon.is_none());
    }

    #[test]
    fn test_ssh_profile() {
        let profile = Profile::new_ssh("Test SSH".to_string(), "example.com".to_string());
        assert_eq!(profile.profile_type(), ProfileType::Ssh);

        if let ProfileOptions::Ssh(ssh_opts) = &profile.options {
            assert_eq!(ssh_opts.host, "example.com");
        } else {
            panic!("Expected SSH options");
        }
    }
}
