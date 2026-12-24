use anyhow::{bail, Context, Result};
use russh::client::{self, Config as SshConfig, Handle, Handler};
use russh::keys::known_hosts::learn_known_hosts_path;
use russh::keys::{self, check_known_hosts_path, PrivateKey, PublicKey};
use russh::ChannelMsg;
use std::io::Cursor;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};

use crate::algorithms::AlgorithmPrefs;
use crate::forward::{ForwardDirection, ForwardSession, PortForward};
use crate::known_hosts::KnownHosts;
use crate::sftp::SftpClient;

/// Optional connection settings shared by direct, jump-host, and SFTP
/// sessions.
#[derive(Debug, Clone, Default)]
pub struct SshConnectOptions {
    /// Path to the `known_hosts` file; defaults to `~/.ssh/known_hosts`.
    pub known_hosts_path: Option<std::path::PathBuf>,
    /// Request zlib compression when the server supports it.
    pub compression: bool,
    /// Keepalive interval in seconds; `Some(0)` disables keepalives.
    pub keepalive_interval_secs: Option<u64>,
    /// Inactivity timeout in seconds; `Some(0)` disables the timeout.
    pub inactivity_timeout_secs: Option<u64>,
    /// Preferred SSH algorithms; `None` keeps russh defaults.
    pub algorithms: Option<AlgorithmPrefs>,
    /// Allow the remote host to use the local SSH agent (agent forwarding).
    pub agent_forward: bool,
    /// Remote port forwards to request on connect (`bind` on the server,
    /// target reachable locally).
    pub remote_forwards: Vec<PortForward>,
}

fn seconds_to_duration(seconds: u64) -> Option<Duration> {
    (seconds > 0).then(|| Duration::from_secs(seconds))
}

fn build_config(options: &SshConnectOptions) -> SshConfig {
    let keepalive_interval = match options.keepalive_interval_secs {
        Some(seconds) => seconds_to_duration(seconds),
        None => Some(Duration::from_secs(30)),
    };
    let inactivity_timeout = match options.inactivity_timeout_secs {
        Some(seconds) => seconds_to_duration(seconds),
        None => Some(Duration::from_secs(300)),
    };
    let mut config = SshConfig {
        keepalive_interval,
        inactivity_timeout,
        ..Default::default()
    };
    if let Some(algorithms) = &options.algorithms {
        config.preferred = algorithms.to_preferred();
    }
    if options.compression {
        config.preferred.compression = std::borrow::Cow::Owned(vec![
            russh::compression::ZLIB,
            russh::compression::ZLIB_LEGACY,
        ]);
    }
    config
}

async fn request_remote_forwards(handle: &mut Handle<SshHandler>, forwards: &[PortForward]) {
    for forward in forwards {
        match handle
            .tcpip_forward(forward.bind_host.clone(), forward.bind_port as u32)
            .await
        {
            Ok(port) => tracing::info!(
                "Remote forward {}:{} -> {}:{}",
                forward.bind_host,
                port,
                forward.target_host,
                forward.target_port
            ),
            Err(error) => tracing::warn!(
                "Failed to request remote forward {}:{} -> {}:{}: {error}",
                forward.bind_host,
                forward.bind_port,
                forward.target_host,
                forward.target_port
            ),
        }
    }
}

fn handler_with_options(
    known_hosts: Arc<Mutex<KnownHosts>>,
    host: &str,
    port: u16,
    accept_new_hosts: bool,
    options: &SshConnectOptions,
) -> SshHandler {
    let mut handler = SshHandler::new(known_hosts, host.to_string(), port)
        .with_accept_new_hosts(accept_new_hosts);
    if let Some(path) = &options.known_hosts_path {
        handler = handler.with_known_hosts_path(path.clone());
    }
    if options.agent_forward {
        handler = handler.with_agent_forward(true);
    }
    handler.remote_forwards = options.remote_forwards.clone();
    handler
}

/// How a host's public key is checked against `known_hosts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostKeyPolicy {
    /// `known_hosts` is skipped entirely (`accept_keys`).
    AcceptAny,
    /// Reject unknown hosts and hosts whose recorded key changed.
    Strict,
    /// Record unknown hosts like OpenSSH `accept-new`, but reject a recorded
    /// key that changed.
    AcceptNew,
}

/// Information about a host key that differed from the recorded one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostKeyMismatch {
    /// The key presented by the server during the handshake.
    pub presented_key: String,
    /// Fingerprint of the presented key, e.g. `SHA256:...`.
    pub presented_fingerprint: String,
    /// The keys currently recorded for this host in `known_hosts`.
    pub recorded_keys: Vec<String>,
    /// 1-based line of the first conflicting entry, if known.
    pub recorded_line: Option<usize>,
}

