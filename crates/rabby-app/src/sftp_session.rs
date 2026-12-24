use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use rabby_core::t;
use rabby_ssh::{
    SftpClient, SftpEntry, SshSession, TransferControl, TransferOptions, TransferOutcome,
};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::sync::{oneshot, Semaphore};

use crate::session::{
    accept_changed_host_key, connect_ssh_session, retry_ssh_password, SharedSshConnection,
    SshConnectFailure, SshLaunchConfig,
};

/// Maximum number of files that transfer at the same time.
const MAX_CONCURRENT_TRANSFERS: usize = 3;
/// Maximum bytes returned for an inline text preview.
pub const MAX_PREVIEW_BYTES: usize = 2 * 1024 * 1024;
/// Retries per file after a failed attempt (in addition to the first try).
const FILE_RETRIES: u32 = 2;

/// Identifier chosen by the UI for a queued transfer.
pub type TransferId = u64;

/// Which file pane should be refreshed after an operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SftpRefresh {
    None,
    Remote,
    Local,
}

/// Connection state reported by the background session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionState {
    Connecting,
    Connected,
    Disconnected,
}

/// Direction of a queued transfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferDirection {
    Upload,
    Download,
}

/// A request to queue a file or folder transfer.
#[derive(Debug, Clone)]
pub struct TransferRequest {
    pub id: TransferId,
    pub direction: TransferDirection,
    pub local: String,
    pub remote: String,
    pub is_dir: bool,
    pub options: TransferOptions,
}

/// A remote path to delete.
#[derive(Debug, Clone)]
pub struct RemoteTarget {
    pub path: String,
    pub is_dir: bool,
}

/// How to resolve a destination that already exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictChoice {
    Overwrite,
    Skip,
    KeepBoth,
    Cancel,
}

/// UI response to a conflict prompt.
#[derive(Debug, Clone, Copy)]
pub struct ConflictResolution {
    pub choice: ConflictChoice,
    pub apply_to_all: bool,
}

/// Terminal state of a transfer task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferFinishedOutcome {
    Completed,
    Cancelled,
    Failed,
}

/// Commands sent from the SFTP tab to its background session.
pub enum SftpCommand {
    List(String),
    Transfer(TransferRequest),
    PauseTransfer {
        id: TransferId,
    },
    ResumeTransfer {
        id: TransferId,
    },
    CancelTransfer {
        id: TransferId,
    },
    CancelAllTransfers,
    ResolveConflict {
        id: TransferId,
        resolution: ConflictResolution,
    },
    CreateDir(String),
    Delete {
        targets: Vec<RemoteTarget>,
    },
    Rename {
        old: String,
        new: String,
    },
    Copy {
        source: String,
        dest: String,
    },
    Chmod {
        path: String,
        mode: u32,
    },
    ReadFile {
        path: String,
        request_id: u64,
    },
    WriteFile {
        path: String,
        content: Vec<u8>,
        expected_size: u64,
        expected_modified: Option<u32>,
        request_id: u64,
    },
    /// Retry SSH authentication after a password prompt.
    Password(String),
    /// Accept or reject a changed host key during connect.
    HostKeyDecision(bool),
    /// Dismiss the authentication dialog and abort this connect attempt.
    CancelAuth,
    Reconnect,
    Shutdown,
}

/// Responses sent from the SFTP session back to the UI.
pub enum SftpResponse {
    Listed {
        path: String,
        entries: Vec<SftpEntry>,
        free_space: Option<(u64, u64)>,
    },
    Connection {
        state: ConnectionState,
        message: Option<String>,
    },
    PasswordRequest {
        user: String,
        host: String,
        port: u16,
        tried_password: Option<String>,
    },
    HostKeyChanged {
        host: String,
        port: u16,
        mismatch: rabby_ssh::HostKeyMismatch,
    },
    OperationDone {
        message: String,
        refresh: SftpRefresh,
    },
    Error {
        context: String,
        message: String,
        refresh: SftpRefresh,
    },
    TransferStarted {
        id: TransferId,
        name: String,
        total_bytes: u64,
        total_files: u64,
    },
    Progress {
        id: TransferId,
        name: String,
        transferred: u64,
        total_bytes: u64,
        files_done: u64,
        files_total: u64,
    },
    Conflict {
        id: TransferId,
        name: String,
        source_size: u64,
        dest_size: u64,
        source_modified: Option<u32>,
        dest_modified: Option<u32>,
    },
    TransferFinished {
        id: TransferId,
        outcome: TransferFinishedOutcome,
        message: String,
        refresh: SftpRefresh,
    },
    FileContent {
        request_id: u64,
        path: String,
        content: Option<String>,
        hex: Option<String>,
        image_bytes: Option<Vec<u8>>,
        size: u64,
        modified: Option<u32>,
        truncated: bool,
        binary: bool,
        error: Option<String>,
    },
    FileSaved {
        request_id: u64,
        path: String,
        error: Option<String>,
    },
}

struct SessionShared {
    sftp: Arc<SftpClient>,
    output: UnboundedSender<SftpResponse>,
    controls: Mutex<HashMap<TransferId, Arc<TransferControl>>>,
    conflicts: Mutex<HashMap<TransferId, oneshot::Sender<ConflictResolution>>>,
    transfer_slots: Arc<Semaphore>,
}

impl SessionShared {
    fn new(sftp: Arc<SftpClient>, output: UnboundedSender<SftpResponse>) -> Self {
        Self {
            sftp,
            output,
            controls: Mutex::new(HashMap::new()),
            conflicts: Mutex::new(HashMap::new()),
            transfer_slots: Arc::new(Semaphore::new(MAX_CONCURRENT_TRANSFERS)),
        }
    }

