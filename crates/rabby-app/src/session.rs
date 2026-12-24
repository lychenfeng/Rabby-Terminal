use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::Result;
use rabby_core::profile::{Profile, ProfileOptions};
use rabby_core::t;
use rabby_serial::{
    DataBitsConfig, FlowControlConfig, ParityConfig, SerialConfig, SerialSession, StopBitsConfig,
};
use rabby_settings::config::SshSettings;
use rabby_ssh::sudo_password::{clear_paste_hint, paste_hint, SudoPasswordMiddleware};
use rabby_ssh::{
    AlgorithmPrefs, KnownHosts, ShellChannel, SshConnectError, SshConnectOptions, SshCredentials,
    SshSession,
};
use rabby_telnet::{TelnetConfig, TelnetSession};
use russh::ChannelMsg;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::sync::{watch, Mutex as AsyncMutex};

/// Runtime that owns the russh connection driver for sessions that can be
/// shared with cloned tabs. It outlives individual tab workers so closing the
/// original tab does not tear down the connection while clones still use it.
fn ssh_runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("rabby-ssh-conn")
            .enable_all()
            .build()
            .expect("failed to build SSH connection runtime")
    })
}

/// Commands sent from the UI thread to an SSH session worker.
pub enum SessionCommand {
    Input(Vec<u8>),
    Resize {
        cols: u16,
        rows: u16,
    },
    /// A password typed into the retry prompt after the server rejected the
    /// initial one.
    Password(String),
    /// The user answered the "host key changed" prompt.
    HostKeyDecision(bool),
    Shutdown,
}

/// Parameters needed to open an interactive SSH shell.
#[derive(Clone, Debug)]
pub struct SshLaunchConfig {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: Option<String>,
    pub private_key_path: Option<String>,
    pub passphrase: Option<String>,
    pub jump_host: Option<String>,
    /// Commands sent to the shell after login.
    pub login_script: Vec<String>,
    /// Local port-forward specs (`bind_port:target_host:target_port`).
    pub local_forwards: Vec<String>,
    /// Explicit `known_hosts` file from SSH settings (expanded `~`).
    pub known_hosts_path: Option<PathBuf>,
    /// Default private key from SSH settings, tried before auto-detection.
    pub default_private_key_path: Option<String>,
    /// Request zlib compression from SSH settings.
    pub compression: bool,
    /// Keepalive interval from SSH settings (0 disables).
    pub keepalive_interval_secs: Option<u64>,
    /// Inactivity timeout from SSH settings (0 disables).
    pub inactivity_timeout_secs: Option<u64>,
    /// Algorithm preferences from SSH settings.
    pub algorithms: Option<AlgorithmPrefs>,
    /// Forward the local SSH agent from SSH settings.
    pub agent_forward: bool,
}

impl SshLaunchConfig {
    #[allow(dead_code)]
    pub fn from_profile(profile: &Profile) -> Option<Self> {
        Self::from_profile_with_settings(profile, None)
    }

    /// Build the launch config from a profile, applying SSH settings for
    /// values the profile leaves unset.
    pub fn from_profile_with_settings(
        profile: &Profile,
        ssh_settings: Option<&SshSettings>,
    ) -> Option<Self> {
        let ProfileOptions::Ssh(ssh) = &profile.options else {
            return None;
        };
        let default_port = ssh_settings
            .map(|settings| settings.default_port)
            .filter(|port| *port > 0)
            .unwrap_or(22);
        let settings_user = ssh_settings.and_then(|settings| {
            let user = settings.default_username.trim();
            (!user.is_empty()).then(|| user.to_string())
        });
        let user = ssh
            .user
            .clone()
            .filter(|user| !user.trim().is_empty())
            .or(settings_user)
            .or_else(default_username)
            .unwrap_or_else(|| "root".to_string());
        let known_hosts_path = ssh_settings
            .map(|settings| settings.known_hosts_path.trim())
            .filter(|path| !path.is_empty())
            .map(expand_tilde)
            .map(PathBuf::from);
        let default_private_key_path = ssh_settings
            .map(|settings| settings.private_key_path.trim())
            .filter(|path| !path.is_empty())
            .map(str::to_string);
        Some(Self {
            host: ssh.host.clone(),
            port: ssh.port.unwrap_or(default_port),
            user,
            password: ssh.password.clone().filter(|password| !password.is_empty()),
            private_key_path: ssh
                .private_key_path
                .clone()
                .filter(|path| !path.trim().is_empty()),
            passphrase: ssh
                .private_key_passphrase
                .clone()
                .filter(|passphrase| !passphrase.is_empty()),
            jump_host: ssh.jump_host.clone().filter(|jump| !jump.trim().is_empty()),
            login_script: ssh
                .login_script
                .iter()
                .map(|command| command.trim().to_string())
                .filter(|command| !command.is_empty())
                .collect(),
            local_forwards: ssh
                .local_forwards
                .iter()
                .map(|spec| spec.trim().to_string())
                .filter(|spec| !spec.is_empty())
                .collect(),
            known_hosts_path,
            default_private_key_path,
            compression: ssh_settings.is_some_and(|settings| settings.compression),
            keepalive_interval_secs: ssh_settings.map(|settings| settings.keepalive_interval_secs),
            inactivity_timeout_secs: ssh_settings.map(|settings| settings.inactivity_timeout_secs),
            agent_forward: ssh_settings.is_some_and(|settings| settings.agent_forward),
            algorithms: ssh_settings.and_then(|settings| {
                let prefs = AlgorithmPrefs {
                    kex: settings.kex_algorithms.clone(),
                    cipher: settings.cipher_algorithms.clone(),
                    mac: settings.mac_algorithms.clone(),
                    host_key: settings.host_key_algorithms.clone(),
                };
                if prefs.kex.is_empty()
                    && prefs.cipher.is_empty()
                    && prefs.mac.is_empty()
                    && prefs.host_key.is_empty()
                {
                    None
                } else {
                    Some(prefs)
                }
            }),
        })
    }
}

