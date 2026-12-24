use anyhow::{Context, Result};
use russh::client::Handle;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::client::SshHandler;

/// Port forwarding direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ForwardDirection {
    /// Local forward: listen locally, forward to remote target.
    Local,
    /// Remote forward: listen on remote, forward to local target.
    Remote,
    /// Dynamic (SOCKS) forward.
    Dynamic,
}

/// A port forwarding configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortForward {
    pub direction: ForwardDirection,
    pub bind_host: String,
    pub bind_port: u16,
    pub target_host: String,
    pub target_port: u16,
}

impl PortForward {
    pub fn local(bind_port: u16, target_host: &str, target_port: u16) -> Self {
        Self {
            direction: ForwardDirection::Local,
            bind_host: "127.0.0.1".to_string(),
            bind_port,
            target_host: target_host.to_string(),
            target_port,
        }
    }

    pub fn remote(bind_port: u16, target_host: &str, target_port: u16) -> Self {
        Self {
            direction: ForwardDirection::Remote,
            bind_host: "127.0.0.1".to_string(),
            bind_port,
            target_host: target_host.to_string(),
            target_port,
        }
    }

    pub fn dynamic(bind_port: u16) -> Self {
        Self {
            direction: ForwardDirection::Dynamic,
            bind_host: "127.0.0.1".to_string(),
            bind_port,
            target_host: String::new(),
            target_port: 0,
        }
    }
}

/// A running port forward session.
pub struct ForwardSession {
    handles: Vec<tokio::task::JoinHandle<()>>,
}

impl ForwardSession {
    /// Start a local port forward: listen on bind_port, forward connections to target via SSH.
    pub async fn start_local(
        handle: Arc<Handle<SshHandler>>,
        forward: PortForward,
    ) -> Result<Self> {
        let listener = TcpListener::bind((forward.bind_host.as_str(), forward.bind_port))
            .await
            .with_context(|| {
                format!(
                    "Failed to bind local port {}:{}",
                    forward.bind_host, forward.bind_port
                )
            })?;

        let mut handles = Vec::new();
        let target_host = forward.target_host.clone();
        let target_port = forward.target_port;

        let handle_clone = handle.clone();
        handles.push(tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((stream, _addr)) => {
                        let handle = handle_clone.clone();
                        let th = target_host.clone();
                        let tp = target_port;
                        tokio::spawn(async move {
                            if let Err(e) = forward_connection(handle, stream, &th, tp).await {
                                tracing::debug!("Forward connection error: {}", e);
                            }
                        });
                    }
                    Err(e) => {
                        tracing::error!("Accept error: {}", e);
                        break;
                    }
                }
            }
        }));

        tracing::info!(
            "Local forward {}:{} -> {}:{}",
            forward.bind_host,
            forward.bind_port,
            forward.target_host,
            forward.target_port
        );

        Ok(Self { handles })
    }

    /// Start a dynamic SOCKS5 forward: listen locally and tunnel each
    /// CONNECT request through the SSH connection.
    pub async fn start_dynamic(
        handle: Arc<Handle<SshHandler>>,
        forward: PortForward,
    ) -> Result<Self> {
        let listener = TcpListener::bind((forward.bind_host.as_str(), forward.bind_port))
            .await
            .with_context(|| {
                format!(
                    "Failed to bind local port {}:{}",
                    forward.bind_host, forward.bind_port
                )
            })?;
        let handle_clone = handle.clone();
        let handles = vec![tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((stream, _addr)) => {
                        let handle = handle_clone.clone();
                        tokio::spawn(async move {
                            if let Err(error) = socks5_connection(handle, stream).await {
                                tracing::debug!("SOCKS5 forward error: {error:#}");
                            }
                        });
                    }
                    Err(error) => {
                        tracing::error!("SOCKS5 accept error: {error}");
                        break;
                    }
                }
            }
        })];
        tracing::info!(
            "Dynamic SOCKS5 forward on {}:{}",
            forward.bind_host,
            forward.bind_port
        );
        Ok(Self { handles })
    }

    /// Stop all forwarding tasks.
    pub fn stop(&mut self) {
        for handle in self.handles.drain(..) {
            handle.abort();
        }
    }
}

