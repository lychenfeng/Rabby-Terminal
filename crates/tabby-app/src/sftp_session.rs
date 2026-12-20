use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use tabby_core::t;
use tabby_ssh::{KnownHosts, SftpClient, SftpEntry, SshSession};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::session::{resolve_credentials, SshLaunchConfig};

/// Which file pane should be refreshed after an operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SftpRefresh {
    None,
    Remote,
    Local,
}

/// Commands sent from the SFTP tab to its background session.
pub enum SftpCommand {
    List(String),
    Download {
        remote: String,
        local: String,
        is_dir: bool,
    },
    Upload {
        local: String,
        remote: String,
        is_dir: bool,
    },
    CreateDir(String),
    Remove {
        path: String,
        is_dir: bool,
    },
    Rename {
        old: String,
        new: String,
    },
    Shutdown,
}

/// Responses sent from the SFTP session back to the UI.
pub enum SftpResponse {
    Listed {
        path: String,
        entries: Vec<SftpEntry>,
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
}

/// Run an SFTP session on a dedicated thread with its own tokio runtime.
pub fn run_sftp_session(
    config: SshLaunchConfig,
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
        let credentials = match resolve_credentials(&config) {
            Ok(credentials) => credentials,
            Err(error) => {
                send_error(
                    &output,
                    t!("sftp.session.error.connect"),
                    &format!("{error:#}"),
                    SftpRefresh::None,
                );
                return;
            }
        };

        let known_hosts = Arc::new(Mutex::new(KnownHosts::new()));
        let mut session = match SshSession::connect_accepting_new_hosts(
            &config.host,
            config.port,
            &config.user,
            credentials,
            known_hosts,
        )
        .await
        {
            Ok(session) => session,
            Err(error) => {
                send_error(
                    &output,
                    t!("sftp.session.error.connect"),
                    &format!("{error:#}"),
                    SftpRefresh::None,
                );
                return;
            }
        };

        let sftp = match session.open_sftp().await {
            Ok(sftp) => sftp,
            Err(error) => {
                send_error(
                    &output,
                    t!("sftp.session.error.open"),
                    &format!("{error:#}"),
                    SftpRefresh::None,
                );
                let _ = session.disconnect().await;
                return;
            }
        };

        let initial_path = match sftp.canonicalize(".").await {
            Ok(path) => path,
            Err(error) => {
                send_error(
                    &output,
                    t!("sftp.session.error.home"),
                    &format!("{error:#}"),
                    SftpRefresh::None,
                );
                let _ = sftp.close().await;
                let _ = session.disconnect().await;
                return;
            }
        };
        let mut current_path = initial_path.clone();
        if let Ok(resolved) = list_and_send(&sftp, &initial_path, &output).await {
            current_path = resolved;
        }

        loop {
            let command = match commands.recv().await {
                Some(command) => command,
                None => break,
            };
            match command {
                SftpCommand::List(path) => {
                    if let Ok(resolved) = list_and_send(&sftp, &path, &output).await {
                        current_path = resolved;
                    }
                }
                SftpCommand::Download {
                    remote,
                    local,
                    is_dir,
                } => match download_path(&sftp, &remote, &local, is_dir).await {
                    Ok(()) => {
                        let _ = output.send(SftpResponse::OperationDone {
                            message: t!("sftp.session.status.downloaded", local = local),
                            refresh: SftpRefresh::Local,
                        });
                    }
                    Err(error) => {
                        send_error(
                            &output,
                            t!("sftp.session.error.download"),
                            &format!("{error:#}"),
                            SftpRefresh::Local,
                        );
                    }
                },
                SftpCommand::Upload {
                    local,
                    remote,
                    is_dir,
                } => match upload_path(&sftp, &local, &remote, is_dir).await {
                    Ok(()) => {
                        let _ = output.send(SftpResponse::OperationDone {
                            message: t!("sftp.session.status.uploaded", remote = remote),
                            refresh: SftpRefresh::Remote,
                        });
                        if let Ok(resolved) = list_and_send(&sftp, &current_path, &output).await {
                            current_path = resolved;
                        }
                    }
                    Err(error) => {
                        send_error(
                            &output,
                            t!("sftp.session.error.upload"),
                            &format!("{error:#}"),
                            SftpRefresh::Remote,
                        );
                    }
                },
                SftpCommand::CreateDir(path) => match sftp.create_dir(&path).await {
                    Ok(()) => {
                        let _ = output.send(SftpResponse::OperationDone {
                            message: t!("sftp.session.status.folder_created", path = path),
                            refresh: SftpRefresh::Remote,
                        });
                        if let Ok(resolved) = list_and_send(&sftp, &current_path, &output).await {
                            current_path = resolved;
                        }
                    }
                    Err(error) => {
                        send_error(
                            &output,
                            t!("sftp.session.error.mkdir"),
                            &format!("{error:#}"),
                            SftpRefresh::Remote,
                        );
                    }
                },
                SftpCommand::Remove { path, is_dir } => {
                    let result = if is_dir {
                        sftp.remove_dir(&path).await
                    } else {
                        sftp.remove_file(&path).await
                    };
                    match result {
                        Ok(()) => {
                            let _ = output.send(SftpResponse::OperationDone {
                                message: t!("sftp.session.status.deleted", path = path),
                                refresh: SftpRefresh::Remote,
                            });
                            if let Ok(resolved) = list_and_send(&sftp, &current_path, &output).await
                            {
                                current_path = resolved;
                            }
                        }
                        Err(error) => {
                            send_error(
                                &output,
                                t!("sftp.session.error.delete"),
                                &format!("{error:#}"),
                                SftpRefresh::Remote,
                            );
                        }
                    }
                }
                SftpCommand::Rename { old, new } => match sftp.rename(&old, &new).await {
                    Ok(()) => {
                        let _ = output.send(SftpResponse::OperationDone {
                            message: t!("sftp.session.status.renamed", new = new),
                            refresh: SftpRefresh::Remote,
                        });
                        if let Ok(resolved) = list_and_send(&sftp, &current_path, &output).await {
                            current_path = resolved;
                        }
                    }
                    Err(error) => {
                        send_error(
                            &output,
                            t!("sftp.session.error.rename"),
                            &format!("{error:#}"),
                            SftpRefresh::Remote,
                        );
                    }
                },
                SftpCommand::Shutdown => break,
            }
        }

        let _ = sftp.close().await;
        let _ = session.disconnect().await;
    });
}