/// Why establishing an SSH session failed.
#[derive(Debug)]
pub(crate) enum SshConnectFailure {
    InvalidJumpHost(String),
    /// The transport is up but the password was rejected. The open connection
    /// is kept so the user can retry on the same transport.
    PasswordRequired {
        error: SshConnectError,
        /// Password that was just tried (shown masked in the prompt).
        tried_password: Option<String>,
    },
    /// The server presented a host key that differs from known_hosts. The UI
    /// must ask before replacing the recorded key.
    HostKeyChanged {
        host: String,
        port: u16,
        mismatch: rabby_ssh::HostKeyMismatch,
    },
    Other(String),
}

/// Build the failure for a connect error, separating host key mismatches.
fn map_connect_error(host: &str, port: u16, error: SshConnectError) -> SshConnectFailure {
    let error = match error {
        SshConnectError::Other(error) => error,
        auth @ SshConnectError::Auth { .. } => {
            return SshConnectFailure::Other(format!("{:#}", auth.into_anyhow()));
        }
    };
    if let Some(mismatch) = rabby_ssh::host_key_mismatch_from_error(&error) {
        return SshConnectFailure::HostKeyChanged {
            host: host.to_string(),
            port,
            mismatch,
        };
    }
    SshConnectFailure::Other(format!("{error:#}"))
}

/// Establish an authenticated SSH session (optionally through a jump host),
/// resolving credentials from the launch config.
///
/// The connection driver is spawned on the shared SSH runtime so the session
/// survives the tab worker that created it and can be reused by cloned tabs.
pub(crate) async fn connect_ssh_session(
    config: &SshLaunchConfig,
) -> Result<SshSession, SshConnectFailure> {
    let config = config.clone();
    let task = ssh_runtime().spawn(async move { connect_ssh_session_inner(config).await });
    match task.await {
        Ok(result) => result,
        Err(_) => Err(SshConnectFailure::Other(
            "SSH connection worker was cancelled".to_string(),
        )),
    }
}

async fn connect_ssh_session_inner(
    config: SshLaunchConfig,
) -> Result<SshSession, SshConnectFailure> {
    let credentials = resolve_credentials(&config)
        .map_err(|error| SshConnectFailure::Other(error.to_string()))?;
    let known_hosts = Arc::new(Mutex::new(KnownHosts::new()));
    let remote_forwards = config
        .local_forwards
        .iter()
        .filter_map(|spec| rabby_ssh::parse_forward_spec(spec).ok())
        .filter(|forward| forward.direction == rabby_ssh::ForwardDirection::Remote)
        .collect();
    let options = SshConnectOptions {
        known_hosts_path: config.known_hosts_path.clone(),
        compression: config.compression,
        keepalive_interval_secs: config.keepalive_interval_secs,
        inactivity_timeout_secs: config.inactivity_timeout_secs,
        algorithms: config.algorithms.clone(),
        agent_forward: config.agent_forward,
        remote_forwards,
    };
    match config.jump_host.as_deref() {
        Some(spec) => {
            let jumps = parse_jump_chain(spec, &config, &credentials)?;
            rabby_ssh::connect_via_jumps_with_options(
                &jumps,
                &config.host,
                config.port,
                &config.user,
                credentials,
                known_hosts,
                &options,
            )
            .await
            .map_err(|error| SshConnectFailure::Other(format!("{error:#}")))
        }
        None => match SshSession::connect_accepting_new_hosts_with_options(
            &config.host,
            config.port,
            &config.user,
            credentials,
            known_hosts,
            &options,
        )
        .await
        {
            Ok(session) => Ok(session),
            Err(error @ SshConnectError::Auth { .. }) => {
                let tried_password = match &error {
                    SshConnectError::Auth { password, .. } => Some(password.clone()),
                    SshConnectError::Other(_) => None,
                };
                Err(SshConnectFailure::PasswordRequired {
                    error,
                    tried_password,
                })
            }
            Err(error) => Err(map_connect_error(&config.host, config.port, error)),
        },
    }
}