/// SSH connection handler implementing russh's client::Handler.
pub struct SshHandler {
    host: String,
    port: u16,
    policy: HostKeyPolicy,
    /// Set when `check_server_key` rejected a key whose recorded entry differs.
    host_key_error: Arc<Mutex<Option<HostKeyMismatch>>>,
    /// known_hosts file consulted for this connection.
    known_hosts_path: std::path::PathBuf,
    /// Bridge server agent-forwarding channels to the local SSH agent.
    agent_forward: bool,
    /// Remote forwards requested on this connection (server bind -> local target).
    remote_forwards: Vec<PortForward>,
}

/// The user's known_hosts file (`~/.ssh/known_hosts`, falling back to
/// `.ssh/known_hosts` when HOME is not set).
fn known_hosts_file_for(_host: &str) -> std::path::PathBuf {
    std::env::var("HOME")
        .map(|h| std::path::PathBuf::from(h).join(".ssh").join("known_hosts"))
        .unwrap_or_else(|_| std::path::PathBuf::from(".ssh/known_hosts"))
}

impl SshHandler {
    pub fn new(_known_hosts: Arc<Mutex<KnownHosts>>, host: String, port: u16) -> Self {
        Self {
            host: host.clone(),
            port,
            policy: HostKeyPolicy::Strict,
            host_key_error: Arc::new(Mutex::new(None)),
            known_hosts_path: known_hosts_file_for(&host),
            agent_forward: false,
            remote_forwards: Vec::new(),
        }
    }

    /// Enable or disable bridging agent-forwarding channels to the local agent.
    pub fn with_agent_forward(mut self, agent_forward: bool) -> Self {
        self.agent_forward = agent_forward;
        self
    }

    /// Use an explicit known_hosts file instead of `~/.ssh/known_hosts`.
    pub fn with_known_hosts_path(mut self, path: std::path::PathBuf) -> Self {
        self.known_hosts_path = path;
        self
    }

    pub fn with_accept_keys(mut self, accept: bool) -> Self {
        if accept {
            self.policy = HostKeyPolicy::AcceptAny;
        }
        self
    }

    /// Trust a host whose key is not yet recorded in known_hosts and remember
    /// its key in the known_hosts file (like OpenSSH `StrictHostKeyChecking=accept-new`).
    pub fn with_accept_new_hosts(mut self, accept: bool) -> Self {
        if accept {
            self.policy = HostKeyPolicy::AcceptNew;
        }
        self
    }

    /// Details of the host key mismatch recorded by the last failed check.
    pub fn host_key_mismatch(&self) -> Option<HostKeyMismatch> {
        self.host_key_error
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
    }

    /// Shared slot that receives the mismatch even if this handler is dropped
    /// when the handshake fails.
    pub fn host_key_error_handle(&self) -> Arc<Mutex<Option<HostKeyMismatch>>> {
        self.host_key_error.clone()
    }
}