    fn cancel_all(&self) {
        if let Ok(controls) = self.controls.lock() {
            for control in controls.values() {
                control.cancel();
            }
        }
        if let Ok(mut conflicts) = self.conflicts.lock() {
            conflicts.clear();
        }
    }
}

/// Run an SFTP session on a dedicated thread with its own tokio runtime.
pub fn run_sftp_session(
    config: SshLaunchConfig,
    shared_connection: Option<Arc<SharedSshConnection>>,
    mut commands: UnboundedReceiver<SftpCommand>,
    output: UnboundedSender<SftpResponse>,
) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            send_error(
                &output,
                t!("sftp.session.error.runtime"),
                &format!("{error:#}"),
                SftpRefresh::None,
            );
            return;
        }
    };

    runtime.block_on(async move {
        loop {
            let _ = output.send(SftpResponse::Connection {
                state: ConnectionState::Connecting,
                message: None,
            });
            match connect_session(&config, shared_connection.as_ref(), &mut commands, &output).await
            {
                Ok((owned_session, sftp, home)) => {
                    let sftp = Arc::new(sftp);
                    let _ = output.send(SftpResponse::Connection {
                        state: ConnectionState::Connected,
                        message: None,
                    });
                    let shared = Arc::new(SessionShared::new(sftp.clone(), output.clone()));
                    let _ = list_and_send(&shared, &home).await;

                    let reconnect = run_command_loop(&shared, &mut commands).await;
                    shared.cancel_all();
                    let _ = sftp.close().await;
                    if let Some(mut session) = owned_session {
                        let _ = session.disconnect().await;
                    }
                    if !reconnect {
                        return;
                    }
                }
                Err(SftpConnectError::Aborted) => return,
                Err(SftpConnectError::Message(message)) => {
                    let _ = output.send(SftpResponse::Connection {
                        state: ConnectionState::Disconnected,
                        message: Some(message),
                    });
                    loop {
                        match commands.recv().await {
                            Some(SftpCommand::Reconnect) => break,
                            Some(SftpCommand::Shutdown) | None => return,
                            Some(SftpCommand::List(path)) => {
                                // Still acknowledge navigation attempts while offline so the
                                // view can leave its loading state.
                                let _ = output.send(SftpResponse::Listed {
                                    path,
                                    entries: Vec::new(),
                                    free_space: None,
                                });
                            }
                            Some(_) => {}
                        }
                    }
                }
            }
        }
    });
}

enum SftpConnectError {
    Message(String),
    Aborted,
}

enum AuthCommand {
    Password(String),
    HostKeyDecision(bool),
    Cancel,
    Aborted,
}

/// Open an SFTP subsystem channel, preferring the SSH connection shared with
/// a terminal tab and falling back to a dedicated connection. Returns `None`
/// as the session when it is borrowed from the shared connection (the caller
/// must not disconnect it).
async fn connect_session(
    config: &SshLaunchConfig,
    shared_connection: Option<&Arc<SharedSshConnection>>,
    commands: &mut UnboundedReceiver<SftpCommand>,
    output: &UnboundedSender<SftpResponse>,
) -> std::result::Result<(Option<SshSession>, SftpClient, String), SftpConnectError> {
    if let Some(shared_connection) = shared_connection {
        if let Ok(sftp) = shared_connection.open_sftp().await {
            return match sftp.canonicalize(".").await {
                Ok(home) => Ok((None, sftp, home)),
                Err(error) => {
                    let _ = sftp.close().await;
                    Err(SftpConnectError::Message(format!(
                        "{}: {:#}",
                        t!("sftp.session.error.home"),
                        error
                    )))
                }
            };
        }
    }

    let mut failure = match connect_ssh_session(config).await {
        Ok(session) => return open_sftp_on_session(session).await,
        Err(failure) => failure,
    };

    loop {
        failure = match failure {
            SshConnectFailure::PasswordRequired {
                error,
                tried_password,
            } => {
                let _ = output.send(SftpResponse::PasswordRequest {
                    user: config.user.clone(),
                    host: config.host.clone(),
                    port: config.port,
                    tried_password,
                });
                loop {
                    match wait_auth_command(commands, output).await {
                        AuthCommand::Password(password) => {
                            match retry_ssh_password(error, &password).await {
                                Ok(session) => return open_sftp_on_session(session).await,
                                Err(next) => break next,
                            }
                        }
                        AuthCommand::Cancel => {
                            return Err(SftpConnectError::Message(
                                t!("sftp.auth.cancelled").to_string(),
                            ))
                        }
                        AuthCommand::Aborted => return Err(SftpConnectError::Aborted),
                        AuthCommand::HostKeyDecision(_) => {}
                    }
                }
            }
            SshConnectFailure::HostKeyChanged {
                host,
                port,
                mismatch,
            } => {
                let _ = output.send(SftpResponse::HostKeyChanged {
                    host: host.clone(),
                    port,
                    mismatch: mismatch.clone(),
                });
                loop {
                    match wait_auth_command(commands, output).await {
                        AuthCommand::HostKeyDecision(true) => {
                            if let Err(error) = accept_changed_host_key(
                                config,
                                &host,
                                port,
                                &mismatch.presented_key,
                            ) {
                                return Err(SftpConnectError::Message(format!("{error:#}")));
                            }
                            match connect_ssh_session(config).await {
                                Ok(session) => return open_sftp_on_session(session).await,
                                Err(next) => break next,
                            }
                        }
                        AuthCommand::HostKeyDecision(false) | AuthCommand::Cancel => {
                            return Err(SftpConnectError::Message(
                                t!("sftp.auth.host_key_rejected").to_string(),
                            ))
                        }
                        AuthCommand::Aborted => return Err(SftpConnectError::Aborted),
                        AuthCommand::Password(_) => {}
                    }
                }
            }
            other => return Err(SftpConnectError::Message(other.message())),
        };
    }
}