/// Parse a `[user@]host[:port][,...]` jump chain into [`rabby_ssh::JumpHost`]s.
fn parse_jump_chain(
    spec: &str,
    config: &SshLaunchConfig,
    credentials: &SshCredentials,
) -> std::result::Result<Vec<rabby_ssh::JumpHost>, SshConnectFailure> {
    let mut jumps = Vec::new();
    for part in spec.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let Some(fields) = rabby_ssh::parse_jump_spec(part) else {
            return Err(SshConnectFailure::InvalidJumpHost(part.to_string()));
        };
        jumps.push(rabby_ssh::JumpHost {
            host: fields.host,
            port: fields.port.unwrap_or(22),
            user: fields
                .user
                .or_else(default_username)
                .unwrap_or_else(|| config.user.clone()),
            credentials: credentials.clone(),
        });
    }
    if jumps.is_empty() {
        return Err(SshConnectFailure::InvalidJumpHost(spec.to_string()));
    }
    Ok(jumps)
}

impl SshConnectFailure {
    /// Human readable error text; used by non-interactive callers such as MCP.
    pub(crate) fn message(self) -> String {
        match self {
            SshConnectFailure::InvalidJumpHost(spec) => format!("invalid jump host `{spec}`"),
            SshConnectFailure::PasswordRequired { error, .. } => {
                format!("SSH connect failed: {:#}", error.into_anyhow())
            }
            SshConnectFailure::HostKeyChanged {
                host,
                port,
                mismatch,
            } => format!(
                "SSH connect failed: host key for {host}:{port} changed (presented {})",
                mismatch.presented_fingerprint
            ),
            SshConnectFailure::Other(error) => format!("SSH connect failed: {error}"),
        }
    }
}

/// Retry authentication on a connection whose password was rejected.
pub(crate) async fn retry_ssh_password(
    error: SshConnectError,
    password: &str,
) -> Result<SshSession, SshConnectFailure> {
    match SshSession::retry_password(error, password).await {
        Ok(session) => Ok(session),
        Err(error @ SshConnectError::Auth { .. }) => {
            let tried_password = match &error {
                SshConnectError::Auth { password, .. } => Some(password.clone()),
                SshConnectError::Other(_) => None,
            };
            Err(SshConnectFailure::PasswordRequired {
                error,
                tried_password,
            })
        }
        Err(error) => Err(SshConnectFailure::Other(format!(
            "{:#}",
            error.into_anyhow()
        ))),
    }
}

/// Messages emitted by an SSH session worker to the UI.
pub enum SessionOutput {
    /// Terminal bytes to display.
    Data(Vec<u8>),
    /// The server rejected the password; the UI should ask for a new one.
    PasswordRequest {
        user: String,
        host: String,
        port: u16,
        /// Password that was just tried, or `None` if not known.
        tried_password: Option<String>,
    },
    /// The server's host key differs from known_hosts; the UI must ask the
    /// user whether to replace the recorded key.
    HostKeyChanged {
        host: String,
        port: u16,
        mismatch: rabby_ssh::HostKeyMismatch,
    },
}

/// Parse an OpenSSH public key line back into a `PublicKey` (used to record
/// the key the user explicitly accepted).
fn parse_host_key(openssh: &str) -> Result<russh::keys::PublicKey> {
    rabby_ssh::parse_openssh_public_key(openssh)
}

/// Replace the recorded host key after the user confirmed the change.
pub(crate) fn accept_changed_host_key(
    config: &SshLaunchConfig,
    host: &str,
    port: u16,
    presented_key: &str,
) -> Result<()> {
    let key = parse_host_key(presented_key)?;
    match &config.known_hosts_path {
        Some(path) => {
            rabby_ssh::replace_known_host_key_at(path, host, port, &key)?;
        }
        None => {
            rabby_ssh::replace_known_host_key(host, port, &key)?;
        }
    }
    Ok(())
}

#[derive(Clone, Debug)]
enum SharedSshState {
    Pending,
    Ready,
    Failed(String),
    Closed,
}

/// An authenticated SSH connection that can back several terminal tabs.
///
/// The owning tab publishes the connection once authenticated; cloned tabs
/// wait for it and open additional shell channels on the same transport
/// instead of reconnecting.
pub struct SharedSshConnection {
    session: AsyncMutex<Option<SshSession>>,
    state_tx: watch::Sender<SharedSshState>,
}

impl SharedSshConnection {
    pub fn new() -> Self {
        let (state_tx, _) = watch::channel(SharedSshState::Pending);
        Self {
            session: AsyncMutex::new(None),
            state_tx,
        }
    }

    async fn publish(&self, session: SshSession) {
        *self.session.lock().await = Some(session);
        // `send` fails without receivers; clones may subscribe after we publish.
        self.state_tx.send_replace(SharedSshState::Ready);
    }

    pub(crate) fn fail(&self, message: String) {
        self.state_tx.send_replace(SharedSshState::Failed(message));
    }

    async fn wait_ready(&self) -> Result<()> {
        let mut state_rx = self.state_tx.subscribe();
        loop {
            let state = state_rx.borrow_and_update().clone();
            match state {
                SharedSshState::Pending => {
                    if state_rx.changed().await.is_err() {
                        anyhow::bail!("{}", t!("session.error.reuse_unavailable"));
                    }
                }
                SharedSshState::Ready => return Ok(()),
                SharedSshState::Failed(message) => anyhow::bail!("{message}"),
                SharedSshState::Closed => anyhow::bail!(t!("session.error.reuse_unavailable")),
            }
        }
    }

