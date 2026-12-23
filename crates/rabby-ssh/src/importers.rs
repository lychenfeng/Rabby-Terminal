use anyhow::{Context, Result};
use std::path::Path;

use rabby_core::profile::{Profile, ProfileOptions};

/// A parsed OpenSSH config host entry.
#[derive(Debug, Clone)]
pub struct OpenSSHHost {
    pub pattern: String,
    pub hostname: Option<String>,
    pub port: Option<u16>,
    pub user: Option<String>,
    pub identity_file: Option<String>,
    pub proxy_jump: Option<String>,
}

/// Parse an OpenSSH config file (~/.ssh/config) into host entries (FR-SSH14).
pub fn parse_openssh_config(path: &Path) -> Result<Vec<OpenSSHHost>> {
    let content = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read OpenSSH config: {:?}", path))?;
    Ok(parse_openssh_config_str(&content))
}

/// Parse OpenSSH config content from a string.
pub fn parse_openssh_config_str(content: &str) -> Vec<OpenSSHHost> {
    let mut hosts: Vec<OpenSSHHost> = Vec::new();
    let mut current: Option<OpenSSHHost> = None;

    for line in content.lines() {
        let line = line.trim();

        // Skip empty lines and comments.
        if line.is_empty() || line.starts_with('#') {
            continue;
        }

        let (key, value) = match split_key_value(line) {
            Some(kv) => kv,
            None => continue,
        };

        let key_lower = key.to_lowercase();

        match key_lower.as_str() {
            "host" => {
                // Start a new host block.
                if let Some(host) = current.take() {
                    hosts.push(host);
                }
                current = Some(OpenSSHHost {
                    pattern: value.clone(),
                    hostname: None,
                    port: None,
                    user: None,
                    identity_file: None,
                    proxy_jump: None,
                });
            }
            "hostname" => {
                if let Some(ref mut host) = current {
                    host.hostname = Some(value.clone());
                }
            }
            "port" => {
                if let Some(ref mut host) = current {
                    host.port = value.parse().ok();
                }
            }
            "user" => {
                if let Some(ref mut host) = current {
                    host.user = Some(value.clone());
                }
            }
            "identityfile" => {
                if let Some(ref mut host) = current {
                    host.identity_file = Some(value.clone());
                }
            }
            "proxyjump" => {
                if let Some(ref mut host) = current {
                    host.proxy_jump = Some(value.clone());
                }
            }
            _ => {}
        }
    }

    if let Some(host) = current {
        hosts.push(host);
    }

    hosts
}

/// Split a config line into key and value (handles "Key Value" and "Key=Value").
fn split_key_value(line: &str) -> Option<(String, String)> {
    // Try "Key=Value" first.
    if let Some(eq_pos) = line.find('=') {
        let key = line[..eq_pos].trim().to_string();
        let value = line[eq_pos + 1..].trim().to_string();
        if !key.is_empty() && !value.is_empty() {
            return Some((key, value));
        }
    }

    // Try "Key Value" (space or tab separated).
    let mut iter = line.split_whitespace();
    let key = iter.next()?.to_string();
    let value = iter.collect::<Vec<_>>().join(" ");
    if key.is_empty() || value.is_empty() {
        return None;
    }
    Some((key, value))
}

/// Convert OpenSSH host entries to Tabby profiles.
pub fn openssh_hosts_to_profiles(hosts: &[OpenSSHHost]) -> Vec<Profile> {
    hosts
        .iter()
        .filter(|h| h.pattern != "*") // Skip the wildcard default block.
        .map(|h| {
            let name = h.hostname.as_ref().unwrap_or(&h.pattern).clone();
            let mut profile = Profile::new_ssh(
                name,
                h.hostname.clone().unwrap_or_else(|| h.pattern.clone()),
            );
            if let ProfileOptions::Ssh(ref mut ssh_opts) = profile.options {
                if let Some(port) = h.port {
                    ssh_opts.port = Some(port);
                }
                if let Some(ref user) = h.user {
                    ssh_opts.user = Some(user.clone());
                }
                if let Some(ref key) = h.identity_file {
                    ssh_opts.private_key_path = Some(key.clone());
                }
                if let Some(ref jump) = h.proxy_jump {
                    let resolved = resolve_proxy_jump(hosts, jump);
                    if !resolved.is_empty() {
                        ssh_opts.jump_host = Some(resolved);
                    }
                }
            }
            profile
        })
        .collect()
}

