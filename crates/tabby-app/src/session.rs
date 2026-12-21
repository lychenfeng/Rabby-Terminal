use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::Result;
use russh::ChannelMsg;
use tabby_core::profile::{Profile, ProfileOptions};
use tabby_core::t;
use tabby_serial::{
    DataBitsConfig, FlowControlConfig, ParityConfig, SerialConfig, SerialSession, StopBitsConfig,
};
use tabby_ssh::sudo_password::{clear_paste_hint, paste_hint, SudoPasswordMiddleware};
use tabby_ssh::{KnownHosts, SshCredentials, SshSession};
use tabby_telnet::{TelnetConfig, TelnetSession};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

/// Commands sent from the UI thread to an SSH session worker.
pub enum SessionCommand {
    Input(Vec<u8>),
    Resize { cols: u16, rows: u16 },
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
}

impl SshLaunchConfig {
    pub fn from_profile(profile: &Profile) -> Option<Self> {
        let ProfileOptions::Ssh(ssh) = &profile.options else {
            return None;
        };
        let user = ssh
            .user
            .clone()
            .filter(|user| !user.trim().is_empty())
            .or_else(default_username)
            .unwrap_or_else(|| "root".to_string());
        Some(Self {
            host: ssh.host.clone(),
            port: ssh.port.unwrap_or(22),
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
        })
    }
}

/// Why establishing an SSH session failed.
pub(crate) enum SshConnectFailure {
    InvalidJumpHost(String),
    Other(String),
}

/// Establish an authenticated SSH session (optionally through a jump host),
/// resolving credentials from the launch config.
pub(crate) async fn connect_ssh_session(
    config: &SshLaunchConfig,
) -> Result<SshSession, SshConnectFailure> {
    let credentials =
        resolve_credentials(config).map_err(|error| SshConnectFailure::Other(error.to_string()))?;
    let known_hosts = Arc::new(Mutex::new(KnownHosts::new()));
    match config.jump_host.as_deref() {
        Some(spec) => match tabby_ssh::parse_jump_spec(spec) {
            Some(fields) => {
                let jump = tabby_ssh::JumpHost {
                    host: fields.host,
                    port: fields.port.unwrap_or(22),
                    user: fields
                        .user
                        .clone()
                        .or_else(default_username)
                        .unwrap_or_else(|| config.user.clone()),
                    credentials: credentials.clone(),
                };
                tabby_ssh::connect_via_jumps(
                    &[jump],
                    &config.host,
                    config.port,
                    &config.user,
                    credentials,
                    known_hosts,
                )
                .await
                .map_err(|error| SshConnectFailure::Other(format!("{error:#}")))
            }
            None => Err(SshConnectFailure::InvalidJumpHost(spec.to_string())),
        },
        None => SshSession::connect_accepting_new_hosts(
            &config.host,
            config.port,
            &config.user,
            credentials,
            known_hosts,
        )
        .await
        .map_err(|error| SshConnectFailure::Other(format!("{error:#}"))),
    }
}

/// Run an interactive SSH session on a dedicated thread with its own tokio
/// runtime; terminal output is forwarded to `output` and UI input arrives on
/// `commands`.
pub fn run_ssh_session(
    config: SshLaunchConfig,
    mut commands: UnboundedReceiver<SessionCommand>,
    output: UnboundedSender<Vec<u8>>,
) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            send_error(&output, &t!("session.error.ssh_runtime", error = error));
            return;
        }
    };

    runtime.block_on(async move {
        let mut session = match connect_ssh_session(&config).await {
            Ok(session) => session,
            Err(error) => {
                match error {
                    SshConnectFailure::InvalidJumpHost(spec) => {
                        send_error(&output, &t!("session.error.invalid_jump_host", spec = spec))
                    }
                    SshConnectFailure::Other(error) => {
                        send_error(&output, &t!("session.error.connect", error = error))
                    }
                }
                return;
            }
        };

        let mut shell = match session.open_shell(80, 24).await {
            Ok(shell) => shell,
            Err(error) => {
                send_error(
                    &output,
                    &t!("session.error.open_shell", error = format!("{error:#}")),
                );
                let _ = session.disconnect().await;
                return;
            }
        };

        // Remove the "connecting" status line printed before the handshake.
        let _ = output.send(b"\x1b[1A\r\x1b[2K".to_vec());

        let mut sudo_password =
            SudoPasswordMiddleware::new(config.user.clone(), config.password.clone());

        enum Event {
            Remote(Option<ChannelMsg>),
            Command(Option<SessionCommand>),
        }

        loop {
            let event = tokio::select! {
                message = shell.next_message() => Event::Remote(message),
                command = commands.recv() => Event::Command(command),
            };

            match event {
                Event::Remote(Some(ChannelMsg::Data { data })) => {
                    if !forward_remote_output(data.as_ref(), &mut sudo_password, &output) {
                        break;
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
                    let _ = output.send(
                        format!("\r\n\x1b[33m{}\x1b[0m\r\n", t!("session.status.ended"))
                            .into_bytes(),
                    );
                    break;
                }
                Event::Remote(_) => {}
                Event::Command(Some(SessionCommand::Input(bytes))) => {
                    let (to_terminal, to_session) = sudo_password.feed_from_terminal(&bytes);
                    if let Some(bytes) = to_terminal {
                        let _ = output.send(bytes);
                    }
                    let _ = shell.send_input(to_session).await;
                }
                Event::Command(Some(SessionCommand::Resize { cols, rows })) => {
                    let _ = shell.resize(cols as u32, rows as u32).await;
                }
                Event::Command(Some(SessionCommand::Shutdown)) | Event::Command(None) => {
                    sudo_password.reset();
                    let _ = shell.close().await;
                    let _ = session.disconnect().await;
                    break;
                }
            }
        }
    });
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
    output: UnboundedSender<Vec<u8>>,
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
        let _ = reader_output.send(bytes);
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
            SessionCommand::Resize { .. } => {}
            SessionCommand::Shutdown => break,
        }
    }
    session.stop_reader();
}

/// Run an interactive telnet session on a dedicated thread.
pub fn run_telnet_session(
    config: TelnetConfig,
    mut commands: UnboundedReceiver<SessionCommand>,
    output: UnboundedSender<Vec<u8>>,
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
        let _ = reader_output.send(bytes);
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
            SessionCommand::Shutdown => break,
        }
    }
    session.stop_reader();
}

fn forward_remote_output(
    data: &[u8],
    sudo_password: &mut SudoPasswordMiddleware,
    output: &UnboundedSender<Vec<u8>>,
) -> bool {
    let action = sudo_password.feed_from_session(data);
    if action.clear_hint && output.send(clear_paste_hint()).is_err() {
        return false;
    }
    if output.send(data.to_vec()).is_err() {
        return false;
    }
    if action.show_hint && output.send(paste_hint()).is_err() {
        return false;
    }
    true
}

fn send_error(output: &UnboundedSender<Vec<u8>>, message: &str) {
    let text = format!("\r\n\x1b[31m[SSH] {message}\x1b[0m\r\n");
    let _ = output.send(text.into_bytes());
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
    anyhow::bail!(t!("session.error.no_credentials"))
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
    use tabby_core::profile::Profile;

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
    fn launch_config_defaults_port_and_user() {
        let profile = Profile::new_ssh("Server".to_string(), "example.com".to_string());
        let config = SshLaunchConfig::from_profile(&profile).unwrap();
        assert_eq!(config.port, 22);
        assert!(!config.user.is_empty());
    }
}