    async fn open_shell(&self, cols: u32, rows: u32) -> Result<ShellChannel> {
        self.wait_ready().await?;
        let mut guard = self.session.lock().await;
        let Some(session) = guard.as_mut() else {
            anyhow::bail!("{}", t!("session.error.reuse_unavailable"));
        };
        session.open_shell(cols, rows).await
    }

    async fn start_forward(
        &self,
        forward: rabby_ssh::PortForward,
    ) -> Result<rabby_ssh::ForwardSession> {
        self.wait_ready().await?;
        let guard = self.session.lock().await;
        let Some(session) = guard.as_ref() else {
            anyhow::bail!("{}", t!("session.error.reuse_unavailable"));
        };
        session.start_forward(forward).await
    }

    /// Open an SFTP subsystem channel on the shared connection.
    pub(crate) async fn open_sftp(&self) -> Result<rabby_ssh::SftpClient> {
        self.wait_ready().await?;
        let mut guard = self.session.lock().await;
        let Some(session) = guard.as_mut() else {
            anyhow::bail!("{}", t!("session.error.reuse_unavailable"));
        };
        session.open_sftp().await
    }
}

impl Default for SharedSshConnection {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for SharedSshConnection {
    fn drop(&mut self) {
        self.state_tx.send_replace(SharedSshState::Closed);
        if let Some(mut session) = self.session.get_mut().take() {
            ssh_runtime().spawn(async move {
                let _ = session.disconnect().await;
            });
        }
    }
}

/// Run an interactive SSH session on a dedicated thread with its own tokio
/// runtime; terminal output is forwarded to `output` and UI input arrives on
/// `commands`.
///
/// When `reuse_only` is false this worker establishes the connection and
/// publishes it on `shared` for cloned tabs to reuse. When true it attaches to
/// the connection already owned by another tab and only opens a new shell
/// channel.
pub fn run_ssh_session(
    config: SshLaunchConfig,
    shared: Arc<SharedSshConnection>,
    reuse_only: bool,
    mut commands: UnboundedReceiver<SessionCommand>,
    output: UnboundedSender<SessionOutput>,
) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            shared.fail(t!("session.error.reuse_unavailable").to_string());
            send_error(&output, &t!("session.error.ssh_runtime", error = error));
            return;
        }
    };

    runtime.block_on(async move {
        let mut password = config.password.clone();
        if !reuse_only {
            let session = match connect_ssh_session(&config).await {
                Ok(session) => session,
                Err(failure) => match handle_auth_failure(
                    failure,
                    &config,
                    &mut password,
                    &mut commands,
                    &output,
                )
                .await
                {
                    Some(session) => session,
                    None => {
                        shared.fail(t!("session.error.reuse_unavailable").to_string());
                        return;
                    }
                },
            };
            shared.publish(session).await;
        }

        let mut shell = match shared.open_shell(80, 24).await {
            Ok(shell) => shell,
            Err(error) => {
                send_error(
                    &output,
                    &t!("session.error.open_shell", error = format!("{error:#}")),
                );
                return;
            }
        };

        // Remove the "connecting" status line printed before the handshake.
        let _ = output.send(SessionOutput::Data(b"\x1b[1A\r\x1b[2K".to_vec()));

        let mut _active_forwards = Vec::new();
        if !reuse_only {
            for spec in &config.local_forwards {
                let result = match rabby_ssh::parse_forward_spec(spec) {
                    Ok(forward) if forward.direction == rabby_ssh::ForwardDirection::Remote => {
                        // Remote forwards are requested while connecting.
                        continue;
                    }
                    Ok(forward) => shared.start_forward(forward).await,
                    Err(error) => Err(error),
                };
                match result {
                    Ok(forward) => _active_forwards.push(forward),
                    Err(error) => send_error(
                        &output,
                        &t!(
                            "session.error.local_forward",
                            spec = spec,
                            error = format!("{error:#}")
                        ),
                    ),
                }
            }
        }

        let mut login_commands = config.login_script.iter();
        let mut login_next_deadline = (!config.login_script.is_empty())
            .then(|| tokio::time::Instant::now() + std::time::Duration::from_millis(300));

        let mut sudo_password = SudoPasswordMiddleware::new(config.user.clone(), password.clone());

        enum Event {
            Remote(Option<ChannelMsg>),
            Command(Option<SessionCommand>),
            Login,
        }

        loop {
            let event = tokio::select! {
                message = shell.next_message() => Event::Remote(message),
                command = commands.recv() => Event::Command(command),
                _ = async {
                    match login_next_deadline {
                        Some(deadline) => tokio::time::sleep_until(deadline).await,
                        None => std::future::pending().await,
                    }
                }, if login_next_deadline.is_some() => Event::Login,
            };

            match event {
                Event::Remote(Some(ChannelMsg::Data { data })) => {
                    if !forward_remote_output(data.as_ref(), &mut sudo_password, &output) {
                        break;
                    }
                }
                Event::Login => {
                    if let Some(command) = login_commands.next() {
                        let mut bytes = command.as_bytes().to_vec();
                        bytes.push(b'\n');
                        if let Err(error) = shell.send_input(bytes).await {
                            send_error(
                                &output,
                                &t!("session.error.login_script", error = format!("{error:#}")),
                            );
                        }
                        login_next_deadline = Some(
                            tokio::time::Instant::now() + std::time::Duration::from_millis(300),
                        );
                    } else {
                        login_next_deadline = None;
                    }
                }
                Event::Remote(Some(ChannelMsg::ExtendedData { data, ext })) => {
                    if ext == 1
                        && !forward_remote_output(data.as_ref(), &mut sudo_password, &output)
                    {
                        break;
                    }
                }
                Event::Remote(Some(ChannelMsg::Eof))
                | Event::Remote(Some(ChannelMsg::Close))
                | Event::Remote(None) => {
                    let _ = output.send(SessionOutput::Data(
                        format!("\r\n\x1b[33m{}\x1b[0m\r\n", t!("session.status.ended"))
                            .into_bytes(),
                    ));
                    break;
                }
                Event::Remote(_) => {}
                Event::Command(Some(SessionCommand::Input(bytes))) => {
                    let (to_terminal, to_session) = sudo_password.feed_from_terminal(&bytes);
                    if let Some(bytes) = to_terminal {
                        let _ = output.send(SessionOutput::Data(bytes));
                    }
                    let _ = shell.send_input(to_session).await;
                }
                Event::Command(Some(SessionCommand::Resize { cols, rows })) => {
                    let _ = shell.resize(cols as u32, rows as u32).await;
                }
                Event::Command(Some(SessionCommand::Shutdown)) | Event::Command(None) => {
                    sudo_password.reset();
                    let _ = shell.close().await;
                    break;
                }
                Event::Command(Some(_)) => {}
            }
        }
    });
}

