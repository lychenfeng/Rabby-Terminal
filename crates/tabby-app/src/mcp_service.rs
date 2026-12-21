//! Bridges the embedded MCP server (`tabby-mcp`) to the GPUI application.
//!
//! The MCP server runs on its own thread/runtime. Everything that touches a
//! GPUI entity is forwarded through an unbounded channel to a foreground task
//! on the UI thread; `run_command` executes locally (or over a fresh SSH exec
//! channel) on blocking worker threads without touching the UI.

use std::sync::Arc;
use std::time::Duration;

use tabby_core::profile::{Profile, ProfileOptions};
use tabby_mcp::backend::{BoxFuture, ExecResult, McpBackend, ProfileInfo, TabInfo};
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::oneshot;

use crate::session::SshLaunchConfig;

/// Keychain account name under which the MCP bearer token is stored.
pub const MCP_TOKEN_ACCOUNT: &str = "mcp-token";

/// Status of the embedded MCP server, surfaced in the MCP settings section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpServerStatus {
    Disabled,
    Running { endpoint: String },
    Error { message: String },
}

/// Requests sent from the MCP server thread to the GPUI foreground task.
pub enum McpUiRequest {
    ListTabs(oneshot::Sender<Result<Vec<TabInfo>, String>>),
    GetScreen {
        tab_id: Option<String>,
        max_lines: Option<usize>,
        include_scrollback: bool,
        reply: oneshot::Sender<Result<String, String>>,
    },
    OpenLocalTab(oneshot::Sender<Result<TabInfo, String>>),
    OpenProfile(String, oneshot::Sender<Result<TabInfo, String>>),
    SelectTab(String, oneshot::Sender<Result<(), String>>),
    CloseTab(String, oneshot::Sender<Result<(), String>>),
    ListProfiles(oneshot::Sender<Result<Vec<ProfileInfo>, String>>),
    SshLaunch(String, oneshot::Sender<Option<SshLaunchConfig>>),
}

/// `McpBackend` implementation that forwards UI work to the GPUI thread.
#[derive(Clone)]
pub struct UiBackend {
    ui_tx: UnboundedSender<McpUiRequest>,
}

impl UiBackend {
    pub fn new(ui_tx: UnboundedSender<McpUiRequest>) -> Self {
        Self { ui_tx }
    }

    async fn request<T, F>(&self, build: F) -> Result<T, String>
    where
        F: FnOnce(oneshot::Sender<Result<T, String>>) -> McpUiRequest,
    {
        let (tx, rx) = oneshot::channel();
        self.ui_tx
            .send(build(tx))
            .map_err(|_| "UI thread is not responding".to_string())?;
        rx.await
            .map_err(|_| "UI thread dropped the request".to_string())?
    }

    async fn ssh_launch(&self, tab_id: String) -> Option<SshLaunchConfig> {
        let (tx, rx) = oneshot::channel();
        if self
            .ui_tx
            .send(McpUiRequest::SshLaunch(tab_id, tx))
            .is_err()
        {
            return None;
        }
        rx.await.ok().flatten()
    }
}

impl McpBackend for UiBackend {
    fn list_tabs(&self) -> BoxFuture<'_, Result<Vec<TabInfo>, String>> {
        Box::pin(async move { self.request(McpUiRequest::ListTabs).await })
    }

    fn get_screen(
        &self,
        tab_id: Option<String>,
        max_lines: Option<usize>,
        include_scrollback: bool,
    ) -> BoxFuture<'_, Result<String, String>> {
        Box::pin(async move {
            self.request(|reply| McpUiRequest::GetScreen {
                tab_id,
                max_lines,
                include_scrollback,
                reply,
            })
            .await
        })
    }

    fn open_local_tab(&self) -> BoxFuture<'_, Result<TabInfo, String>> {
        Box::pin(async move { self.request(McpUiRequest::OpenLocalTab).await })
    }

    fn open_profile(&self, id_or_name: String) -> BoxFuture<'_, Result<TabInfo, String>> {
        Box::pin(async move {
            self.request(|reply| McpUiRequest::OpenProfile(id_or_name, reply))
                .await
        })
    }

    fn select_tab(&self, tab_id: String) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            self.request(|reply| McpUiRequest::SelectTab(tab_id, reply))
                .await
        })
    }

    fn close_tab(&self, tab_id: String) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            self.request(|reply| McpUiRequest::CloseTab(tab_id, reply))
                .await
        })
    }

    fn list_profiles(&self) -> BoxFuture<'_, Result<Vec<ProfileInfo>, String>> {
        Box::pin(async move { self.request(McpUiRequest::ListProfiles).await })
    }

    fn run_command(
        &self,
        tab_id: Option<String>,
        command: String,
        cwd: Option<String>,
        timeout_ms: u64,
    ) -> BoxFuture<'_, Result<ExecResult, String>> {
        Box::pin(async move {
            let timeout = Duration::from_millis(timeout_ms.clamp(1, 600_000));
            let launch = match tab_id.as_deref() {
                Some(id) if !id.trim().is_empty() => self.ssh_launch(id.trim().to_string()).await,
                _ => None,
            };
            match launch {
                Some(launch) => run_ssh_command(launch, command, timeout).await,
                None => {
                    let output = tabby_mcp::exec_local(&command, cwd.as_deref(), timeout).await?;
                    Ok(ExecResult {
                        stdout: output.stdout,
                        stderr: output.stderr,
                        exit_code: output.exit_code,
                        signal: output.signal,
                        timed_out: output.timed_out,
                        truncated: output.truncated,
                        error: None,
                    })
                }
            }
        })
    }
}

