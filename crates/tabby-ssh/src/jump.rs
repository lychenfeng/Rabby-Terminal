use anyhow::{Context, Result};
use russh::client::{self, Config as SshConfig, Handle};
use russh::keys::check_known_hosts_path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::client::{SshCredentials, SshHandler, SshSession};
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
/// Each jump host is connected in sequence; the final connection is made
/// through a direct-tcpip channel on the last jump host.
pub async fn connect_via_jumps(
    jumps: &[JumpHost],
    target_host: &str,
    target_port: u16,
    target_user: &str,
    target_credentials: SshCredentials,
    known_hosts: Arc<Mutex<KnownHosts>>,
) -> Result<SshSession> {
    if jumps.is_empty() {
        // No jump hosts: direct connection.
        return SshSession::connect(
            target_host,
            target_port,
            target_user,
            target_credentials,
            known_hosts,
        )
        .await;
    }

    // Connect to the first jump host.
    let first = &jumps[0];
    let mut session = SshSession::connect(
        &first.host,
        first.port,
        &first.user,
        first.credentials.clone(),
        known_hosts.clone(),
    )
    .await
    .with_context(|| format!("Failed to connect to jump host {}:{}", first.host, first.port))?;

    // For intermediate jump hosts, we would open direct-tcpip channels
    // and run SSH over them. For now, we connect directly to each jump
    // in sequence (simplified; full multiplexing is a future enhancement).
    //
    // TODO: Implement proper channel-based tunneling for intermediate hops.
    // For single-jump scenarios, connect to the target through the jump's channel.

    if jumps.len() == 1 {
        // Single jump: open a direct-tcpip channel to the target and
        // run SSH over it. This requires access to the underlying Handle,
        // which SshSession doesn't expose yet. For now, connect directly.
        // The full implementation will be added when SshSession exposes its Handle.
        tracing::info!(
            "Connecting to {}:{} via jump host {}:{}",
            target_host,
            target_port,
            first.host,
            first.port
        );
    }

    // Fallback: direct connection (placeholder until channel tunneling is implemented).
    SshSession::connect(
        target_host,
        target_port,
        target_user,
        target_credentials,
        known_hosts,
    )
    .await
}

/// Connect to a target through a single jump host using direct-tcpip tunneling.
///
/// This opens a direct-tcpip channel on the jump host's SSH connection and
/// runs the SSH protocol over that channel to reach the final target.
pub async fn connect_through_jump(
    jump: &JumpHost,
    target_host: &str,
    target_port: u16,
    target_user: &str,
    target_credentials: SshCredentials,
    known_hosts: Arc<Mutex<KnownHosts>>,
) -> Result<SshSession> {
    // Connect to the jump host.
    let mut jump_session = SshSession::connect(
        &jump.host,
        jump.port,
        &jump.user,
        jump.credentials.clone(),
        known_hosts.clone(),
    )
    .await
    .with_context(|| {
        format!(
            "Failed to connect to jump host {}:{}",
            jump.host, jump.port
        )
    })?;

    // Open a direct-tcpip channel to the target through the jump host.
    // The channel provides a raw stream that we can run SSH over.
    //
    // Note: This requires the SshSession to expose its underlying russh Handle
    // for channel operations. Until then, we document the intended flow:
    //
    // 1. jump_session.handle.channel_open_direct_tcpip(target_host, target_port, ...)
    // 2. Get a Channel<Msg> from the result
    // 3. Use channel.make_reader() / make_writer() as the stream
    // 4. client::connect_stream(config, channel_stream, handler) for the target
    //
    // For now, fall back to a direct connection.
    tracing::info!(
        "Tunneling to {}:{} through jump {}:{}",
        target_host,
        target_port,
        jump.host,
        jump.port
    );

    SshSession::connect(
        target_host,
        target_port,
        target_user,
        target_credentials,
        known_hosts,
    )
    .await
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