impl Drop for ForwardSession {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Forward a single connection through an SSH channel to the target.
async fn forward_connection(
    handle: Arc<Handle<SshHandler>>,
    mut local_stream: TcpStream,
    target_host: &str,
    target_port: u16,
) -> Result<()> {
    // Open a direct-tcpip channel through SSH.
    let channel = handle
        .channel_open_direct_tcpip(target_host, target_port as u32, "127.0.0.1", 0)
        .await
        .context("Failed to open direct-tcpip channel")?;

    // Convert the channel into a bidirectional stream and copy both ways.
    let mut channel_stream = channel.into_stream();
    tokio::io::copy_bidirectional(&mut local_stream, &mut channel_stream)
        .await
        .context("Failed to forward connection")?;

    Ok(())
}

async fn socks5_connection(handle: Arc<Handle<SshHandler>>, mut stream: TcpStream) -> Result<()> {
    let mut greeting = [0u8; 2];
    stream
        .read_exact(&mut greeting)
        .await
        .context("SOCKS5: failed to read greeting")?;
    if greeting[0] != 5 {
        anyhow::bail!("SOCKS5: unsupported version {}", greeting[0]);
    }
    let mut methods = vec![0u8; greeting[1] as usize];
    stream
        .read_exact(&mut methods)
        .await
        .context("SOCKS5: failed to read methods")?;
    if !methods.contains(&0x00) {
        let _ = stream.write_all(&[5, 0xff]).await;
        anyhow::bail!("SOCKS5: client does not offer no-auth method");
    }
    stream
        .write_all(&[5, 0x00])
        .await
        .context("SOCKS5: failed to send method reply")?;

    let mut request = [0u8; 4];
    stream
        .read_exact(&mut request)
        .await
        .context("SOCKS5: failed to read request")?;
    if request[0] != 5 {
        anyhow::bail!("SOCKS5: unsupported request version {}", request[0]);
    }
    if request[1] != 1 {
        let _ = stream.write_all(&[5, 0x07, 0, 1, 0, 0, 0, 0, 0, 0]).await;
        anyhow::bail!("SOCKS5: only CONNECT is supported");
    }
    let target_host = match request[3] {
        1 => {
            let mut addr = [0u8; 4];
            stream.read_exact(&mut addr).await?;
            std::net::Ipv4Addr::from(addr).to_string()
        }
        3 => {
            let mut length = [0u8; 1];
            stream.read_exact(&mut length).await?;
            let mut domain = vec![0u8; length[0] as usize];
            stream.read_exact(&mut domain).await?;
            String::from_utf8(domain).context("SOCKS5: invalid domain name")?
        }
        4 => {
            let mut addr = [0u8; 16];
            stream.read_exact(&mut addr).await?;
            std::net::Ipv6Addr::from(addr).to_string()
        }
        other => {
            let _ = stream.write_all(&[5, 0x08, 0, 1, 0, 0, 0, 0, 0, 0]).await;
            anyhow::bail!("SOCKS5: unsupported address type {other}");
        }
    };
    let mut port = [0u8; 2];
    stream.read_exact(&mut port).await?;
    let target_port = u16::from_be_bytes(port);

    let channel = match handle
        .channel_open_direct_tcpip(target_host.clone(), target_port as u32, "127.0.0.1", 0)
        .await
    {
        Ok(channel) => channel,
        Err(error) => {
            let _ = stream.write_all(&[5, 0x01, 0, 1, 0, 0, 0, 0, 0, 0]).await;
            return Err(error).context("SOCKS5: failed to open direct-tcpip channel");
        }
    };
    stream
        .write_all(&[5, 0x00, 0, 1, 0, 0, 0, 0, 0, 0])
        .await
        .context("SOCKS5: failed to send connect reply")?;
    let mut channel_stream = channel.into_stream();
    tokio::io::copy_bidirectional(&mut stream, &mut channel_stream)
        .await
        .context("SOCKS5: forwarding failed")?;
    Ok(())
}

/// Parse a forward specification string like "8080:localhost:80" or "L 8080:localhost:80".
pub fn parse_forward_spec(spec: &str) -> Result<PortForward> {
    let spec = spec.trim();

    if let Some(rest) = spec.strip_prefix("D ").or_else(|| spec.strip_prefix("d ")) {
        let port: u16 = rest
            .trim()
            .parse()
            .with_context(|| format!("Invalid SOCKS port: {rest}"))?;
        if port == 0 {
            anyhow::bail!("SOCKS port must be non-zero");
        }
        return Ok(PortForward::dynamic(port));
    }
    if let Some(rest) = spec.strip_prefix("R ").or_else(|| spec.strip_prefix("r ")) {
        return parse_triple_forward(rest.trim(), true);
    }
    // Strip leading direction indicator if present.
    let spec = spec.strip_prefix("L ").unwrap_or(spec);

    parse_triple_forward(spec, false)
}

fn parse_triple_forward(spec: &str, remote: bool) -> Result<PortForward> {
    // Parse bind_port:target_host:target_port
    let parts: Vec<&str> = spec.split(':').collect();
    if parts.len() != 3 {
        anyhow::bail!(
            "Invalid forward spec '{}': expected bind_port:target_host:target_port",
            spec
        );
    }

    let bind_port: u16 = parts[0]
        .parse()
        .with_context(|| format!("Invalid bind port: {}", parts[0]))?;
    if bind_port == 0 {
        anyhow::bail!("Bind port must be non-zero");
    }
    let target_host = parts[1].to_string();
    let target_port: u16 = parts[2]
        .parse()
        .with_context(|| format!("Invalid target port: {}", parts[2]))?;

    Ok(if remote {
        PortForward::remote(bind_port, &target_host, target_port)
    } else {
        PortForward::local(bind_port, &target_host, target_port)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_port_forward_local() {
        let fw = PortForward::local(8080, "localhost", 80);
        assert_eq!(fw.direction, ForwardDirection::Local);
        assert_eq!(fw.bind_port, 8080);
        assert_eq!(fw.target_host, "localhost");
        assert_eq!(fw.target_port, 80);
    }

    #[test]
    fn test_port_forward_remote() {
        let fw = PortForward::remote(9090, "127.0.0.1", 3000);
        assert_eq!(fw.direction, ForwardDirection::Remote);
        assert_eq!(fw.bind_port, 9090);
    }

    #[test]
    fn test_port_forward_dynamic() {
        let fw = PortForward::dynamic(1080);
        assert_eq!(fw.direction, ForwardDirection::Dynamic);
        assert_eq!(fw.bind_port, 1080);
    }

    #[test]
    fn test_parse_forward_spec() {
        let fw = parse_forward_spec("8080:localhost:80").unwrap();
        assert_eq!(fw.bind_port, 8080);
        assert_eq!(fw.target_host, "localhost");
        assert_eq!(fw.target_port, 80);
    }

    #[test]
    fn test_parse_forward_spec_with_prefix() {
        let fw = parse_forward_spec("L 8080:example.com:443").unwrap();
        assert_eq!(fw.bind_port, 8080);
        assert_eq!(fw.target_host, "example.com");
        assert_eq!(fw.target_port, 443);
    }

    #[test]
    fn test_parse_forward_spec_invalid() {
        assert!(parse_forward_spec("invalid").is_err());
        assert!(parse_forward_spec("8080:localhost").is_err());
        assert!(parse_forward_spec("abc:localhost:80").is_err());
        let remote = parse_forward_spec("R 9090:127.0.0.1:3000").unwrap();
        assert_eq!(remote.direction, ForwardDirection::Remote);
        assert_eq!(remote.bind_port, 9090);
        assert_eq!(remote.target_host, "127.0.0.1");
        assert_eq!(remote.target_port, 3000);
        let dynamic = parse_forward_spec("D 1080").unwrap();
        assert_eq!(dynamic.direction, ForwardDirection::Dynamic);
        assert_eq!(dynamic.bind_port, 1080);
        assert!(parse_forward_spec("D 0").is_err());
    }

    #[test]
    fn test_port_forward_serde() {
        let fw = PortForward::local(8080, "localhost", 80);
        let json = serde_json::to_string(&fw).unwrap();
        let deserialized: PortForward = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized.bind_port, 8080);
        assert_eq!(deserialized.target_host, "localhost");
    }
}
