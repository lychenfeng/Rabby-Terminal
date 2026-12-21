use anyhow::{bail, Context, Result};
use russh::client::{self, Config as SshConfig, Handle, Handler};
use russh::keys::known_hosts::learn_known_hosts_path;
use russh::keys::{self, check_known_hosts_path, PrivateKey, PublicKey};
use russh::ChannelMsg;
use std::io::Cursor;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};

use crate::known_hosts::KnownHosts;
use crate::sftp::SftpClient;

/// SSH connection handler implementing russh's client::Handler.
pub struct SshHandler {
    known_hosts: Arc<Mutex<KnownHosts>>,
    host: String,
    port: u16,
    accept_keys: bool,
    accept_new_hosts: bool,
}

impl SshHandler {
    pub fn new(known_hosts: Arc<Mutex<KnownHosts>>, host: String, port: u16) -> Self {
        Self {
            known_hosts,
            host,
            port,
            accept_keys: false,
            accept_new_hosts: false,
        }
    }

    pub fn with_accept_keys(mut self, accept: bool) -> Self {
        self.accept_keys = accept;
        self
    }

    /// Trust a host whose key is not yet recorded in known_hosts and remember
    /// its key in the known_hosts file (like OpenSSH `StrictHostKeyChecking=accept-new`).
    pub fn with_accept_new_hosts(mut self, accept: bool) -> Self {
        self.accept_new_hosts = accept;
        self
    }
}

#[async_trait::async_trait]
impl Handler for SshHandler {
    type Error = anyhow::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKey,
    ) -> Result<bool, Self::Error> {
        if self.accept_keys {
            return Ok(true);
        }

        // Check against known_hosts file.
        let known_hosts_path = std::env::var("HOME")
            .map(|h| std::path::PathBuf::from(h).join(".ssh").join("known_hosts"))
            .unwrap_or_else(|_| std::path::PathBuf::from(".ssh/known_hosts"));

        match check_known_hosts_path(&self.host, self.port, server_public_key, &known_hosts_path) {
            Ok(true) => Ok(true),
            Ok(false) => {
                // No matching entry for this host (unknown host).
                if self.accept_new_hosts {
                    match learn_known_hosts_path(
                        &self.host,
                        self.port,
                        server_public_key,
                        &known_hosts_path,
                    ) {
                        Ok(()) => {
                            tracing::info!(
                                "Trusted new host key for {}:{} and recorded it in known_hosts",
                                self.host,
                                self.port
                            );
                            Ok(true)
                        }
                        Err(error) => {
                            tracing::warn!(
                                "Host {}:{} is not in known_hosts and could not be recorded: {}",
                                self.host,
                                self.port,
                                error
                            );
                            Ok(false)
                        }
                    }
                } else {
                    tracing::warn!("Host {}:{} not found in known_hosts", self.host, self.port);
                    Ok(false)
                }
            }
            Err(error) => {
                // A matching host entry exists but the key differs (or the
                // file could not be parsed). Never trust a changed key.
                tracing::warn!(
                    "Host key verification failed for {}:{}: {}",
                    self.host,
                    self.port,
                    error
                );
                Ok(false)
            }
        }
    }
}

/// SSH connection credentials.
#[derive(Debug, Clone)]
pub enum SshCredentials {
    Password(String),
    PublicKey {
        key_path: String,
        passphrase: Option<String>,
    },
    KeyboardInteractive,
}

/// An active SSH session wrapping a russh Handle.
pub struct SshSession {
    handle: Handle<SshHandler>,
    /// Upstream sessions that this session is tunneled through (jump hosts).
    /// Kept alive for the lifetime of this session.
    keepalive: Option<Box<SshSession>>,
}

impl SshSession {
    /// Connect to an SSH server with the given credentials.
    pub async fn connect(
        host: &str,
        port: u16,
        user: &str,
        credentials: SshCredentials,
        known_hosts: Arc<Mutex<KnownHosts>>,
    ) -> Result<Self> {
        Self::connect_with_options(host, port, user, credentials, known_hosts, false).await
    }

    /// Connect to an SSH server, trusting and recording hosts that are not
    /// present in known_hosts yet. Hosts whose recorded key has changed are
    /// still rejected.
    pub async fn connect_accepting_new_hosts(
        host: &str,
        port: u16,
        user: &str,
        credentials: SshCredentials,
        known_hosts: Arc<Mutex<KnownHosts>>,
    ) -> Result<Self> {
        Self::connect_with_options(host, port, user, credentials, known_hosts, true).await
    }