/// Connect to the SSH target described by `launch`, run `command` through an
/// exec channel, and return its exact stdout/stderr/exit code.
///
/// Runs on a dedicated blocking thread so the MCP runtime stays responsive.
async fn run_ssh_command(
    launch: SshLaunchConfig,
    command: String,
    timeout: Duration,
) -> Result<ExecResult, String> {
    let (tx, rx) = oneshot::channel();
    let spawn = std::thread::Builder::new()
        .name("tabby-mcp-ssh".into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    let _ = tx.send(Err(format!("failed to start SSH runtime: {error}")));
                    return;
                }
            };
            let result = runtime.block_on(async move {
                let mut session =
                    crate::session::connect_ssh_session(&launch)
                        .await
                        .map_err(|failure| match failure {
                            crate::session::SshConnectFailure::InvalidJumpHost(spec) => {
                                format!("invalid jump host `{spec}`")
                            }
                            crate::session::SshConnectFailure::Other(error) => {
                                format!("SSH connect failed: {error}")
                            }
                        })?;
                let output = session.exec_capture(&command, Some(timeout)).await;
                let _ = session.disconnect().await;
                let output = output.map_err(|error| format!("SSH exec failed: {error:#}"))?;
                Ok::<ExecResult, String>(ExecResult {
                    stdout: output.stdout,
                    stderr: output.stderr,
                    exit_code: output.exit_code,
                    signal: output.signal,
                    timed_out: output.timed_out,
                    truncated: false,
                    error: None,
                })
            });
            let _ = tx.send(result);
        });
    if let Err(error) = spawn {
        return Err(format!("failed to spawn SSH worker: {error}"));
    }
    rx.await
        .map_err(|_| "SSH worker dropped the request".to_string())?
}

/// Owns the running MCP server and its settings snapshot, restarting the
/// server whenever the effective settings change.
pub struct McpController {
    server: Option<tabby_mcp::RunningMcpServer>,
    applied: Option<(bool, u16, String, Option<String>)>,
    settings: Arc<std::sync::RwLock<tabby_core::mcp::McpSettings>>,
    token: Option<String>,
}

impl McpController {
    pub fn new() -> Self {
        Self {
            server: None,
            applied: None,
            settings: Arc::new(std::sync::RwLock::new(
                tabby_core::mcp::McpSettings::default(),
            )),
            token: None,
        }
    }

    /// Apply new settings: update the live policy snapshot and (re)start or
    /// stop the server when `enabled` / `port` / `token` changed.
    /// Update the cached bearer token (after regeneration in settings) and
    /// restart the server if it is running.
    pub fn set_token(&mut self, token: String) {
        self.token = Some(token);
        self.applied = None;
    }

    pub fn apply(
        &mut self,
        settings: tabby_core::mcp::McpSettings,
        backend: Arc<dyn McpBackend>,
    ) -> McpServerStatus {
        if let Ok(mut guard) = self.settings.write() {
            *guard = settings.clone();
        }
        let token = if settings.enabled {
            match self.token.clone() {
                Some(token) if !token.is_empty() => Some(token),
                _ => match load_or_create_token() {
                    Ok(token) => {
                        self.token = Some(token.clone());
                        Some(token)
                    }
                    Err(error) => {
                        self.stop();
                        self.applied = None;
                        return McpServerStatus::Error {
                            message: format!("failed to load MCP token: {error:#}"),
                        };
                    }
                },
            }
        } else {
            None
        };
        let key = (
            settings.enabled,
            settings.port,
            settings.transport.clone(),
            token.clone(),
        );
        if self.applied.as_ref() == Some(&key) && self.server.is_some() == settings.enabled {
            return match (&self.server, settings.enabled) {
                (Some(server), true) => McpServerStatus::Running {
                    endpoint: server.endpoint(),
                },
                (_, true) => McpServerStatus::Error {
                    message: "MCP server is not running".to_string(),
                },
                _ => McpServerStatus::Disabled,
            };
        }
        self.stop();
        self.applied = Some(key);
        if !settings.enabled {
            return McpServerStatus::Disabled;
        }
        let Some(token) = token else {
            return McpServerStatus::Disabled;
        };
        match tabby_mcp::RunningMcpServer::start(
            backend,
            self.settings.clone(),
            settings.port,
            token,
        ) {
            Ok(server) => {
                let endpoint = server.endpoint();
                self.server = Some(server);
                McpServerStatus::Running { endpoint }
            }
            Err(message) => McpServerStatus::Error { message },
        }
    }