async fn wait_auth_command(
    commands: &mut UnboundedReceiver<SftpCommand>,
    output: &UnboundedSender<SftpResponse>,
) -> AuthCommand {
    loop {
        match commands.recv().await {
            Some(SftpCommand::Password(password)) => return AuthCommand::Password(password),
            Some(SftpCommand::HostKeyDecision(accept)) => {
                return AuthCommand::HostKeyDecision(accept)
            }
            Some(SftpCommand::CancelAuth) => return AuthCommand::Cancel,
            Some(SftpCommand::Shutdown) | None => return AuthCommand::Aborted,
            Some(SftpCommand::List(path)) => {
                let _ = output.send(SftpResponse::Listed {
                    path,
                    entries: Vec::new(),
                    free_space: None,
                });
            }
            Some(_) => {}
        }
    }
}

async fn open_sftp_on_session(
    mut session: SshSession,
) -> std::result::Result<(Option<SshSession>, SftpClient, String), SftpConnectError> {
    let sftp = match session.open_sftp().await {
        Ok(sftp) => sftp,
        Err(error) => {
            let _ = session.disconnect().await;
            return Err(SftpConnectError::Message(format!(
                "{}: {:#}",
                t!("sftp.session.error.open"),
                error
            )));
        }
    };
    match sftp.canonicalize(".").await {
        Ok(home) => Ok((Some(session), sftp, home)),
        Err(error) => {
            let _ = sftp.close().await;
            let _ = session.disconnect().await;
            Err(SftpConnectError::Message(format!(
                "{}: {:#}",
                t!("sftp.session.error.home"),
                error
            )))
        }
    }
}

/// Returns `true` when the user asked to reconnect.
async fn run_command_loop(
    shared: &Arc<SessionShared>,
    commands: &mut UnboundedReceiver<SftpCommand>,
) -> bool {
    loop {
        let command = match commands.recv().await {
            Some(command) => command,
            None => return false,
        };
        match command {
            SftpCommand::List(path) => {
                let _ = list_and_send(shared, &path).await;
            }
            SftpCommand::Transfer(request) => {
                let id = request.id;
                let control = Arc::new(TransferControl::new());
                if let Ok(mut controls) = shared.controls.lock() {
                    controls.insert(id, control.clone());
                }
                let task_shared = shared.clone();
                tokio::spawn(async move {
                    run_transfer_task(task_shared.clone(), request, control).await;
                    if let Ok(mut controls) = task_shared.controls.lock() {
                        controls.remove(&id);
                    }
                    if let Ok(mut conflicts) = task_shared.conflicts.lock() {
                        conflicts.remove(&id);
                    }
                });
            }
            SftpCommand::PauseTransfer { id } => {
                if let Ok(controls) = shared.controls.lock() {
                    if let Some(control) = controls.get(&id) {
                        control.pause();
                    }
                }
            }
            SftpCommand::ResumeTransfer { id } => {
                if let Ok(controls) = shared.controls.lock() {
                    if let Some(control) = controls.get(&id) {
                        control.resume();
                    }
                }
            }
            SftpCommand::CancelTransfer { id } => {
                if let Ok(controls) = shared.controls.lock() {
                    if let Some(control) = controls.get(&id) {
                        control.cancel();
                    }
                }
                if let Ok(mut conflicts) = shared.conflicts.lock() {
                    conflicts.remove(&id);
                }
            }
            SftpCommand::CancelAllTransfers => shared.cancel_all(),
            SftpCommand::ResolveConflict { id, resolution } => {
                let sender = shared
                    .conflicts
                    .lock()
                    .ok()
                    .and_then(|mut map| map.remove(&id));
                if let Some(sender) = sender {
                    let _ = sender.send(resolution);
                }
            }
            SftpCommand::CreateDir(path) => match shared.sftp.create_dir(&path).await {
                Ok(()) => {
                    let _ = shared.output.send(SftpResponse::OperationDone {
                        message: t!("sftp.session.status.folder_created", path = path),
                        refresh: SftpRefresh::Remote,
                    });
                }
                Err(error) => {
                    send_error(
                        &shared.output,
                        t!("sftp.session.error.mkdir"),
                        &format!("{error:#}"),
                        SftpRefresh::Remote,
                    );
                }
            },
            SftpCommand::Delete { targets } => {
                let mut deleted = 0usize;
                let mut errors = Vec::new();
                for target in targets {
                    let result = if target.is_dir {
                        shared.sftp.remove_dir_all(&target.path).await
                    } else {
                        shared.sftp.remove_file(&target.path).await
                    };
                    match result {
                        Ok(()) => deleted += 1,
                        Err(error) => errors.push(format!("{}: {:#}", target.path, error)),
                    }
                }
                if errors.is_empty() {
                    let _ = shared.output.send(SftpResponse::OperationDone {
                        message: t!("sftp.session.status.deleted_count", count = deleted),
                        refresh: SftpRefresh::Remote,
                    });
                } else {
                    send_error(
                        &shared.output,
                        t!("sftp.session.error.delete"),
                        &errors.join("; "),
                        SftpRefresh::Remote,
                    );
                }
            }
            SftpCommand::Rename { old, new } => match shared.sftp.rename(&old, &new).await {
                Ok(()) => {
                    let _ = shared.output.send(SftpResponse::OperationDone {
                        message: t!("sftp.session.status.renamed", new = new),
                        refresh: SftpRefresh::Remote,
                    });
                }
                Err(error) => {
                    send_error(
                        &shared.output,
                        t!("sftp.session.error.rename"),
                        &format!("{error:#}"),
                        SftpRefresh::Remote,
                    );
                }
            },
            SftpCommand::Copy { source, dest } => {
                let sftp = shared.sftp.clone();
                let output = shared.output.clone();
                tokio::spawn(async move {
                    match sftp.copy_path(&source, &dest).await {
                        Ok(()) => {
                            let _ = output.send(SftpResponse::OperationDone {
                                message: t!("sftp.session.status.copied_remote", dest = dest),
                                refresh: SftpRefresh::Remote,
                            });
                        }
                        Err(error) => send_error(
                            &output,
                            &t!("sftp.session.error.copy_remote"),
                            &format!("{error:#}"),
                            SftpRefresh::Remote,
                        ),
                    }
                });
            }
            SftpCommand::Chmod { path, mode } => {
                match shared.sftp.set_permissions(&path, mode).await {
                    Ok(()) => {
                        let _ = shared.output.send(SftpResponse::OperationDone {
                            message: t!(
                                "sftp.session.status.permissions_changed",
                                path = path,
                                mode = format!("{mode:03o}")
                            ),
                            refresh: SftpRefresh::Remote,
                        });
                    }
                    Err(error) => {
                        send_error(
                            &shared.output,
                            t!("sftp.session.error.chmod"),
                            &format!("{error:#}"),
                            SftpRefresh::Remote,
                        );
                    }
                }
            }
            SftpCommand::ReadFile { path, request_id } => {
                let sftp = shared.sftp.clone();
                let output = shared.output.clone();
                tokio::spawn(async move {
                    let modified = sftp
                        .metadata(&path)
                        .await
                        .ok()
                        .and_then(|meta| meta.modified);
                    let response = match sftp.read_file_limited(&path, MAX_PREVIEW_BYTES).await {
                        Ok((bytes, truncated, size)) => {
                            let binary = bytes.iter().take(8192).any(|byte| *byte == 0)
                                || std::str::from_utf8(&bytes).is_err();
                            let content = if binary {
                                None
                            } else {
                                Some(String::from_utf8_lossy(&bytes).into_owned())
                            };
                            let hex = binary.then(|| format_hex_dump(&bytes));
                            let image_bytes =
                                (!truncated && is_image_path(&path)).then(|| bytes.clone());
                            SftpResponse::FileContent {
                                request_id,
                                path,
                                content,
                                hex,
                                image_bytes,
                                size,
                                modified,
                                truncated,
                                binary,
                                error: None,
                            }
                        }
                        Err(error) => SftpResponse::FileContent {
                            request_id,
                            path,
                            content: None,
                            hex: None,
                            image_bytes: None,
                            size: 0,
                            modified: None,
                            truncated: false,
                            binary: false,
                            error: Some(format!("{error:#}")),
                        },
                    };
                    let _ = output.send(response);
                });
            }
            SftpCommand::WriteFile {
                path,
                content,
                expected_size,
                expected_modified,
                request_id,
            } => {
                let sftp = shared.sftp.clone();
                let output = shared.output.clone();
                tokio::spawn(async move {
                    let error = sftp
                        .write_file_checked(&path, &content, expected_size, expected_modified)
                        .await
                        .err();
                    let _ = output.send(SftpResponse::FileSaved {
                        request_id,
                        path,
                        error: error.map(|error| format!("{error:#}")),
                    });
                });
            }
            SftpCommand::Password(_)
            | SftpCommand::HostKeyDecision(_)
            | SftpCommand::CancelAuth => {}
            SftpCommand::Reconnect => return true,
            SftpCommand::Shutdown => return false,
        }
    }
}