/// Handle a failed connect attempt. Password rejections put the session
/// worker into an interactive prompt loop driven by `SessionCommand::Password`.
async fn handle_auth_failure(
    failure: SshConnectFailure,
    config: &SshLaunchConfig,
    password: &mut Option<String>,
    commands: &mut UnboundedReceiver<SessionCommand>,
    output: &UnboundedSender<SessionOutput>,
) -> Option<SshSession> {
    let user = config.user.as_str();
    let host = config.host.as_str();
    let port = config.port;
    let mut current = failure;
    loop {
        match current {
            SshConnectFailure::PasswordRequired {
                error,
                tried_password,
            } => {
                let _ = output.send(SessionOutput::PasswordRequest {
                    user: user.to_string(),
                    host: host.to_string(),
                    port,
                    tried_password,
                });
                loop {
                    match commands.recv().await {
                        Some(SessionCommand::Password(next)) => {
                            *password = Some(next.clone());
                            match retry_ssh_password(error, &next).await {
                                Ok(session) => return Some(session),
                                Err(next_failure) => {
                                    current = next_failure;
                                    break;
                                }
                            }
                        }
                        Some(SessionCommand::Shutdown) | None => return None,
                        Some(_) => {}
                    }
                }
            }
            SshConnectFailure::HostKeyChanged {
                host: hk_host,
                port: hk_port,
                mismatch,
            } => {
                let _ = output.send(SessionOutput::HostKeyChanged {
                    host: hk_host.clone(),
                    port: hk_port,
                    mismatch: mismatch.clone(),
                });
                loop {
                    match commands.recv().await {
                        Some(SessionCommand::HostKeyDecision(accept)) => {
                            if accept {
                                match accept_changed_host_key(
                                    config,
                                    &hk_host,
                                    hk_port,
                                    &mismatch.presented_key,
                                ) {
                                    Ok(_) => match connect_ssh_session(config).await {
                                        Ok(session) => return Some(session),
                                        Err(next_failure) => {
                                            current = next_failure;
                                            break;
                                        }
                                    },
                                    Err(error) => {
                                        send_error(
                                            output,
                                            &t!(
                                                "session.error.connect",
                                                error = format!("{error:#}")
                                            ),
                                        );
                                        return None;
                                    }
                                }
                            } else {
                                send_error(
                                    output,
                                    &t!(
                                        "session.error.host_key_rejected",
                                        host = hk_host,
                                        port = hk_port
                                    ),
                                );
                                return None;
                            }
                        }
                        Some(SessionCommand::Shutdown) | None => return None,
                        Some(_) => {}
                    }
                }
            }
            SshConnectFailure::InvalidJumpHost(spec) => {
                send_error(output, &t!("session.error.invalid_jump_host", spec = spec));
                return None;
            }
            SshConnectFailure::Other(error) => {
                send_error(output, &t!("session.error.connect", error = error));
                return None;
            }
        }
    }
}

/// Build a serial session config from a profile's serial options.
pub fn serial_config_from_profile(profile: &Profile) -> Option<SerialConfig> {
    let ProfileOptions::Serial(serial) = &profile.options else {
        return None;
    };
    let data_bits = match serial.data_bits.unwrap_or(8) {
        5 => DataBitsConfig::Five,
        6 => DataBitsConfig::Six,
        7 => DataBitsConfig::Seven,
        _ => DataBitsConfig::Eight,
    };
    let stop_bits = match serial.stop_bits.unwrap_or(1) {
        2 => StopBitsConfig::Two,
        _ => StopBitsConfig::One,
    };
    let parity = match serial
        .parity
        .as_deref()
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("odd") => ParityConfig::Odd,
        Some("even") => ParityConfig::Even,
        _ => ParityConfig::None,
    };
    let flow_control = match serial
        .flow_control
        .as_deref()
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("hardware") => FlowControlConfig::Hardware,
        Some("software") => FlowControlConfig::Software,
        _ => FlowControlConfig::None,
    };
    Some(SerialConfig {
        port_name: serial.port.clone(),
        baud_rate: serial.baud_rate,
        data_bits,
        parity,
        stop_bits,
        flow_control,
    })
}