/// Resolve a `ProxyJump` value into the `[user@]host[:port][,...]` form used
/// by profiles. Bare Host aliases are looked up in the parsed config; literal
/// `user@host:port` entries and comma-separated chains are preserved.
fn resolve_proxy_jump(hosts: &[OpenSSHHost], value: &str) -> String {
    value
        .split(',')
        .filter_map(|part| {
            let part = part.trim();
            if part.is_empty() || part.eq_ignore_ascii_case("none") {
                return None;
            }
            if part.contains('@') || part.contains(':') {
                return Some(part.to_string());
            }
            let alias = hosts
                .iter()
                .find(|host| host.pattern.split_whitespace().any(|name| name == part));
            match alias {
                Some(host) => {
                    let mut spec = String::new();
                    if let Some(user) = &host.user {
                        spec.push_str(user);
                        spec.push('@');
                    }
                    spec.push_str(host.hostname.as_deref().unwrap_or(&host.pattern));
                    if let Some(port) = host.port {
                        spec.push_str(&format!(":{port}"));
                    }
                    Some(spec)
                }
                None => Some(part.to_string()),
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_openssh_config_str() {
        let config = r#"
# Comment
Host example
    HostName example.com
    Port 2222
    User admin
    IdentityFile ~/.ssh/id_rsa

Host *
    ServerAliveInterval 60

Host dev
    HostName 192.168.1.100
    User deploy
"#;
        let hosts = parse_openssh_config_str(config);
        assert_eq!(hosts.len(), 3);

        let example = hosts.iter().find(|h| h.pattern == "example").unwrap();
        assert_eq!(example.hostname.as_deref(), Some("example.com"));
        assert_eq!(example.port, Some(2222));
        assert_eq!(example.user.as_deref(), Some("admin"));
        assert_eq!(example.identity_file.as_deref(), Some("~/.ssh/id_rsa"));

        let wildcard = hosts.iter().find(|h| h.pattern == "*").unwrap();
        assert!(wildcard.hostname.is_none());

        let dev = hosts.iter().find(|h| h.pattern == "dev").unwrap();
        assert_eq!(dev.hostname.as_deref(), Some("192.168.1.100"));
        assert_eq!(dev.user.as_deref(), Some("deploy"));
    }

    #[test]
    fn test_split_key_value_space() {
        let (key, value) = split_key_value("HostName example.com").unwrap();
        assert_eq!(key, "HostName");
        assert_eq!(value, "example.com");
    }

    #[test]
    fn test_split_key_value_equals() {
        let (key, value) = split_key_value("HostName=example.com").unwrap();
        assert_eq!(key, "HostName");
        assert_eq!(value, "example.com");
    }

    #[test]
    fn test_split_key_value_multivalued() {
        let (key, value) = split_key_value("LocalForward 8080 localhost:80").unwrap();
        assert_eq!(key, "LocalForward");
        assert_eq!(value, "8080 localhost:80");
    }

    #[test]
    fn test_openssh_hosts_to_profiles() {
        let config = r#"
Host myserver
    HostName myserver.example.com
    Port 22
    User root
"#;
        let hosts = parse_openssh_config_str(config);
        let profiles = openssh_hosts_to_profiles(&hosts);
        assert_eq!(profiles.len(), 1);

        let profile = &profiles[0];
        assert_eq!(profile.name, "myserver.example.com");
        if let ProfileOptions::Ssh(ssh_opts) = &profile.options {
            assert_eq!(ssh_opts.host, "myserver.example.com");
            assert_eq!(ssh_opts.port, Some(22));
            assert_eq!(ssh_opts.user.as_deref(), Some("root"));
        } else {
            panic!("Expected SSH options");
        }
    }

    #[test]
    fn test_wildcard_skipped() {
        let config = r#"
Host *
    ServerAliveInterval 60
"#;
        let hosts = parse_openssh_config_str(config);
        let profiles = openssh_hosts_to_profiles(&hosts);
        assert_eq!(profiles.len(), 0);
    }

    #[test]
    fn test_parse_empty_config() {
        let hosts = parse_openssh_config_str("");
        assert!(hosts.is_empty());
    }

    #[test]
    fn test_parse_config_with_proxy_jump() {
        let config = r#"
Host internal
    HostName 10.0.0.5
    User admin
    ProxyJump bastion
"#;
        let hosts = parse_openssh_config_str(config);
        let internal = hosts.iter().find(|h| h.pattern == "internal").unwrap();
        assert_eq!(internal.proxy_jump.as_deref(), Some("bastion"));
    }

    #[test]
    fn test_proxy_jump_alias_is_resolved_to_profile_jump_host() {
        let config = r#"
Host bastion
    HostName bastion.example.com
    User ops
    Port 2222

Host internal
    HostName 10.0.0.5
    ProxyJump bastion
"#;
        let hosts = parse_openssh_config_str(config);
        let profiles = openssh_hosts_to_profiles(&hosts);
        let internal = profiles
            .iter()
            .find(|p| p.name == "10.0.0.5")
            .expect("internal profile");
        let ProfileOptions::Ssh(ssh) = &internal.options else {
            panic!("expected SSH profile");
        };
        assert_eq!(
            ssh.jump_host.as_deref(),
            Some("ops@bastion.example.com:2222")
        );
    }

    #[test]
    fn test_proxy_jump_literal_and_chain_are_preserved() {
        let config = r#"
Host a
    HostName a.example.com
    User alice

Host chain
    HostName target.example.com
    ProxyJump a, bob@b.example.com:2200
"#;
        let hosts = parse_openssh_config_str(config);
        let profiles = openssh_hosts_to_profiles(&hosts);
        let chain = profiles
            .iter()
            .find(|p| p.name == "target.example.com")
            .expect("chain profile");
        let ProfileOptions::Ssh(ssh) = &chain.options else {
            panic!("expected SSH profile");
        };
        assert_eq!(
            ssh.jump_host.as_deref(),
            Some("alice@a.example.com,bob@b.example.com:2200")
        );
    }
}