async fn list_and_send(shared: &Arc<SessionShared>, path: &str) -> anyhow::Result<String> {
    let resolved = shared
        .sftp
        .canonicalize(path)
        .await
        .unwrap_or_else(|_| path.to_string());
    match shared.sftp.list(&resolved).await {
        Ok(entries) => {
            let free_space = shared.sftp.free_space(&resolved).await;
            let _ = shared.output.send(SftpResponse::Listed {
                path: resolved.clone(),
                entries,
                free_space,
            });
            Ok(resolved)
        }
        Err(error) => {
            send_error(
                &shared.output,
                &t!("sftp.session.error.read_dir", path = path),
                &format!("{error:#}"),
                SftpRefresh::None,
            );
            Err(error)
        }
    }
}

struct TransferFile {
    source: String,
    dest: String,
    size: u64,
    name: String,
}

/// Metadata for a transferred subdirectory, applied after its contents.
#[derive(Debug, Clone)]
struct DirMeta {
    rel: String,
    mode: Option<u32>,
    mtime: Option<u32>,
}

enum ConflictResolutionOutcome {
    Proceed(String),
    Skip,
    Cancel,
}

async fn run_transfer_task(
    shared: Arc<SessionShared>,
    request: TransferRequest,
    control: Arc<TransferControl>,
) {
    // Wait for a concurrency slot while remaining cancellable.
    let _permit = loop {
        if control.is_cancelled() {
            finish_transfer(
                &shared,
                &request,
                TransferFinishedOutcome::Cancelled,
                t!("sftp.status.cancelled").to_string(),
            );
            return;
        }
        match shared.transfer_slots.clone().try_acquire_owned() {
            Ok(permit) => break permit,
            Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
        }
    };

    let result = match request.direction {
        TransferDirection::Upload => run_upload_transfer(&shared, &request, &control).await,
        TransferDirection::Download => run_download_transfer(&shared, &request, &control).await,
    };

    match result {
        Ok(TransferFinishedOutcome::Completed) => {
            let message = match request.direction {
                TransferDirection::Upload => {
                    t!("sftp.session.status.uploaded", remote = request.remote)
                }
                TransferDirection::Download => {
                    t!("sftp.session.status.downloaded", local = request.local)
                }
            };
            finish_transfer(
                &shared,
                &request,
                TransferFinishedOutcome::Completed,
                message,
            );
        }
        Ok(TransferFinishedOutcome::Cancelled) => {
            finish_transfer(
                &shared,
                &request,
                TransferFinishedOutcome::Cancelled,
                t!("sftp.status.cancelled").to_string(),
            );
        }
        Ok(TransferFinishedOutcome::Failed) => {
            finish_transfer(
                &shared,
                &request,
                TransferFinishedOutcome::Failed,
                t!("sftp.session.error.transfer").to_string(),
            );
        }
        Err(error) => {
            let context = match request.direction {
                TransferDirection::Upload => t!("sftp.session.error.upload"),
                TransferDirection::Download => t!("sftp.session.error.download"),
            };
            finish_transfer(
                &shared,
                &request,
                TransferFinishedOutcome::Failed,
                format!("{context}: {error:#}"),
            );
        }
    }
}