    pub fn stop(&mut self) {
        if let Some(server) = self.server.take() {
            server.stop();
        }
    }
}

impl Default for McpController {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for McpController {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Find a connection profile by id or name.
pub fn find_profile(profiles: &[Profile], id_or_name: &str) -> Option<Profile> {
    let key = id_or_name.trim();
    profiles
        .iter()
        .find(|profile| profile.id.to_string() == key)
        .or_else(|| profiles.iter().find(|profile| profile.name == key))
        .cloned()
}

/// Convert a profile into the credential-free description exposed over MCP.
pub fn profile_info(profile: &Profile, group_name: Option<String>) -> ProfileInfo {
    match &profile.options {
        ProfileOptions::Local { .. } => ProfileInfo {
            id: profile.id.to_string(),
            name: profile.name.clone(),
            kind: "local".to_string(),
            host: None,
            port: None,
            user: None,
            group: group_name,
        },
        ProfileOptions::Ssh(ssh) => ProfileInfo {
            id: profile.id.to_string(),
            name: profile.name.clone(),
            kind: "ssh".to_string(),
            host: Some(ssh.host.clone()),
            port: ssh.port,
            user: ssh.user.clone(),
            group: group_name,
        },
        ProfileOptions::Serial(serial) => ProfileInfo {
            id: profile.id.to_string(),
            name: profile.name.clone(),
            kind: "serial".to_string(),
            host: Some(serial.port.clone()),
            port: None,
            user: None,
            group: group_name,
        },
        ProfileOptions::Telnet(telnet) => ProfileInfo {
            id: profile.id.to_string(),
            name: profile.name.clone(),
            kind: "telnet".to_string(),
            host: Some(telnet.host.clone()),
            port: telnet.port,
            user: None,
            group: group_name,
        },
    }
}

/// Load the persisted MCP bearer token, generating and storing one on first use.
pub fn load_or_create_token() -> anyhow::Result<String> {
    if let Some(token) = tabby_sync::keychain::load_secret(MCP_TOKEN_ACCOUNT)? {
        let token = token.trim().to_string();
        if !token.is_empty() {
            return Ok(token);
        }
    }
    let token = tabby_mcp::generate_token();
    tabby_sync::keychain::store_secret(MCP_TOKEN_ACCOUNT, &token)?;
    Ok(token)
}

/// Generate a fresh token, persist it and return it.
pub fn regenerate_token() -> anyhow::Result<String> {
    let token = tabby_mcp::generate_token();
    tabby_sync::keychain::store_secret(MCP_TOKEN_ACCOUNT, &token)?;
    Ok(token)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_profile_by_id_or_name() {
        let a = Profile::new_ssh("Prod".to_string(), "prod.example".to_string());
        let b = Profile::new_local("Box".to_string());
        let profiles = vec![a.clone(), b.clone()];
        assert_eq!(
            find_profile(&profiles, &a.id.to_string()).unwrap().name,
            "Prod"
        );
        assert_eq!(find_profile(&profiles, "Box").unwrap().name, "Box");
        assert!(find_profile(&profiles, "missing").is_none());
    }

    #[test]
    fn profile_info_never_exposes_secrets() {
        let mut profile = Profile::new_ssh("Prod".to_string(), "prod.example".to_string());
        if let ProfileOptions::Ssh(ssh) = &mut profile.options {
            ssh.user = Some("alice".to_string());
            ssh.port = Some(2222);
            ssh.password = Some("super-secret".to_string());
            ssh.private_key_path = Some("/home/alice/.ssh/id_ed25519".to_string());
        }
        let info = profile_info(&profile, Some("Ops".to_string()));
        let json = serde_json::to_string(&info).unwrap();
        assert!(json.contains("prod.example"));
        assert!(json.contains("alice"));
        assert!(json.contains("Ops"));
        assert!(!json.contains("super-secret"));
        assert!(!json.contains("id_ed25519"));
    }
}