/// Build a telnet session config from a profile's telnet options.
pub fn telnet_config_from_profile(profile: &Profile) -> Option<TelnetConfig> {
    let ProfileOptions::Telnet(telnet) = &profile.options else {
        return None;
    };
    Some(TelnetConfig {
        host: telnet.host.clone(),
        port: telnet.port.unwrap_or(23),
    })
}

/// Run an interactive serial session on a dedicated thread.
pub fn run_serial_session(
    config: SerialConfig,
    mut commands: UnboundedReceiver<SessionCommand>,
    output: UnboundedSender<SessionOutput>,
) {
    let mut session = match SerialSession::open(config.clone()) {
        Ok(session) => session,
        Err(error) => {
            send_error(
                &output,
                &t!("session.error.serial_open", error = format!("{error:#}")),
            );
            return;
        }
    };
    let reader_output = output.clone();
    if let Err(error) = session.start_reader(move |bytes| {
        let _ = reader_output.send(SessionOutput::Data(bytes));
    }) {
        send_error(&output, &format!("{error:#}"));
        return;
    }

    while let Some(command) = commands.blocking_recv() {
        match command {
            SessionCommand::Input(bytes) => {
                if let Err(error) = session.write(&bytes) {
                    send_error(
                        &output,
                        &t!("session.error.serial_write", error = format!("{error:#}")),
                    );
                }
            }
            SessionCommand::Resize { .. }
            | SessionCommand::Password(_)
            | SessionCommand::HostKeyDecision(_) => {}
            SessionCommand::Shutdown => break,
        }
    }
    session.stop_reader();
}

/// Run an interactive telnet session on a dedicated thread.
pub fn run_telnet_session(
    config: TelnetConfig,
    mut commands: UnboundedReceiver<SessionCommand>,
    output: UnboundedSender<SessionOutput>,
) {
    let mut session = match TelnetSession::connect(config) {
        Ok(session) => session,
        Err(error) => {
            send_error(
                &output,
                &t!("session.error.telnet_connect", error = format!("{error:#}")),
            );
            return;
        }
    };
    let reader_output = output.clone();
    if let Err(error) = session.start_reader(move |bytes| {
        let _ = reader_output.send(SessionOutput::Data(bytes));
    }) {
        send_error(&output, &format!("{error:#}"));
        return;
    }

    while let Some(command) = commands.blocking_recv() {
        match command {
            SessionCommand::Input(bytes) => {
                if let Err(error) = session.write(&bytes) {
                    send_error(
                        &output,
                        &t!("session.error.telnet_write", error = format!("{error:#}")),
                    );
                }
            }
            SessionCommand::Resize { cols, rows } => {
                // Telnet NAWS negotiation is not implemented; resize is a no-op.
                let _ = (cols, rows);
            }
            SessionCommand::Password(_) | SessionCommand::HostKeyDecision(_) => {}
            SessionCommand::Shutdown => break,
        }
    }
    session.stop_reader();
}

fn forward_remote_output(
    data: &[u8],
    sudo_password: &mut SudoPasswordMiddleware,
    output: &UnboundedSender<SessionOutput>,
) -> bool {
    let action = sudo_password.feed_from_session(data);
    if action.clear_hint
        && output
            .send(SessionOutput::Data(clear_paste_hint()))
            .is_err()
    {
        return false;
    }
    if output.send(SessionOutput::Data(data.to_vec())).is_err() {
        return false;
    }
    if action.show_hint && output.send(SessionOutput::Data(paste_hint())).is_err() {
        return false;
    }
    true
}

fn send_error(output: &UnboundedSender<SessionOutput>, message: &str) {
    let text = format!("\r\n\x1b[31m[SSH] {message}\x1b[0m\r\n");
    let _ = output.send(SessionOutput::Data(text.into_bytes()));
}

pub(crate) fn resolve_credentials(config: &SshLaunchConfig) -> Result<SshCredentials> {
    if let Some(key_path) = &config.private_key_path {
        return Ok(SshCredentials::PublicKey {
            key_path: expand_tilde(key_path),
            passphrase: config.passphrase.clone(),
        });
    }
    if let Some(password) = &config.password {
        return Ok(SshCredentials::Password(password.clone()));
    }
    if let Some(default_key) = &config.default_private_key_path {
        let path = PathBuf::from(expand_tilde(default_key));
        if path.is_file() {
            return Ok(SshCredentials::PublicKey {
                key_path: path.to_string_lossy().into_owned(),
                passphrase: None,
            });
        }
    }
    if agent_available() {
        return Ok(SshCredentials::Agent);
    }
    if let Some(home) = home_dir() {
        for name in ["id_ed25519", "id_ecdsa", "id_rsa"] {
            let path = home.join(".ssh").join(name);
            if path.is_file() {
                return Ok(SshCredentials::PublicKey {
                    key_path: path.to_string_lossy().into_owned(),
                    passphrase: None,
                });
            }
        }
    }
    if cfg!(windows) {
        return Ok(SshCredentials::Agent);
    }
    anyhow::bail!(t!("session.error.no_credentials"))
}