fn finish_transfer(
    shared: &Arc<SessionShared>,
    request: &TransferRequest,
    outcome: TransferFinishedOutcome,
    message: String,
) {
    let refresh = match request.direction {
        TransferDirection::Upload => SftpRefresh::Remote,
        TransferDirection::Download => SftpRefresh::Local,
    };
    let _ = shared.output.send(SftpResponse::TransferFinished {
        id: request.id,
        outcome,
        message,
        refresh,
    });
}

async fn run_upload_transfer(
    shared: &Arc<SessionShared>,
    request: &TransferRequest,
    control: &Arc<TransferControl>,
) -> Result<TransferFinishedOutcome> {
    let (files, remote_dirs) = if request.is_dir {
        scan_local_directory(&request.local, &request.remote, control)?
    } else {
        let local_path = Path::new(&request.local);
        let name = local_path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| request.local.clone());
        let size = tokio::fs::metadata(&request.local)
            .await
            .with_context(|| format!("Failed to stat local file {}", request.local))?
            .len();
        (
            vec![TransferFile {
                source: request.local.clone(),
                dest: request.remote.clone(),
                size,
                name,
            }],
            Vec::new(),
        )
    };
    let root_meta = if request.is_dir {
        std::fs::metadata(&request.local).ok().map(|meta| DirMeta {
            rel: String::new(),
            mode: local_file_mode(&meta),
            mtime: meta.modified().ok().and_then(system_time_secs),
        })
    } else {
        None
    };
    let total_bytes: u64 = files.iter().map(|file| file.size).sum();
    let total_files = files.len() as u64;
    let root_name = root_display_name(&request.local, &request.remote);
    let _ = shared.output.send(SftpResponse::TransferStarted {
        id: request.id,
        name: root_name,
        total_bytes,
        total_files,
    });
    if request.is_dir {
        let _ = shared.sftp.create_dir(&request.remote).await;
        for dir in &remote_dirs {
            let _ = shared
                .sftp
                .create_dir(&join_remote(&request.remote, &dir.rel))
                .await;
        }
    }

    let mut completed_bytes = 0u64;
    let mut files_done = 0u64;
    let mut default_choice: Option<ConflictChoice> = None;

    for file in &files {
        if control.is_cancelled() {
            return Ok(TransferFinishedOutcome::Cancelled);
        }
        let resolution =
            resolve_upload_conflict(shared, request.id, file, &mut default_choice).await;
        let dest = match resolution {
            ConflictResolutionOutcome::Proceed(dest) => dest,
            ConflictResolutionOutcome::Skip => {
                completed_bytes += file.size;
                files_done += 1;
                send_progress(
                    shared,
                    request.id,
                    &file.name,
                    completed_bytes,
                    total_bytes,
                    files_done,
                    total_files,
                );
                continue;
            }
            ConflictResolutionOutcome::Cancel => {
                return Ok(TransferFinishedOutcome::Cancelled);
            }
        };

        let mut last_emit = Instant::now();
        let mut emit = |transferred: u64, force: bool| {
            if force || last_emit.elapsed() >= Duration::from_millis(100) {
                last_emit = Instant::now();
                send_progress(
                    shared,
                    request.id,
                    &file.name,
                    completed_bytes + transferred,
                    total_bytes,
                    files_done,
                    total_files,
                );
            }
        };

        let mut attempt = 0u32;
        loop {
            let mut progress = |transferred: u64| emit(transferred, false);
            let outcome = shared
                .sftp
                .upload_with_progress(
                    &file.source,
                    &dest,
                    control,
                    &request.options,
                    &mut progress,
                )
                .await;
            match outcome {
                Ok(TransferOutcome::Completed) => break,
                Ok(TransferOutcome::Cancelled) => {
                    return Ok(TransferFinishedOutcome::Cancelled);
                }
                Err(error) => {
                    if control.is_cancelled() {
                        return Ok(TransferFinishedOutcome::Cancelled);
                    }
                    if attempt < FILE_RETRIES {
                        attempt += 1;
                        tokio::time::sleep(Duration::from_millis(200)).await;
                        continue;
                    }
                    return Err(error);
                }
            }
        }
        emit(file.size, true);
        completed_bytes += file.size;
        files_done += 1;
    }
    if request.is_dir {
        apply_remote_dir_metadata(
            shared,
            &request.remote,
            root_meta.as_ref(),
            &remote_dirs,
            request.options.preserve_mtime,
        )
        .await;
    }
    Ok(TransferFinishedOutcome::Completed)
}