    async fn connect_with_options(
        host: &str,
        port: u16,
        user: &str,
        credentials: SshCredentials,
        known_hosts: Arc<Mutex<KnownHosts>>,
        accept_new_hosts: bool,
    ) -> Result<Self> {
        let mut config = SshConfig::default();
        config.keepalive_interval = Some(Duration::from_secs(30));
        config.inactivity_timeout = Some(Duration::from_secs(300));

        let handler = SshHandler::new(known_hosts, host.to_string(), port)
            .with_accept_new_hosts(accept_new_hosts);

        let addr = format!("{}:{}", host, port);
        let handle = client::connect(Arc::new(config), addr.as_str(), handler)
            .await
            .context("Failed to connect to SSH server")?;

        Self::authenticate(handle, host, port, user, credentials).await
    }

    /// Connect to an SSH server over an existing byte stream (for example a
    /// `direct-tcpip` channel opened on a jump host).
    pub async fn connect_over_stream<R>(
        host: &str,
        port: u16,
        user: &str,
        credentials: SshCredentials,
        known_hosts: Arc<Mutex<KnownHosts>>,
        stream: R,
        accept_new_hosts: bool,
    ) -> Result<Self>
    where
        R: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let mut config = SshConfig::default();
        config.keepalive_interval = Some(Duration::from_secs(30));
        config.inactivity_timeout = Some(Duration::from_secs(300));