#[async_trait::async_trait]
impl Handler for SshHandler {
    type Error = anyhow::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKey,
    ) -> Result<bool, Self::Error> {
        if self.policy == HostKeyPolicy::AcceptAny {
            return Ok(true);
        }

        // Check against known_hosts file.
        let known_hosts_path = self.known_hosts_path.clone();

        match check_known_hosts_path(&self.host, self.port, server_public_key, &known_hosts_path) {
            Ok(true) => Ok(true),
            Ok(false) => {
                // No matching entry for this host (unknown host).
                if self.policy == HostKeyPolicy::AcceptNew {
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
            Err(russh::keys::Error::KeyChanged { line }) => {
                // A matching host entry exists but the key differs: the server
                // was replaced or the connection is being intercepted. Reject
                // and remember both keys so the UI can show a replacement
                // prompt (OpenSSH "REMOTE HOST IDENTIFICATION HAS CHANGED").
                let mismatch = HostKeyMismatch {
                    presented_key: server_public_key
                        .to_openssh()
                        .unwrap_or_default()
                        .trim_end()
                        .to_string(),
                    presented_fingerprint: server_public_key
                        .fingerprint(russh::keys::ssh_key::HashAlg::Sha256)
                        .to_string(),
                    recorded_keys: recorded_host_keys(&known_hosts_path, &self.host, self.port),
                    recorded_line: Some(line),
                };
                tracing::warn!(
                    "Host key verification failed for {}:{}: key changed at known_hosts line {} (presented {})",
                    self.host,
                    self.port,
                    line,
                    mismatch.presented_fingerprint
                );
                if let Ok(mut slot) = self.host_key_error.lock() {
                    *slot = Some(mismatch);
                }
                Ok(false)
            }
            Err(error) => {
                // The file could not be parsed or read. Never trust a key we
                // could not verify.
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

    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        channel: russh::Channel<russh::client::Msg>,
        _connected_address: &str,
        connected_port: u32,
        _originator_address: &str,
        _originator_port: u32,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        let forward = self
            .remote_forwards
            .iter()
            .find(|forward| forward.bind_port as u32 == connected_port)
            .cloned();
        match forward {
            Some(forward) => {
                tokio::spawn(forward_remote_channel(
                    channel,
                    forward.target_host,
                    forward.target_port,
                ));
            }
            None => {
                tracing::warn!(
                    "server opened forwarded-tcpip channel for unknown port {connected_port}"
                );
            }
        }
        Ok(())
    }

    async fn server_channel_open_agent_forward(
        &mut self,
        channel: russh::Channel<russh::client::Msg>,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        if self.agent_forward {
            tokio::spawn(forward_agent_channel(channel));
        }
        Ok(())
    }
}

async fn forward_remote_channel(
    channel: russh::Channel<russh::client::Msg>,
    target_host: String,
    target_port: u16,
) {
    let mut local = match tokio::net::TcpStream::connect((target_host.as_str(), target_port)).await
    {
        Ok(stream) => stream,
        Err(error) => {
            tracing::warn!(
                "remote forward failed to connect to {target_host}:{target_port}: {error}"
            );
            return;
        }
    };
    let mut channel_stream = channel.into_stream();
    if let Err(error) = tokio::io::copy_bidirectional(&mut channel_stream, &mut local).await {
        tracing::debug!("remote forward channel ended: {error}");
    }
}

#[cfg(unix)]
async fn forward_agent_channel(channel: russh::Channel<russh::client::Msg>) {
    let path = match std::env::var("SSH_AUTH_SOCK") {
        Ok(path) if !path.is_empty() => path,
        _ => {
            tracing::warn!("agent forwarding requested but SSH_AUTH_SOCK is not set");
            return;
        }
    };
    let mut agent = match tokio::net::UnixStream::connect(&path).await {
        Ok(agent) => agent,
        Err(error) => {
            tracing::warn!("failed to connect to SSH agent at {path}: {error}");
            return;
        }
    };
    let mut channel = channel.into_stream();
    if let Err(error) = tokio::io::copy_bidirectional(&mut channel, &mut agent).await {
        tracing::debug!("agent forwarding channel ended: {error}");
    }
}

#[cfg(windows)]
async fn forward_agent_channel(channel: russh::Channel<russh::client::Msg>) {
    let mut pipe = match tokio::net::windows::named_pipe::ClientOptions::new()
        .open(r"\\.\pipe\openssh-ssh-agent")
    {
        Ok(pipe) => pipe,
        Err(error) => {
            tracing::warn!("failed to connect to OpenSSH agent pipe: {error}");
            return;
        }
    };
    let mut channel = channel.into_stream();
    if let Err(error) = tokio::io::copy_bidirectional(&mut channel, &mut pipe).await {
        tracing::debug!("agent forwarding channel ended: {error}");
    }
}

#[cfg(not(any(unix, windows)))]
async fn forward_agent_channel(_channel: russh::Channel<russh::client::Msg>) {}

/// Collect the `known_hosts` lines recorded for `host:port`, formatted as
/// `<key_type> <base64>` for display in the replacement prompt.
fn recorded_host_keys(path: &std::path::Path, host: &str, port: u16) -> Vec<String> {
    let host_port = if port == 22 {
        host.to_string()
    } else {
        format!("[{host}]:{port}")
    };
    let Ok(content) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    content
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                return None;
            }
            let parts: Vec<&str> = trimmed.split_whitespace().collect();
            if parts.len() < 3 {
                return None;
            }
            let matches_host = parts[0]
                .split(',')
                .any(|pattern| !pattern.starts_with("|1|") && pattern == host_port);
            matches_host.then(|| format!("{} {}", parts[1], parts[2]))
        })
        .collect()
}

/// Handshake failure caused by a host key that differs from `known_hosts`.
///
/// Wrapped in `anyhow::Error` so existing callers keep working; use
/// [`host_key_mismatch_from_error`] to extract the details.
#[derive(Debug)]
pub struct HostKeyError {
    pub mismatch: Option<HostKeyMismatch>,
    pub source: anyhow::Error,
}

impl std::fmt::Display for HostKeyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.mismatch {
            Some(mismatch) => write!(
                f,
                "Host key verification failed: the server's key for this host changed (presented {})",
                mismatch.presented_fingerprint
            ),
            None => write!(f, "Host key verification failed"),
        }
    }
}

impl std::error::Error for HostKeyError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.source.as_ref())
    }
}

/// Parse an OpenSSH public key line (e.g. `ssh-ed25519 AAAA... comment`) back
/// into a key usable with [`replace_known_host_key`].
pub fn parse_openssh_public_key(line: &str) -> Result<PublicKey> {
    PublicKey::from_openssh(line.trim()).context("Invalid OpenSSH public key")
}