async fn run_download_transfer(
    shared: &Arc<SessionShared>,
    request: &TransferRequest,
    control: &Arc<TransferControl>,
) -> Result<TransferFinishedOutcome> {
    let (files, local_dirs) = if request.is_dir {
        scan_remote_directory(shared, &request.remote, &request.local, control).await?
    } else {
        let name = request
            .remote
            .rsplit('/')
            .next()
            .filter(|name| !name.is_empty())
            .unwrap_or(&request.remote)
            .to_string();
        let size = shared
            .sftp
            .metadata(&request.remote)
            .await
            .with_context(|| format!("Failed to stat remote file {}", request.remote))?
            .size;
        (
            vec![TransferFile {
                source: request.remote.clone(),
                dest: request.local.clone(),
                size,
                name,
            }],
            Vec::new(),
        )
    };
    let total_bytes: u64 = files.iter().map(|file| file.size).sum();
    let total_files = files.len() as u64;
    let root_name = root_display_name(&request.local, &request.remote);
    let _ = shared.output.send(SftpResponse::TransferStarted {
        id: request.id,
        name: root_name,
        total_bytes,
        total_files,
    });
    if request.is_dir {
        tokio::fs::create_dir_all(&request.local)
            .await
            .with_context(|| format!("Failed to create local directory {}", request.local))?;
        for dir in &local_dirs {
            tokio::fs::create_dir_all(Path::new(&request.local).join(&dir.rel))
                .await
                .with_context(|| format!("Failed to create local directory {}", dir.rel))?;
        }
    } else if let Some(parent) = Path::new(&request.local).parent() {
        if !parent.as_os_str().is_empty() {
            tokio::fs::create_dir_all(parent)
                .await
                .with_context(|| format!("Failed to create {}", parent.display()))?;
        }
    }
    let root_meta = if request.is_dir {
        shared
            .sftp
            .metadata(&request.remote)
            .await
            .ok()
            .map(|meta| DirMeta {
                rel: String::new(),
                mode: meta.permissions.map(|mode| mode & 0o7777),
                mtime: meta.modified,
            })
    } else {
        None
    };

    let mut completed_bytes = 0u64;
    let mut files_done = 0u64;
    let mut default_choice: Option<ConflictChoice> = None;

    for file in &files {
        if control.is_cancelled() {
            return Ok(TransferFinishedOutcome::Cancelled);
        }
        let resolution =
            resolve_download_conflict(shared, request.id, file, &mut default_choice).await;
        let dest = match resolution {
            ConflictResolutionOutcome::Proceed(dest) => dest,
            ConflictResolutionOutcome::Skip => {
                completed_bytes += file.size;
                files_done += 1;
                send_progress(
                    shared,
                    request.id,
                    &file.name,
                    completed_bytes,
                    total_bytes,
                    files_done,
                    total_files,
                );
                continue;
            }
            ConflictResolutionOutcome::Cancel => {
                return Ok(TransferFinishedOutcome::Cancelled);
            }
        };

        let mut last_emit = Instant::now();
        let mut emit = |transferred: u64, force: bool| {
            if force || last_emit.elapsed() >= Duration::from_millis(100) {
                last_emit = Instant::now();
                send_progress(
                    shared,
                    request.id,
                    &file.name,
                    completed_bytes + transferred,
                    total_bytes,
                    files_done,
                    total_files,
                );
            }
        };

        let mut attempt = 0u32;
        loop {
            let mut progress = |transferred: u64| emit(transferred, false);
            let outcome = shared
                .sftp
                .download_with_progress(
                    &file.source,
                    &dest,
                    control,
                    &request.options,
                    &mut progress,
                )
                .await;
            match outcome {
                Ok(TransferOutcome::Completed) => break,
                Ok(TransferOutcome::Cancelled) => {
                    return Ok(TransferFinishedOutcome::Cancelled);
                }
                Err(error) => {
                    if control.is_cancelled() {
                        return Ok(TransferFinishedOutcome::Cancelled);
                    }
                    if attempt < FILE_RETRIES {
                        attempt += 1;
                        tokio::time::sleep(Duration::from_millis(200)).await;
                        continue;
                    }
                    return Err(error);
                }
            }
        }
        emit(file.size, true);
        completed_bytes += file.size;
        files_done += 1;
    }
    if request.is_dir {
        apply_local_dir_metadata(
            &request.local,
            root_meta,
            local_dirs,
            request.options.preserve_mtime,
        )
        .await;
    }
    Ok(TransferFinishedOutcome::Completed)
}

fn scan_local_directory(
    local_root: &str,
    remote_root: &str,
    control: &TransferControl,
) -> Result<(Vec<TransferFile>, Vec<DirMeta>)> {
    let mut files = Vec::new();
    let mut remote_dirs = Vec::new();
    let mut stack = vec![(PathBuf::from(local_root), String::new())];
    while let Some((dir, rel)) = stack.pop() {
        if control.is_cancelled() {
            break;
        }
        let read_dir = std::fs::read_dir(&dir)
            .with_context(|| format!("Failed to read local directory {}", dir.display()))?;
        for entry in read_dir {
            let entry = entry.context("Failed to read local directory entry")?;
            let file_type = entry
                .file_type()
                .context("Failed to read local entry type")?;
            if file_type.is_symlink() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let child_rel = join_relative(&rel, &name);
            if file_type.is_dir() {
                let meta = entry.metadata().ok();
                remote_dirs.push(DirMeta {
                    rel: child_rel.clone(),
                    mode: meta.as_ref().and_then(local_file_mode),
                    mtime: meta
                        .as_ref()
                        .and_then(|meta| meta.modified().ok())
                        .and_then(system_time_secs),
                });
                stack.push((entry.path(), child_rel));
            } else if file_type.is_file() {
                let size = entry.metadata().map(|meta| meta.len()).unwrap_or(0);
                files.push(TransferFile {
                    source: entry.path().to_string_lossy().into_owned(),
                    dest: join_remote(remote_root, &child_rel),
                    size,
                    name: child_rel,
                });
            }
        }
    }
    Ok((files, remote_dirs))
}

fn local_file_mode(meta: &std::fs::Metadata) -> Option<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        Some(meta.permissions().mode() & 0o7777)
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        None
    }
}