        let handler = SshHandler::new(known_hosts, host.to_string(), port)
            .with_accept_new_hosts(accept_new_hosts);
        let handle = client::connect_stream(Arc::new(config), stream, handler)
            .await
            .context("Failed to connect to SSH server over tunnel")?;
        Self::authenticate(handle, host, port, user, credentials).await
    }

    /// Keep another session alive as the upstream transport for this one.
    pub fn set_keepalive(&mut self, upstream: SshSession) {
        self.keepalive = Some(Box::new(upstream));
    }

    /// Open a `direct-tcpip` channel forwarding to `host:port` through this
    /// session (used for jump host tunneling and port forwarding).
    pub async fn open_direct_tcpip(
        &self,
        host: &str,
        port: u16,
    ) -> Result<russh::Channel<russh::client::Msg>> {
        self.handle
            .channel_open_direct_tcpip(host.to_string(), port as u32, "127.0.0.1".to_string(), 0)
            .await
            .with_context(|| format!("Failed to open direct-tcpip channel to {host}:{port}"))
    }

    pub(crate) async fn authenticate(
        mut handle: Handle<SshHandler>,
        host: &str,
        port: u16,
        user: &str,
        credentials: SshCredentials,
    ) -> Result<Self> {
        // Authenticate.
        match credentials {
            SshCredentials::Password(password) => {
                let success = handle
                    .authenticate_password(user, &password)
                    .await
                    .context("Password authentication failed")?;
                if !success {
                    // Some servers expose password login via keyboard-interactive.
                    let mut response = handle
                        .authenticate_keyboard_interactive_start(user, None::<String>)
                        .await
                        .context("Keyboard interactive auth failed")?;
                    loop {
                        match response {
                            client::KeyboardInteractiveAuthResponse::Success => break,
                            client::KeyboardInteractiveAuthResponse::Failure => {
                                bail!("Password authentication rejected");
                            }
                            client::KeyboardInteractiveAuthResponse::InfoRequest {
                                prompts,
                                ..
                            } => {
                                let responses = prompts.iter().map(|_| password.clone()).collect();
                                response = handle
                                    .authenticate_keyboard_interactive_respond(responses)
                                    .await
                                    .context("Keyboard interactive response failed")?;
                            }
                        }
                    }
                }
            }
            SshCredentials::PublicKey {
                key_path,
                passphrase,
            } => {
                let key = keys::load_secret_key(&key_path, passphrase.as_deref())
                    .context("Failed to load private key")?;
                let success = handle
                    .authenticate_publickey(user, Arc::new(key))
                    .await
                    .context("Public key authentication failed")?;
                if !success {
                    bail!("Public key authentication rejected");
                }
            }
            SshCredentials::KeyboardInteractive => {
                let mut response = handle
                    .authenticate_keyboard_interactive_start(user, None::<String>)
                    .await
                    .context("Keyboard interactive auth failed")?;

                // Simple loop: respond to prompts with empty responses.
                // A real implementation would prompt the user.
                while let client::KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } =
                    response
                {
                    let responses: Vec<String> = prompts.iter().map(|_| String::new()).collect();
                    response = handle
                        .authenticate_keyboard_interactive_respond(responses)
                        .await
                        .context("Keyboard interactive response failed")?;
                }
                if !matches!(response, client::KeyboardInteractiveAuthResponse::Success) {
                    bail!("Keyboard interactive authentication rejected");
                }
            }
        }

        tracing::info!("SSH connection established to {}:{}", host, port);

        Ok(Self {
            handle,
            keepalive: None,
        })
    }

    /// Open an interactive shell session.
    pub async fn open_shell(&mut self, cols: u32, rows: u32) -> Result<ShellChannel> {
        let mut channel = self
            .handle
            .channel_open_session()
            .await
            .context("Failed to open session channel")?;

        channel
            .request_pty(false, "xterm-256color", cols, rows, 0, 0, &[])
            .await
            .context("Failed to request PTY")?;

        channel
            .request_shell(false)
            .await
            .context("Failed to request shell")?;

        Ok(ShellChannel { channel })
    }

    /// Open an SFTP subsystem channel on this connection.
    pub async fn open_sftp(&mut self) -> Result<SftpClient> {
        let channel = self
            .handle
            .channel_open_session()
            .await
            .context("Failed to open SFTP session channel")?;
        channel
            .request_subsystem(false, "sftp")
            .await
            .context("Failed to request SFTP subsystem")?;
        SftpClient::from_channel(channel.into_stream())
            .await
            .context("Failed to start SFTP session")
    }

    /// Execute a single command and return its output.
    pub async fn exec(&mut self, command: &str) -> Result<Vec<u8>> {
        let mut channel = self
            .handle
            .channel_open_session()
            .await
            .context("Failed to open session channel")?;

        channel
            .exec(false, command.as_bytes())
            .await
            .context("Failed to execute command")?;

        let mut output = Vec::new();
        while let Some(msg) = channel.wait().await {
            match msg {
                ChannelMsg::Data { data } => output.extend_from_slice(&data),
                ChannelMsg::Eof | ChannelMsg::Close => break,
                _ => {}
            }
        }

        Ok(output)
    }

    /// Run a command and capture its stdout, stderr and exit code.
    pub async fn exec_capture(
        &mut self,
        command: &str,
        timeout: Option<Duration>,
    ) -> Result<ExecOutput> {
        let mut channel = self
            .handle
            .channel_open_session()
            .await
            .context("Failed to open session channel")?;

        channel
            .exec(false, command.as_bytes())
            .await
            .context("Failed to execute command")?;

        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let mut exit_code: Option<i32> = None;
        let mut exit_signal: Option<String> = None;
        let mut closed = false;

        let collect = async {
            while let Some(msg) = channel.wait().await {
                match msg {
                    ChannelMsg::Data { data } => stdout.extend_from_slice(&data),
                    ChannelMsg::ExtendedData { data, ext } => {
                        if ext == 1 {
                            stderr.extend_from_slice(&data);
                        }
                    }
                    ChannelMsg::ExitStatus { exit_status } => {
                        exit_code = Some(exit_status as i32);
                    }
                    ChannelMsg::ExitSignal { signal_name, .. } => {
                        exit_signal = Some(format!("{signal_name:?}"));
                    }
                    ChannelMsg::Eof | ChannelMsg::Close => {
                        closed = true;
                        break;
                    }
                    _ => {}
                }
            }
        };

        let timed_out = match timeout {
            Some(limit) => match tokio::time::timeout(limit, collect).await {
                Ok(()) => false,
                Err(_) => true,
            },
            None => {
                collect.await;
                false
            }
        };

        let _ = closed;
        if timed_out {
            let _ = channel.close().await;
            return Ok(ExecOutput {
                stdout: String::from_utf8_lossy(&stdout).into_owned(),
                stderr: String::from_utf8_lossy(&stderr).into_owned(),
                exit_code: None,
                signal: exit_signal,
                timed_out: true,
            });
        }

        Ok(ExecOutput {
            stdout: String::from_utf8_lossy(&stdout).into_owned(),
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
            exit_code,
            signal: exit_signal,
            timed_out: false,
        })
    }

    /// Disconnect from the server.
    pub async fn disconnect(&mut self) -> Result<()> {
        self.handle
            .disconnect(russh::Disconnect::ByApplication, "", "en")
            .await?;
        Ok(())
    }
}