/// Replace the recorded key(s) for `host:port` in the user's `known_hosts`
/// with `new_key` (OpenSSH `ssh-keygen -R <host>` behaviour followed by
/// recording the new key). Used after the user confirms that a server's host
/// key legitimately changed.
///
/// Returns the number of removed entries.
pub fn replace_known_host_key(host: &str, port: u16, new_key: &PublicKey) -> Result<usize> {
    let known_hosts_path = known_hosts_file_for(host);
    replace_known_host_key_in(&known_hosts_path, host, port, new_key)
}

/// Replace the recorded key(s) in an explicit `known_hosts` file.
pub fn replace_known_host_key_at(
    known_hosts_path: &std::path::Path,
    host: &str,
    port: u16,
    new_key: &PublicKey,
) -> Result<usize> {
    replace_known_host_key_in(known_hosts_path, host, port, new_key)
}

/// [`replace_known_host_key`] against an explicit known_hosts path (testable).
pub(crate) fn replace_known_host_key_in(
    known_hosts_path: &std::path::Path,
    host: &str,
    port: u16,
    new_key: &PublicKey,
) -> Result<usize> {
    let host_port = if port == 22 {
        host.to_string()
    } else {
        format!("[{host}]:{port}")
    };

    let removed = if known_hosts_path.exists() {
        let content =
            std::fs::read_to_string(known_hosts_path).context("Failed to read known_hosts")?;
        let mut kept = String::with_capacity(content.len());
        let mut removed = 0usize;
        for line in content.lines() {
            let trimmed = line.trim();
            let matches_host = !trimmed.is_empty()
                && !trimmed.starts_with('#')
                && trimmed
                    .split_whitespace()
                    .next()
                    .map(|pattern| {
                        pattern
                            .split(',')
                            .any(|entry| !entry.starts_with("|1|") && entry == host_port)
                    })
                    .unwrap_or(false);
            if matches_host {
                removed += 1;
            } else {
                kept.push_str(line);
                kept.push('\n');
            }
        }
        if removed > 0 {
            std::fs::write(known_hosts_path, kept).context("Failed to rewrite known_hosts")?;
        }
        removed
    } else {
        0
    };

    learn_known_hosts_path(host, port, new_key, known_hosts_path)
        .context("Failed to record the new host key")?;
    Ok(removed)
}

/// Extract a host key mismatch from an error returned by connect, if present.
pub fn host_key_mismatch_from_error(error: &anyhow::Error) -> Option<HostKeyMismatch> {
    error
        .chain()
        .find_map(|cause| cause.downcast_ref::<HostKeyError>())
        .and_then(|error| error.mismatch.clone())
}

/// Upper bound for a single keyboard-interactive prompt round.
const KEYBOARD_INTERACTIVE_TIMEOUT: Duration = Duration::from_secs(30);

/// SSH connection credentials.
#[derive(Debug, Clone)]
pub enum SshCredentials {
    Password(String),
    PublicKey {
        key_path: String,
        passphrase: Option<String>,
    },
    KeyboardInteractive,
    /// Authenticate with identities offered by the local SSH agent.
    Agent,
}

/// The outcome of an auth failure that happens after the transport is up.
pub(crate) enum AuthFailure {
    /// Username/password was rejected. The connection is still open so the
    /// caller can let the user retry with another password.
    Rejected {
        pending: Box<SshPendingSession>,
        password: String,
    },
    Other(anyhow::Error),
}

impl AuthFailure {
    pub(crate) fn into_anyhow(self) -> anyhow::Error {
        match self {
            AuthFailure::Rejected { password, .. } => {
                let _ = password;
                anyhow::anyhow!("Password authentication rejected")
            }
            AuthFailure::Other(error) => error,
        }
    }
}

/// Why establishing an SSH connection failed.
pub enum SshConnectError {
    /// The transport was established but the password was rejected; the
    /// open connection is handed back so the caller can prompt for a retry.
    Auth {
        pending: Box<SshPendingSession>,
        /// Password that was rejected (kept so the prompt can prefill it;
        /// never logged).
        password: String,
    },
    Other(anyhow::Error),
}

impl std::fmt::Debug for SshConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SshConnectError::Auth { pending, .. } => write!(
                f,
                "Auth rejected for {}@{}:{}",
                pending.user, pending.host, pending.port
            ),
            SshConnectError::Other(error) => write!(f, "{error:#}"),
        }
    }
}

impl SshConnectError {
    /// Server address details for a rejected password attempt.
    pub fn auth_target(&self) -> Option<(&str, &str, u16)> {
        match self {
            SshConnectError::Auth { pending, .. } => {
                Some((&pending.user, &pending.host, pending.port))
            }
            SshConnectError::Other(_) => None,
        }
    }

    /// Convert into a plain error, dropping the retained connection. Used by
    /// callers that do not need interactive retry.
    pub fn into_anyhow(self) -> anyhow::Error {
        match self {
            SshConnectError::Auth { .. } => {
                tracing::warn!("Password authentication rejected");
                anyhow::anyhow!("Password authentication rejected")
            }
            SshConnectError::Other(error) => error,
        }
    }
}