async fn scan_remote_directory(
    shared: &Arc<SessionShared>,
    remote_root: &str,
    local_root: &str,
    control: &TransferControl,
) -> Result<(Vec<TransferFile>, Vec<DirMeta>)> {
    let mut files = Vec::new();
    let mut local_dirs = Vec::new();
    let mut stack = vec![(remote_root.to_string(), String::new())];
    while let Some((dir, rel)) = stack.pop() {
        if control.is_cancelled() {
            break;
        }
        let entries = shared.sftp.list(&dir).await?;
        for entry in entries {
            if entry.is_symlink {
                continue;
            }
            let child_rel = join_relative(&rel, &entry.name);
            let remote_child = join_remote(&dir, &entry.name);
            if entry.is_dir {
                local_dirs.push(DirMeta {
                    rel: child_rel.clone(),
                    mode: entry.permissions.map(|mode| mode & 0o7777),
                    mtime: entry.modified,
                });
                stack.push((remote_child, child_rel));
            } else {
                files.push(TransferFile {
                    source: remote_child,
                    dest: Path::new(local_root)
                        .join(&child_rel)
                        .to_string_lossy()
                        .into_owned(),
                    size: entry.size,
                    name: child_rel,
                });
            }
        }
    }
    Ok((files, local_dirs))
}

async fn apply_remote_dir_metadata(
    shared: &Arc<SessionShared>,
    remote_root: &str,
    root_meta: Option<&DirMeta>,
    dirs: &[DirMeta],
    preserve_mtime: bool,
) {
    let mut ordered = dirs.to_vec();
    sort_dirs_deepest_first(&mut ordered);
    for dir in ordered.iter().chain(root_meta) {
        let path = if dir.rel.is_empty() {
            remote_root.to_string()
        } else {
            join_remote(remote_root, &dir.rel)
        };
        if preserve_mtime {
            if let Some(mtime) = dir.mtime {
                let _ = shared.sftp.set_mtime(&path, mtime).await;
            }
        }
        if let Some(mode) = dir.mode {
            let _ = shared.sftp.set_permissions(&path, mode).await;
        }
    }
}

async fn apply_local_dir_metadata(
    local_root: &str,
    root_meta: Option<DirMeta>,
    dirs: Vec<DirMeta>,
    preserve_mtime: bool,
) {
    let root = PathBuf::from(local_root);
    let _ = tokio::task::spawn_blocking(move || {
        let mut dirs = dirs;
        sort_dirs_deepest_first(&mut dirs);
        for dir in dirs.iter().chain(root_meta.as_ref()) {
            let path = if dir.rel.is_empty() {
                root.clone()
            } else {
                root.join(&dir.rel)
            };
            if preserve_mtime {
                if let Some(mtime) = dir.mtime {
                    let time = UNIX_EPOCH + Duration::from_secs(mtime as u64);
                    if let Ok(file) = std::fs::File::open(&path) {
                        let _ = file.set_modified(time);
                    }
                }
            }
            #[cfg(unix)]
            if let Some(mode) = dir.mode {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode));
            }
            #[cfg(not(unix))]
            let _ = &path;
        }
    })
    .await;
}

fn sort_dirs_deepest_first(dirs: &mut [DirMeta]) {
    dirs.sort_by_key(|dir| std::cmp::Reverse(dir.rel.matches('/').count()));
}

async fn resolve_upload_conflict(
    shared: &Arc<SessionShared>,
    id: TransferId,
    file: &TransferFile,
    default_choice: &mut Option<ConflictChoice>,
) -> ConflictResolutionOutcome {
    let dest_meta = match shared.sftp.metadata(&file.dest).await {
        Ok(meta) if meta.is_dir => return ConflictResolutionOutcome::Proceed(file.dest.clone()),
        Ok(meta) => Some(meta),
        Err(_) => None,
    };
    let Some(dest_meta) = dest_meta else {
        return ConflictResolutionOutcome::Proceed(file.dest.clone());
    };
    let source_modified = std::fs::metadata(&file.source)
        .ok()
        .and_then(|meta| meta.modified().ok())
        .and_then(system_time_secs);
    let choice = prompt_conflict(
        shared,
        id,
        &file.name,
        file.size,
        dest_meta.size,
        source_modified,
        dest_meta.modified,
        default_choice,
    )
    .await;
    apply_conflict_choice(choice, &file.dest, true, shared).await
}

async fn resolve_download_conflict(
    shared: &Arc<SessionShared>,
    id: TransferId,
    file: &TransferFile,
    default_choice: &mut Option<ConflictChoice>,
) -> ConflictResolutionOutcome {
    let local_meta = tokio::fs::metadata(&file.dest).await.ok();
    let Some(local_meta) = local_meta else {
        return ConflictResolutionOutcome::Proceed(file.dest.clone());
    };
    if local_meta.is_dir() {
        return ConflictResolutionOutcome::Cancel;
    }
    let source_modified = shared
        .sftp
        .metadata(&file.source)
        .await
        .ok()
        .and_then(|meta| meta.modified);
    let dest_modified = local_meta.modified().ok().and_then(system_time_secs);
    let choice = prompt_conflict(
        shared,
        id,
        &file.name,
        file.size,
        local_meta.len(),
        source_modified,
        dest_modified,
        default_choice,
    )
    .await;
    apply_conflict_choice(choice, &file.dest, false, shared).await
}

#[allow(clippy::too_many_arguments)]
async fn prompt_conflict(
    shared: &Arc<SessionShared>,
    id: TransferId,
    name: &str,
    source_size: u64,
    dest_size: u64,
    source_modified: Option<u32>,
    dest_modified: Option<u32>,
    default_choice: &mut Option<ConflictChoice>,
) -> ConflictChoice {
    if let Some(choice) = *default_choice {
        return choice;
    }
    let (sender, receiver) = oneshot::channel();
    if let Ok(mut conflicts) = shared.conflicts.lock() {
        conflicts.insert(id, sender);
    }
    let _ = shared.output.send(SftpResponse::Conflict {
        id,
        name: name.to_string(),
        source_size,
        dest_size,
        source_modified,
        dest_modified,
    });
    let resolution = receiver.await.unwrap_or(ConflictResolution {
        choice: ConflictChoice::Cancel,
        apply_to_all: false,
    });
    if let Ok(mut conflicts) = shared.conflicts.lock() {
        conflicts.remove(&id);
    }
    if resolution.apply_to_all {
        *default_choice = Some(resolution.choice);
    }
    resolution.choice
}