/// Result of running a remote command through an SSH exec channel.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExecOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
    pub signal: Option<String>,
    pub timed_out: bool,
}

/// An interactive shell channel.
pub struct ShellChannel {
    channel: russh::Channel<russh::client::Msg>,
}

impl ShellChannel {
    /// Send input bytes to the shell.
    pub async fn send_input(&mut self, data: Vec<u8>) -> Result<()> {
        self.channel
            .data(Cursor::new(data))
            .await
            .context("Failed to send data to shell")?;
        Ok(())
    }

    /// Resize the PTY.
    pub async fn resize(&mut self, cols: u32, rows: u32) -> Result<()> {
        self.channel
            .window_change(cols, rows, 0, 0)
            .await
            .context("Failed to resize PTY")?;
        Ok(())
    }

    /// Read the next message from the channel.
    pub async fn next_message(&mut self) -> Option<ChannelMsg> {
        self.channel.wait().await
    }

    /// Get a reader stream for the channel.
    pub fn make_reader(&mut self) -> impl AsyncRead + '_ {
        self.channel.make_reader()
    }

    /// Get a writer stream for the channel.
    pub fn make_writer(&mut self) -> impl AsyncWrite + '_ {
        self.channel.make_writer()
    }

    /// Close the channel.
    pub async fn close(&mut self) -> Result<()> {
        self.channel.close().await?;
        Ok(())
    }
}

/// Parse an SSH connection string like `user@host:port` or `ssh://user@host:port`.
pub fn parse_ssh_url(url: &str) -> Result<(String, u16, Option<String>)> {
    let url = url.trim();

    // Strip ssh:// prefix if present.
    let url = url.strip_prefix("ssh://").unwrap_or(url);

    // Split user from host.
    let (user, host_port) = if let Some(at_pos) = url.find('@') {
        let user = &url[..at_pos];
        let host_port = &url[at_pos + 1..];
        (Some(user.to_string()), host_port)
    } else {
        (None, url)
    };

    // Split host from port.
    let (host, port) = if let Some(colon_pos) = host_port.rfind(':') {
        let host = &host_port[..colon_pos];
        let port_str = &host_port[colon_pos + 1..];
        let port: u16 = port_str
            .parse()
            .with_context(|| format!("Invalid port: {}", port_str))?;
        (host.to_string(), port)
    } else {
        (host_port.to_string(), 22)
    };

    if host.is_empty() {
        bail!("Empty host in SSH URL");
    }

    Ok((host, port, user))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_ssh_url_simple() {
        let (host, port, user) = parse_ssh_url("example.com").unwrap();
        assert_eq!(host, "example.com");
        assert_eq!(port, 22);
        assert_eq!(user, None);
    }

    #[test]
    fn test_parse_ssh_url_with_user() {
        let (host, port, user) = parse_ssh_url("admin@example.com").unwrap();
        assert_eq!(host, "example.com");
        assert_eq!(port, 22);
        assert_eq!(user, Some("admin".to_string()));
    }

    #[test]
    fn test_parse_ssh_url_with_port() {
        let (host, port, user) = parse_ssh_url("example.com:2222").unwrap();
        assert_eq!(host, "example.com");
        assert_eq!(port, 2222);
        assert_eq!(user, None);
    }

    #[test]
    fn test_parse_ssh_url_full() {
        let (host, port, user) = parse_ssh_url("ssh://root@example.com:2200").unwrap();
        assert_eq!(host, "example.com");
        assert_eq!(port, 2200);
        assert_eq!(user, Some("root".to_string()));
    }

    #[test]
    fn test_parse_ssh_url_invalid_port() {
        assert!(parse_ssh_url("example.com:abc").is_err());
    }

    #[test]
    fn test_parse_ssh_url_empty() {
        assert!(parse_ssh_url("").is_err());
    }
}