async fn upload_path(sftp: &SftpClient, local: &str, remote: &str, is_dir: bool) -> Result<()> {
    if !is_dir {
        return sftp.upload(local, remote).await;
    }
    let mut stack = vec![(PathBuf::from(local), remote.to_string())];
    while let Some((local_dir, remote_dir)) = stack.pop() {
        let _ = sftp.create_dir(&remote_dir).await;
        let read_dir = std::fs::read_dir(&local_dir)
            .with_context(|| format!("Failed to read local directory {}", local_dir.display()))?;
        for entry in read_dir {
            let entry = entry.context("Failed to read local directory entry")?;
            let file_type = entry
                .file_type()
                .context("Failed to read local entry type")?;
            if file_type.is_symlink() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let remote_child = join_remote(&remote_dir, &name);
            if file_type.is_dir() {
                stack.push((entry.path(), remote_child));
            } else if file_type.is_file() {
                let local_child = entry.path().to_string_lossy().into_owned();
                sftp.upload(&local_child, &remote_child).await?;
            }
        }
    }
    Ok(())
}

async fn download_path(sftp: &SftpClient, remote: &str, local: &str, is_dir: bool) -> Result<()> {
    if !is_dir {
        return sftp.download(remote, local).await;
    }
    let mut stack = vec![(remote.to_string(), PathBuf::from(local))];
    while let Some((remote_dir, local_dir)) = stack.pop() {
        tokio::fs::create_dir_all(&local_dir)
            .await
            .with_context(|| format!("Failed to create local directory {}", local_dir.display()))?;
        let entries = sftp.list(&remote_dir).await?;
        for entry in entries {
            if entry.is_symlink {
                continue;
            }
            let remote_child = join_remote(&remote_dir, &entry.name);
            let local_child = local_dir.join(&entry.name);
            if entry.is_dir {
                stack.push((remote_child, local_child));
            } else {
                let local_child = local_child.to_string_lossy().into_owned();
                sftp.download(&remote_child, &local_child).await?;
            }
        }
    }
    Ok(())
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

async fn list_and_send(
    sftp: &SftpClient,
    path: &str,
    output: &UnboundedSender<SftpResponse>,
) -> anyhow::Result<String> {
    let resolved = sftp
        .canonicalize(path)
        .await
        .unwrap_or_else(|_| path.to_string());
    match sftp.list(&resolved).await {
        Ok(entries) => {
            let _ = output.send(SftpResponse::Listed {
                path: resolved.clone(),
                entries,
            });
            Ok(resolved)
        }
        Err(error) => {
            send_error(
                output,
                &t!("sftp.session.error.read_dir", path = path),
                &format!("{error:#}"),
                SftpRefresh::None,
            );
            Err(error)
        }
    }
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