async fn apply_conflict_choice(
    choice: ConflictChoice,
    dest: &str,
    remote: bool,
    shared: &Arc<SessionShared>,
) -> ConflictResolutionOutcome {
    match choice {
        ConflictChoice::Overwrite => ConflictResolutionOutcome::Proceed(dest.to_string()),
        ConflictChoice::Skip => ConflictResolutionOutcome::Skip,
        ConflictChoice::Cancel => ConflictResolutionOutcome::Cancel,
        ConflictChoice::KeepBoth => {
            let unique = if remote {
                unique_remote_path(shared, dest).await
            } else {
                unique_local_path(dest).await
            };
            ConflictResolutionOutcome::Proceed(unique)
        }
    }
}

async fn unique_remote_path(shared: &Arc<SessionShared>, dest: &str) -> String {
    for index in 1..10000u32 {
        let candidate = numbered_path(dest, index, '/');
        if shared.sftp.metadata(&candidate).await.is_err() {
            return candidate;
        }
    }
    dest.to_string()
}

async fn unique_local_path(dest: &str) -> String {
    for index in 1..10000u32 {
        let candidate = numbered_path(dest, index, '/');
        if tokio::fs::metadata(&candidate).await.is_err() {
            return candidate;
        }
    }
    dest.to_string()
}

fn numbered_path(path: &str, index: u32, separator: char) -> String {
    let (parent, name) = match path.rfind(separator) {
        Some(position) => (&path[..=position], &path[position + 1..]),
        None => ("", path),
    };
    let numbered = match name.rfind('.') {
        Some(position) if position > 0 => {
            format!("{} ({index}){}", &name[..position], &name[position..])
        }
        _ => format!("{name} ({index})"),
    };
    format!("{parent}{numbered}")
}

fn send_progress(
    shared: &Arc<SessionShared>,
    id: TransferId,
    name: &str,
    transferred: u64,
    total_bytes: u64,
    files_done: u64,
    files_total: u64,
) {
    let _ = shared.output.send(SftpResponse::Progress {
        id,
        name: name.to_string(),
        transferred,
        total_bytes,
        files_done,
        files_total,
    });
}

fn is_image_path(path: &str) -> bool {
    let extension = path
        .rsplit('.')
        .next()
        .map(|extension| extension.to_ascii_lowercase());
    matches!(
        extension.as_deref(),
        Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "tif" | "tiff")
    )
}

const HEX_PREVIEW_BYTES: usize = 8 * 1024;

fn format_hex_dump(bytes: &[u8]) -> String {
    let shown = bytes.len().min(HEX_PREVIEW_BYTES);
    let mut out = String::new();
    for (index, chunk) in bytes[..shown].chunks(16).enumerate() {
        out.push_str(&format!("{:08x}  ", index * 16));
        for index in 0..16 {
            match chunk.get(index) {
                Some(byte) => out.push_str(&format!("{byte:02x} ")),
                None => out.push_str("   "),
            }
        }
        out.push_str(" |");
        for byte in chunk {
            let ch = if byte.is_ascii_graphic() || *byte == b' ' {
                *byte as char
            } else {
                '.'
            };
            out.push(ch);
        }
        out.push_str("|\n");
    }
    if bytes.len() > shown {
        out.push_str(&format!("... ({} of {} bytes shown)\n", shown, bytes.len()));
    }
    out
}

fn root_display_name(local: &str, remote: &str) -> String {
    if let Some(name) = Path::new(local).file_name() {
        if !name.is_empty() {
            return name.to_string_lossy().into_owned();
        }
    }
    remote
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(local)
        .to_string()
}

fn join_remote(base: &str, name: &str) -> String {
    if base == "/" {
        format!("/{name}")
    } else if base.ends_with('/') {
        format!("{base}{name}")
    } else {
        format!("{base}/{name}")
    }
}

fn join_relative(base: &str, name: &str) -> String {
    if base.is_empty() {
        name.to_string()
    } else {
        format!("{base}/{name}")
    }
}

fn system_time_secs(time: SystemTime) -> Option<u32> {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_secs().min(u32::MAX as u64) as u32)
}

fn send_error(
    output: &UnboundedSender<SftpResponse>,
    context: &str,
    message: &str,
    refresh: SftpRefresh,
) {
    let _ = output.send(SftpResponse::Error {
        context: context.to_string(),
        message: message.to_string(),
        refresh,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directory_metadata_is_applied_deepest_first() {
        let mut dirs = vec![
            DirMeta {
                rel: "a".to_string(),
                mode: None,
                mtime: None,
            },
            DirMeta {
                rel: "a/b".to_string(),
                mode: None,
                mtime: None,
            },
            DirMeta {
                rel: "a/b/c".to_string(),
                mode: None,
                mtime: None,
            },
        ];
        sort_dirs_deepest_first(&mut dirs);
        let rels: Vec<&str> = dirs.iter().map(|dir| dir.rel.as_str()).collect();
        assert_eq!(rels, vec!["a/b/c", "a/b", "a"]);
    }
}

#[cfg(test)]
mod hex_tests {
    use super::format_hex_dump;

    #[test]
    fn hex_dump_formats_ascii_and_offsets() {
        let dump = format_hex_dump(b"hi\x00");
        assert!(dump.starts_with("00000000  68 69 00"));
        assert!(dump.contains("|hi.|"));
    }
}
