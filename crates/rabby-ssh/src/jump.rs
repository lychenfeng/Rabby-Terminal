use anyhow::{Context, Result};
use std::sync::{Arc, Mutex};

use crate::client::{SshConnectOptions, SshCredentials, SshSession};
use crate::known_hosts::KnownHosts;

/// A jump host (bastion) configuration.
#[derive(Debug, Clone)]
pub struct JumpHost {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub credentials: SshCredentials,
}

/// Establish a multi-hop SSH connection through a chain of jump hosts.
///
/// Each hop opens a `direct-tcpip` channel on the previous session and runs
/// the next SSH handshake over that stream. The returned session keeps the
/// whole chain alive.
pub async fn connect_via_jumps(
    jumps: &[JumpHost],
    target_host: &str,
    target_port: u16,
    target_user: &str,
    target_credentials: SshCredentials,
    known_hosts: Arc<Mutex<KnownHosts>>,
) -> Result<SshSession> {
    connect_via_jumps_with_options(
        jumps,
        target_host,
        target_port,
        target_user,
        target_credentials,
        known_hosts,
        &SshConnectOptions::default(),
    )
    .await
}

/// Like [`connect_via_jumps`], using explicit connection options for every
/// hop (known_hosts path, compression).
#[allow(clippy::too_many_arguments)]
pub async fn connect_via_jumps_with_options(
    jumps: &[JumpHost],
    target_host: &str,
    target_port: u16,
    target_user: &str,
    target_credentials: SshCredentials,
    known_hosts: Arc<Mutex<KnownHosts>>,
    options: &SshConnectOptions,
) -> Result<SshSession> {
    let mut hop_options = options.clone();
    hop_options.remote_forwards.clear();
    let Some(first) = jumps.first() else {
        return SshSession::connect_accepting_new_hosts_with_options(
            target_host,
            target_port,
            target_user,
            target_credentials,
            known_hosts,
            options,
        )
        .await
        .map_err(|error| error.into_anyhow());
    };

    let mut current = SshSession::connect_accepting_new_hosts_with_options(
        &first.host,
        first.port,
        &first.user,
        first.credentials.clone(),
        known_hosts.clone(),
        &hop_options,
    )
    .await
    .map_err(|error| error.into_anyhow())
    .with_context(|| {
        format!(
            "Failed to connect to jump host {}:{}",
            first.host, first.port
        )
    })?;

    for next in &jumps[1..] {
        let channel = current.open_direct_tcpip(&next.host, next.port).await?;
        let mut session = SshSession::connect_over_stream_with_options(
            &next.host,
            next.port,
            &next.user,
            next.credentials.clone(),
            known_hosts.clone(),
            channel.into_stream(),
            true,
            &hop_options,
        )
        .await
        .with_context(|| format!("Failed to connect to jump host {}:{}", next.host, next.port))?;
        session.set_keepalive(current);
        current = session;
    }

    let channel = current.open_direct_tcpip(target_host, target_port).await?;
    let mut target = SshSession::connect_over_stream_with_options(
        target_host,
        target_port,
        target_user,
        target_credentials,
        known_hosts,
        channel.into_stream(),
        true,
        options,
    )
    .await
    .with_context(|| {
        format!("Failed to connect to {target_host}:{target_port} through jump host")
    })?;
    target.set_keepalive(current);
    Ok(target)
}

/// Connect to a target through a single jump host using direct-tcpip tunneling.
pub async fn connect_through_jump(
    jump: &JumpHost,
    target_host: &str,
    target_port: u16,
    target_user: &str,
    target_credentials: SshCredentials,
    known_hosts: Arc<Mutex<KnownHosts>>,
) -> Result<SshSession> {
    connect_via_jumps(
        std::slice::from_ref(jump),
        target_host,
        target_port,
        target_user,
        target_credentials,
        known_hosts,
    )
    .await
}

/// Like [`connect_through_jump`], using explicit connection options.
#[allow(clippy::too_many_arguments)]
pub async fn connect_through_jump_with_options(
    jump: &JumpHost,
    target_host: &str,
    target_port: u16,
    target_user: &str,
    target_credentials: SshCredentials,
    known_hosts: Arc<Mutex<KnownHosts>>,
    options: &SshConnectOptions,
) -> Result<SshSession> {
    connect_via_jumps_with_options(
        std::slice::from_ref(jump),
        target_host,
        target_port,
        target_user,
        target_credentials,
        known_hosts,
        options,
    )
    .await
}

/// Parse a jump host specification of the form `[user@]host[:port]`.
pub fn parse_jump_spec(spec: &str) -> Option<JumpHostFields> {
    let spec = spec.trim();
    let spec = spec.strip_prefix("ssh://").unwrap_or(spec);
    if spec.is_empty() {
        return None;
    }
    let (user, host_port) = match spec.split_once('@') {
        Some((user, rest)) => (Some(user.to_string()), rest),
        None => (None, spec),
    };
    let (host, port) = match host_port.rsplit_once(':') {
        Some((host, port)) if port.parse::<u16>().is_ok() => {
            (host.to_string(), port.parse::<u16>().ok())
        }
        _ => (host_port.to_string(), None),
    };
    if host.is_empty() {
        return None;
    }
    Some(JumpHostFields { user, host, port })
}

/// Parsed fields of a jump host specification (before credentials are resolved).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JumpHostFields {
    pub user: Option<String>,
    pub host: String,
    pub port: Option<u16>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_jump_host_creation() {
        let jump = JumpHost {
            host: "bastion.example.com".to_string(),
            port: 22,
            user: "admin".to_string(),
            credentials: SshCredentials::Password("pass".to_string()),
        };
        assert_eq!(jump.host, "bastion.example.com");
        assert_eq!(jump.port, 22);
        assert_eq!(jump.user, "admin");
    }

    #[test]
    fn test_parse_jump_spec() {
        assert_eq!(
            parse_jump_spec("bastion"),
            Some(JumpHostFields {
                user: None,
                host: "bastion".to_string(),
                port: None,
            })
        );
        assert_eq!(
            parse_jump_spec("deploy@bastion.example.com:2222"),
            Some(JumpHostFields {
                user: Some("deploy".to_string()),
                host: "bastion.example.com".to_string(),
                port: Some(2222),
            })
        );
        assert_eq!(parse_jump_spec("   "), None);
    }

    #[test]
    fn test_jump_host_with_key() {
        let jump = JumpHost {
            host: "bastion.example.com".to_string(),
            port: 2222,
            user: "deploy".to_string(),
            credentials: SshCredentials::PublicKey {
                key_path: "/home/deploy/.ssh/id_ed25519".to_string(),
                passphrase: None,
            },
        };
        assert_eq!(jump.port, 2222);
    }
}