/// A connected but not yet authenticated SSH session.
///
/// Keeps the transport open across failed password attempts so the user can
/// retry without a full TCP + key-exchange round trip.
pub struct SshPendingSession {
    handle: Handle<SshHandler>,
    host: String,
    port: u16,
    user: String,
    agent_forward: bool,
    remote_forwards: Vec<PortForward>,
}

impl SshPendingSession {
    /// Try password auth, falling back to keyboard-interactive (many servers,
    /// e.g. Debian/Ubuntu OpenSSH with PAM, implement password login there).
    pub async fn try_password(&mut self, password: &str) -> Result<bool> {
        if self
            .handle
            .authenticate_password(&self.user, password)
            .await?
        {
            return Ok(true);
        }
        self.try_keyboard_interactive(&|prompts| vec![password.to_string(); prompts.len()])
            .await
    }

    /// Try public key auth.
    pub async fn try_public_key(&mut self, key: Arc<PrivateKey>) -> Result<bool> {
        Ok(self.handle.authenticate_publickey(&self.user, key).await?)
    }

    /// Try public-key auth against every identity offered by the local SSH
    /// agent.
    #[cfg(unix)]
    pub async fn try_agent(&mut self) -> Result<bool> {
        let agent = russh::keys::agent::client::AgentClient::connect_env()
            .await
            .context("Failed to connect to ssh-agent")?;
        self.try_agent_client(agent).await
    }

    /// Try public-key auth against the Windows OpenSSH agent pipe and Pageant.
    #[cfg(windows)]
    pub async fn try_agent(&mut self) -> Result<bool> {
        const OPENSSH_AGENT_PIPE: &str = r"\\.\pipe\openssh-ssh-agent";
        if let Ok(agent) =
            russh::keys::agent::client::AgentClient::connect_named_pipe(OPENSSH_AGENT_PIPE).await
        {
            if self.try_agent_client(agent).await? {
                return Ok(true);
            }
        }
        let agent = russh::keys::agent::client::AgentClient::connect_pageant().await;
        self.try_agent_client(agent).await
    }

    #[cfg(not(any(unix, windows)))]
    pub async fn try_agent(&mut self) -> Result<bool> {
        Ok(false)
    }