fn agent_available() -> bool {
    #[cfg(unix)]
    {
        std::env::var_os("SSH_AUTH_SOCK").is_some_and(|value| !value.is_empty())
    }
    #[cfg(not(unix))]
    {
        false
    }
}

pub(crate) fn expand_tilde(path: &str) -> String {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = home_dir() {
            return home.join(rest).to_string_lossy().into_owned();
        }
    }
    path.to_string()
}

pub(crate) fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn default_username() -> Option<String> {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .ok()
        .filter(|user| !user.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rabby_core::profile::Profile;

    #[test]
    fn launch_config_uses_profile_fields() {
        let mut profile = Profile::new_ssh("Server".to_string(), "example.com".to_string());
        if let ProfileOptions::Ssh(ref mut ssh) = profile.options {
            ssh.user = Some("alice".to_string());
            ssh.port = Some(2222);
            ssh.password = Some("secret".to_string());
        }
        let config = SshLaunchConfig::from_profile(&profile).unwrap();
        assert_eq!(config.host, "example.com");
        assert_eq!(config.port, 2222);
        assert_eq!(config.user, "alice");
        assert_eq!(config.password.as_deref(), Some("secret"));
        assert!(config.private_key_path.is_none());
        assert!(config.passphrase.is_none());
    }

    #[test]
    fn launch_config_carries_private_key_passphrase() {
        let mut profile = Profile::new_ssh("Server".to_string(), "example.com".to_string());
        if let ProfileOptions::Ssh(ref mut ssh) = profile.options {
            ssh.private_key_path = Some("~/.ssh/id_ed25519".to_string());
            ssh.private_key_passphrase = Some("key-pass".to_string());
        }
        let config = SshLaunchConfig::from_profile(&profile).unwrap();
        assert_eq!(
            config.private_key_path.as_deref(),
            Some("~/.ssh/id_ed25519")
        );
        assert_eq!(config.passphrase.as_deref(), Some("key-pass"));
    }

    #[test]
    fn launch_config_returns_none_for_local_profile() {
        let profile = Profile::new_local("Local".to_string());
        assert!(SshLaunchConfig::from_profile(&profile).is_none());
    }

    #[test]
    fn launch_config_applies_ssh_settings() {
        let profile = Profile::new_ssh("Server".to_string(), "example.com".to_string());
        let settings = SshSettings {
            default_port: 2200,
            default_username: "bob".to_string(),
            known_hosts_path: "~/.ssh/other_hosts".to_string(),
            private_key_path: "~/.ssh/custom_key".to_string(),
            compression: true,
            keepalive_interval_secs: 45,
            inactivity_timeout_secs: 600,
            kex_algorithms: vec!["curve25519-sha256".to_string()],
            cipher_algorithms: vec!["aes256-gcm@openssh.com".to_string()],
            mac_algorithms: Vec::new(),
            host_key_algorithms: vec!["ssh-ed25519".to_string()],
            agent_forward: true,
        };
        let config =
            SshLaunchConfig::from_profile_with_settings(&profile, Some(&settings)).unwrap();
        assert_eq!(config.port, 2200);
        assert_eq!(config.user, "bob");
        assert!(config
            .known_hosts_path
            .as_ref()
            .is_some_and(|path| path.ends_with("other_hosts")));
        assert_eq!(
            config.default_private_key_path.as_deref(),
            Some("~/.ssh/custom_key")
        );
        assert!(config.compression);
        assert_eq!(config.keepalive_interval_secs, Some(45));
        assert_eq!(config.inactivity_timeout_secs, Some(600));
        let algorithms = config.algorithms.expect("algorithm preferences");
        assert_eq!(algorithms.kex, vec!["curve25519-sha256"]);
        assert_eq!(algorithms.cipher, vec!["aes256-gcm@openssh.com"]);
        assert_eq!(algorithms.host_key, vec!["ssh-ed25519"]);
        assert!(config.agent_forward);
    }

    #[test]
    fn launch_config_profile_values_override_ssh_settings() {
        let mut profile = Profile::new_ssh("Server".to_string(), "example.com".to_string());
        if let ProfileOptions::Ssh(ref mut ssh) = profile.options {
            ssh.port = Some(2222);
            ssh.user = Some("alice".to_string());
        }
        let settings = SshSettings {
            default_port: 2200,
            default_username: "bob".to_string(),
            ..Default::default()
        };
        let config =
            SshLaunchConfig::from_profile_with_settings(&profile, Some(&settings)).unwrap();
        assert_eq!(config.port, 2222);
        assert_eq!(config.user, "alice");
        assert!(!config.compression);
    }

    #[test]
    fn launch_config_carries_local_forwards() {
        let mut profile = Profile::new_ssh("Server".to_string(), "example.com".to_string());
        if let ProfileOptions::Ssh(ref mut ssh) = profile.options {
            ssh.local_forwards = vec![
                "8080:localhost:80".to_string(),
                "  ".to_string(),
                "15432:db:5432".to_string(),
            ];
        }
        let config = SshLaunchConfig::from_profile(&profile).unwrap();
        assert_eq!(
            config.local_forwards,
            vec!["8080:localhost:80", "15432:db:5432"]
        );
    }

    #[test]
    fn launch_config_carries_login_script() {
        let mut profile = Profile::new_ssh("Server".to_string(), "example.com".to_string());
        if let ProfileOptions::Ssh(ref mut ssh) = profile.options {
            ssh.login_script = vec![
                "cd /srv/app".to_string(),
                "   ".to_string(),
                "ls -la".to_string(),
            ];
        }
        let config = SshLaunchConfig::from_profile(&profile).unwrap();
        assert_eq!(config.login_script, vec!["cd /srv/app", "ls -la"]);
    }

    #[test]
    fn jump_chain_parses_multiple_hops() {
        let mut profile = Profile::new_ssh("Server".to_string(), "target".to_string());
        if let ProfileOptions::Ssh(ref mut ssh) = profile.options {
            ssh.user = Some("targetuser".to_string());
        }
        let config = SshLaunchConfig::from_profile(&profile).unwrap();
        let credentials = SshCredentials::Password("pw".to_string());
        let jumps = parse_jump_chain("alice@a.example:2200,bob@b.example", &config, &credentials)
            .expect("valid chain");
        assert_eq!(jumps.len(), 2);
        assert_eq!(jumps[0].host, "a.example");
        assert_eq!(jumps[0].port, 2200);
        assert_eq!(jumps[0].user, "alice");
        assert_eq!(jumps[1].host, "b.example");
        assert_eq!(jumps[1].port, 22);
        assert_eq!(jumps[1].user, "bob");
    }

    #[test]
    fn jump_chain_rejects_empty_chain() {
        let profile = Profile::new_ssh("Server".to_string(), "target".to_string());
        let config = SshLaunchConfig::from_profile(&profile).unwrap();
        let credentials = SshCredentials::Password("pw".to_string());
        let result = parse_jump_chain(" , ", &config, &credentials);
        assert!(matches!(
            result,
            Err(SshConnectFailure::InvalidJumpHost(spec)) if spec == " , "
        ));
    }

    #[test]
    fn launch_config_defaults_port_and_user() {
        let profile = Profile::new_ssh("Server".to_string(), "example.com".to_string());
        let config = SshLaunchConfig::from_profile(&profile).unwrap();
        assert_eq!(config.port, 22);
        assert!(!config.user.is_empty());
    }

    #[tokio::test]
    async fn host_key_mismatch_becomes_host_key_changed_failure() {
        // A host key mismatch tucked inside the transport error must surface
        // as `HostKeyChanged` with both keys, not a generic connect error.
        let mismatch = rabby_ssh::HostKeyMismatch {
            presented_key: "ssh-ed25519 AAAAnew".to_string(),
            presented_fingerprint: "SHA256:new".to_string(),
            recorded_keys: vec!["ssh-ed25519 AAAAold".to_string()],
            recorded_line: Some(3),
        };
        let error = rabby_ssh::HostKeyError {
            mismatch: Some(mismatch.clone()),
            source: anyhow::anyhow!("transport error"),
        };
        let failure = map_connect_error(
            "10.0.0.5",
            2233,
            SshConnectError::Other(anyhow::Error::new(error)),
        );
        match failure {
            SshConnectFailure::HostKeyChanged {
                host,
                port,
                mismatch: got,
            } => {
                assert_eq!(host, "10.0.0.5");
                assert_eq!(port, 2233);
                assert_eq!(got, mismatch);
            }
            other => panic!("expected HostKeyChanged, got success={}", other.message()),
        }
    }

    #[tokio::test]
    async fn shared_connection_reports_failure_to_waiting_clone() {
        let shared = Arc::new(SharedSshConnection::new());
        let waiter = {
            let shared = shared.clone();
            tokio::spawn(async move { shared.open_shell(80, 24).await })
        };
        tokio::task::yield_now().await;
        shared.fail("connection failed".to_string());
        let error = waiter
            .await
            .expect("waiting task should not panic")
            .err()
            .expect("clone should fail when the owner fails")
            .to_string();
        assert!(error.contains("connection failed"), "{error}");
    }

    #[tokio::test]
    async fn shared_connection_reports_state_set_before_any_waiter() {
        let shared = Arc::new(SharedSshConnection::new());
        // Owner fails before any clone has subscribed; a later clone must still
        // observe the failure instead of waiting forever for a state change.
        shared.fail("connection failed".to_string());
        let error =
            tokio::time::timeout(std::time::Duration::from_secs(1), shared.open_shell(80, 24))
                .await
                .expect("clone should not hang")
                .err()
                .expect("clone should fail when the owner failed")
                .to_string();
        assert!(error.contains("connection failed"), "{error}");
    }

    #[test]
    fn other_connect_errors_stay_generic() {
        let failure = map_connect_error(
            "10.0.0.6",
            22,
            SshConnectError::Other(anyhow::anyhow!("connection refused")),
        );
        match failure {
            SshConnectFailure::Other(message) => assert!(message.contains("connection refused")),
            _ => panic!("expected generic failure"),
        }
    }
}