    async fn try_agent_client<S>(
        &mut self,
        mut agent: russh::keys::agent::client::AgentClient<S>,
    ) -> Result<bool>
    where
        S: russh::keys::agent::client::AgentStream + Send + Unpin + 'static,
    {
        let identities = agent
            .request_identities()
            .await
            .context("Failed to list ssh-agent identities")?;
        for key in identities {
            let accepted = self
                .handle
                .authenticate_publickey_with(&self.user, key, &mut agent)
                .await
                .map_err(|error| anyhow::anyhow!("SSH agent authentication failed: {error}"))?;
            if accepted {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Run keyboard-interactive auth, answering each prompt with `respond`.
    pub async fn try_keyboard_interactive(
        &mut self,
        respond: &(dyn Fn(&[client::Prompt]) -> Vec<String> + Sync),
    ) -> Result<bool> {
        let mut response = match self
            .handle
            .authenticate_keyboard_interactive_start(&self.user, None::<String>)
            .await
        {
            Ok(response) => response,
            Err(error) => {
                tracing::debug!(
                    "keyboard-interactive not offered for {}@{}:{}: {error}",
                    self.user,
                    self.host,
                    self.port
                );
                return Ok(false);
            }
        };
        // Bound the prompt/response rounds so a misbehaving server cannot keep
        // the connection stuck in authentication. Each wait is also bounded so
        // a server that never answers cannot hang the connect/prompt flow.
        for _ in 0..8 {
            match response {
                client::KeyboardInteractiveAuthResponse::Success => return Ok(true),
                client::KeyboardInteractiveAuthResponse::Failure => return Ok(false),
                client::KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => {
                    let responses = respond(&prompts);
                    match tokio::time::timeout(
                        KEYBOARD_INTERACTIVE_TIMEOUT,
                        self.handle
                            .authenticate_keyboard_interactive_respond(responses),
                    )
                    .await
                    {
                        Ok(Ok(next)) => response = next,
                        Ok(Err(error)) => {
                            tracing::debug!(
                                "keyboard-interactive response failed for {}@{}:{}: {error}",
                                self.user,
                                self.host,
                                self.port
                            );
                            return Ok(false);
                        }
                        Err(_) => {
                            tracing::debug!(
                                "keyboard-interactive response timed out for {}@{}:{}",
                                self.user,
                                self.host,
                                self.port
                            );
                            return Ok(false);
                        }
                    };
                }
            }
        }
        Ok(false)
    }

    /// Request configured remote forwards after authentication and turn the
    /// pending connection into a session.
    async fn finalize(mut self) -> SshSession {
        request_remote_forwards(&mut self.handle, &self.remote_forwards).await;
        self.into_session()
    }

    /// Finish authentication and turn the pending connection into a session.
    pub fn into_session(self) -> SshSession {
        tracing::info!("SSH connection established to {}:{}", self.host, self.port);
        SshSession {
            handle: Arc::new(self.handle),
            keepalive: None,
            agent_forward: self.agent_forward,
        }
    }
}

/// An active SSH session wrapping a russh Handle.
pub struct SshSession {
    handle: Arc<Handle<SshHandler>>,
    /// Upstream sessions that this session is tunneled through (jump hosts).
    /// Kept alive for the lifetime of this session.
    keepalive: Option<Box<SshSession>>,
    /// Request agent forwarding on shell channels.
    agent_forward: bool,
}

impl SshSession {
    /// Connect to an SSH server with the given credentials.
    pub async fn connect(
        host: &str,
        port: u16,
        user: &str,
        credentials: SshCredentials,
        known_hosts: Arc<Mutex<KnownHosts>>,
    ) -> std::result::Result<Self, SshConnectError> {
        Self::connect_with_options(
            host,
            port,
            user,
            credentials,
            known_hosts,
            false,
            &SshConnectOptions::default(),
        )
        .await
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
    ) -> std::result::Result<Self, SshConnectError> {
        Self::connect_accepting_new_hosts_with_options(
            host,
            port,
            user,
            credentials,
            known_hosts,
            &SshConnectOptions::default(),
        )
        .await
    }

    /// Like [`Self::connect_accepting_new_hosts`], using an explicit
    /// `known_hosts` path and optional compression.
    pub async fn connect_accepting_new_hosts_with_options(
        host: &str,
        port: u16,
        user: &str,
        credentials: SshCredentials,
        known_hosts: Arc<Mutex<KnownHosts>>,
        options: &SshConnectOptions,
    ) -> std::result::Result<Self, SshConnectError> {
        Self::connect_with_options(host, port, user, credentials, known_hosts, true, options).await
    }

    async fn connect_with_options(
        host: &str,
        port: u16,
        user: &str,
        credentials: SshCredentials,
        known_hosts: Arc<Mutex<KnownHosts>>,
        accept_new_hosts: bool,
        options: &SshConnectOptions,
    ) -> std::result::Result<Self, SshConnectError> {
        let config = build_config(options);

        let addr = format!("{}:{}", host, port);
        let handle = Self::open_handle(
            Arc::new(config),
            host,
            port,
            known_hosts,
            accept_new_hosts,
            options,
            addr.as_str(),
        )
        .await?;

        let pending = SshPendingSession {
            handle,
            host: host.to_string(),
            port,
            user: user.to_string(),
            agent_forward: options.agent_forward,
            remote_forwards: options.remote_forwards.clone(),
        };
        match Self::authenticate(pending, credentials).await {
            Ok(pending) => Ok(pending.finalize().await),
            Err(AuthFailure::Rejected { pending, password }) => {
                Err(SshConnectError::Auth { pending, password })
            }
            Err(AuthFailure::Other(error)) => Err(SshConnectError::Other(error)),
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn open_handle(
        config: Arc<SshConfig>,
        host: &str,
        port: u16,
        known_hosts: Arc<Mutex<KnownHosts>>,
        accept_new_hosts: bool,
        options: &SshConnectOptions,
        addr: &str,
    ) -> std::result::Result<Handle<SshHandler>, SshConnectError> {
        let handler = handler_with_options(known_hosts, host, port, accept_new_hosts, options);
        let mismatch = handler.host_key_error_handle();
        match client::connect(config, addr, handler).await {
            Ok(handle) => Ok(handle),
            Err(error) => {
                // `connect` drops the handler when the handshake fails, so
                // check the shared slot for a recorded host key mismatch.
                let captured = mismatch.lock().ok().and_then(|slot| slot.clone());
                Err(SshConnectError::Other(anyhow::Error::new(HostKeyError {
                    mismatch: captured,
                    source: error,
                })))
            }
        }
    }

    /// Connect to an SSH server over an existing byte stream (for example a
    /// `direct-tcpip` channel opened on a jump host).
    #[allow(clippy::too_many_arguments)]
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
        Self::connect_over_stream_with_options(
            host,
            port,
            user,
            credentials,
            known_hosts,
            stream,
            accept_new_hosts,
            &SshConnectOptions::default(),
        )
        .await
    }

    /// Like [`Self::connect_over_stream`], using an explicit `known_hosts`
    /// path and optional compression.
    #[allow(clippy::too_many_arguments)]
    pub async fn connect_over_stream_with_options<R>(
        host: &str,
        port: u16,
        user: &str,
        credentials: SshCredentials,
        known_hosts: Arc<Mutex<KnownHosts>>,
        stream: R,
        accept_new_hosts: bool,
        options: &SshConnectOptions,
    ) -> Result<Self>
    where
        R: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let config = build_config(options);

        let handler = handler_with_options(known_hosts, host, port, accept_new_hosts, options);
        let mismatch = handler.host_key_error_handle();
        let handle = match client::connect_stream(Arc::new(config), stream, handler).await {
            Ok(handle) => handle,
            Err(error) => {
                let captured = mismatch.lock().ok().and_then(|slot| slot.clone());
                let host_key_error = HostKeyError {
                    mismatch: captured,
                    source: error,
                };
                return Err(if host_key_error.mismatch.is_some() {
                    // Keep the mismatch itself as the outermost cause so
                    // `anyhow::Error::downcast_ref` finds it.
                    anyhow::Error::new(host_key_error)
                } else {
                    anyhow::Error::new(host_key_error)
                        .context("Failed to connect to SSH server over tunnel")
                });
            }
        };
        let pending = SshPendingSession {
            handle,
            host: host.to_string(),
            port,
            user: user.to_string(),
            agent_forward: options.agent_forward,
            remote_forwards: options.remote_forwards.clone(),
        };
        match Self::authenticate(pending, credentials).await {
            Ok(pending) => Ok(pending.finalize().await),
            Err(failure) => Err(failure.into_anyhow()),
        }
    }

    /// Finish an interactive retry after the initial password was rejected.
    ///
    /// `session` is the connection handed back by [`SshConnectError::Auth`];
    /// it is re-driven with the user-supplied password.
    pub async fn retry_password(
        error: SshConnectError,
        password: &str,
    ) -> std::result::Result<Self, SshConnectError> {
        let SshConnectError::Auth { pending, .. } = error else {
            return Err(error);
        };
        let mut pending = *pending;
        match pending.try_password(password).await {
            Ok(true) => Ok(pending.finalize().await),
            Ok(false) => Err(SshConnectError::Auth {
                pending: Box::new(pending),
                password: password.to_string(),
            }),
            Err(error) => Err(SshConnectError::Other(error)),
        }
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

    /// Start a local port forward over this session's connection.
    pub async fn start_local_forward(&self, forward: PortForward) -> Result<ForwardSession> {
        ForwardSession::start_local(self.handle.clone(), forward).await
    }

    /// Start a port forward (local or dynamic SOCKS5) over this session.
    pub async fn start_forward(&self, forward: PortForward) -> Result<ForwardSession> {
        match forward.direction {
            ForwardDirection::Local => self.start_local_forward(forward).await,
            ForwardDirection::Dynamic => {
                ForwardSession::start_dynamic(self.handle.clone(), forward).await
            }
            ForwardDirection::Remote => {
                anyhow::bail!("remote forwards are requested when the SSH session connects")
            }
        }
    }

    pub(crate) async fn authenticate(
        mut pending: SshPendingSession,
        credentials: SshCredentials,
    ) -> std::result::Result<SshPendingSession, AuthFailure> {
        match credentials {
            SshCredentials::Password(password) => {
                let success = pending
                    .try_password(&password)
                    .await
                    .map_err(AuthFailure::Other)?;
                if !success {
                    return Err(AuthFailure::Rejected {
                        pending: Box::new(pending),
                        password,
                    });
                }
            }
            SshCredentials::PublicKey {
                key_path,
                passphrase,
            } => {
                let key = keys::load_secret_key(&key_path, passphrase.as_deref())
                    .context("Failed to load private key")
                    .map_err(AuthFailure::Other)?;
                let success = pending
                    .try_public_key(Arc::new(key))
                    .await
                    .map_err(AuthFailure::Other)?;
                if !success {
                    return Err(AuthFailure::Other(anyhow::anyhow!(
                        "Public key authentication rejected"
                    )));
                }
            }
            SshCredentials::KeyboardInteractive => {
                let success = pending
                    .try_keyboard_interactive(&|_prompts| Vec::new())
                    .await
                    .map_err(AuthFailure::Other)?;
                if !success {
                    return Err(AuthFailure::Other(anyhow::anyhow!(
                        "Keyboard interactive authentication rejected"
                    )));
                }
            }
            SshCredentials::Agent => {
                let success = pending.try_agent().await.map_err(AuthFailure::Other)?;
                if !success {
                    return Err(AuthFailure::Other(anyhow::anyhow!(
                        "SSH agent authentication rejected (no usable identity)"
                    )));
                }
            }
        }
        Ok(pending)
    }

    /// Open an interactive shell session.
    pub async fn open_shell(&mut self, cols: u32, rows: u32) -> Result<ShellChannel> {
        let channel = self
            .handle
            .channel_open_session()
            .await
            .context("Failed to open session channel")?;

        if self.agent_forward {
            channel
                .agent_forward(true)
                .await
                .context("Failed to request agent forwarding")?;
        }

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
    fn connect_options_configure_keepalive_and_compression() {
        let options = SshConnectOptions {
            keepalive_interval_secs: Some(0),
            inactivity_timeout_secs: Some(120),
            compression: true,
            ..Default::default()
        };
        let config = build_config(&options);
        assert!(config.keepalive_interval.is_none());
        assert_eq!(config.inactivity_timeout, Some(Duration::from_secs(120)));
        assert!(config
            .preferred
            .compression
            .iter()
            .any(|name| name.as_ref() == "zlib"));
        let defaults = build_config(&SshConnectOptions::default());
        assert_eq!(defaults.keepalive_interval, Some(Duration::from_secs(30)));
        assert_eq!(defaults.inactivity_timeout, Some(Duration::from_secs(300)));
    }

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
    fn replace_known_host_key_replaces_only_target_host() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("known_hosts");
        let old_a = PublicKey::from_openssh(
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAgI5+xgJHLjITXI95urvB6juN61OMze/HDj3PZH3RwS",
        )
        .unwrap();
        let old_entry = old_a.to_openssh().unwrap().trim_end().to_string();
        let other_entry =
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl";
        std::fs::write(
            &path,
            format!(
                "old.example {old_entry}\n[10.0.0.5]:2233 ssh-ed25519 {other_entry}\nkeep.example {old_entry}\n"
            ),
        )
        .unwrap();

        let removed = replace_known_host_key_in(&path, "10.0.0.5", 2233, &old_a).unwrap();
        assert_eq!(removed, 1);

        let content = std::fs::read_to_string(&path).unwrap();
        // Hosts not replaced stay; the target entry appears exactly once with the new key.
        assert!(content.contains("old.example"));
        assert!(content.contains("keep.example"));
        assert_eq!(
            content
                .lines()
                .filter(|line| line.starts_with("[10.0.0.5]:2233 "))
                .count(),
            1
        );
        assert!(content.contains(&format!("[10.0.0.5]:2233 {old_entry}")));
        assert!(!content.contains(other_entry));
    }

    #[test]
    fn replace_known_host_key_appends_when_host_absent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("known_hosts");
        let key = PublicKey::from_openssh(
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAgI5+xgJHLjITXI95urvB6juN61OMze/HDj3PZH3RwS",
        )
        .unwrap();
        let removed = replace_known_host_key_in(&path, "new.example", 22, &key).unwrap();
        assert_eq!(removed, 0);
        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.contains("new.example "));
    }

    #[tokio::test]
    async fn check_server_key_detects_changed_key() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("known_hosts");
        let old_key = PublicKey::from_openssh(
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAgI5+xgJHLjITXI95urvB6juN61OMze/HDj3PZH3RwS",
        )
        .unwrap();
        let new_key = PublicKey::from_openssh(
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl",
        )
        .unwrap();
        std::fs::write(
            &path,
            format!(
                "[10.0.0.5]:2233 {}\n",
                old_key.to_openssh().unwrap().trim_end()
            ),
        )
        .unwrap();

        let mut handler = SshHandler::new(
            Arc::new(Mutex::new(KnownHosts::new())),
            "10.0.0.5".into(),
            2233,
        )
        .with_accept_new_hosts(true)
        .with_known_hosts_path(path.clone());

        // Same key: accepted.
        assert!(handler.check_server_key(&old_key).await.unwrap());
        assert!(handler.host_key_mismatch().is_none());

        // Different key: rejected even with accept_new_hosts, and details recorded.
        assert!(!handler.check_server_key(&new_key).await.unwrap());
        let mismatch = handler.host_key_mismatch().expect("mismatch recorded");
        assert!(mismatch.presented_fingerprint.starts_with("SHA256:"));
        assert_eq!(mismatch.recorded_line, Some(1));
        assert_eq!(mismatch.recorded_keys.len(), 1);
        assert!(mismatch.recorded_keys[0].contains(
            old_key
                .to_openssh()
                .unwrap()
                .split_whitespace()
                .nth(1)
                .unwrap()
        ));
    }

    #[tokio::test]
    async fn check_server_key_accepts_unknown_host_when_configured() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("known_hosts");
        let key = PublicKey::from_openssh(
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAgI5+xgJHLjITXI95urvB6juN61OMze/HDj3PZH3RwS",
        )
        .unwrap();

        let mut strict = SshHandler::new(
            Arc::new(Mutex::new(KnownHosts::new())),
            "10.0.0.9".into(),
            22,
        )
        .with_known_hosts_path(path.clone());
        assert!(!strict.check_server_key(&key).await.unwrap());

        let mut accept_new = SshHandler::new(
            Arc::new(Mutex::new(KnownHosts::new())),
            "10.0.0.9".into(),
            22,
        )
        .with_accept_new_hosts(true)
        .with_known_hosts_path(path.clone());
        assert!(accept_new.check_server_key(&key).await.unwrap());
        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.contains("10.0.0.9 "));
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
