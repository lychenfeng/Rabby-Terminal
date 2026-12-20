use std::sync::{Arc, Mutex};

use tabby_ssh::{KnownHosts, SftpClient, SftpEntry, SshSession};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::session::{resolve_credentials, SshLaunchConfig};

/// Commands sent from the SFTP tab to its background session.
pub enum SftpCommand {
    List(String),
    Download { remote: String, local: String },
    Upload { local: String, remote: String },
    CreateDir(String),
    Remove { path: String, is_dir: bool },
    Rename { old: String, new: String },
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
        refresh: bool,
    },
    Error {
        context: String,
        message: String,
        refresh: bool,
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
            send_error(&output, "无法启动 SFTP 运行时", &format!("{error:#}"), false);
            return;
        }
    };

    runtime.block_on(async move {
        let credentials = match resolve_credentials(&config) {
            Ok(credentials) => credentials,
            Err(error) => {
                send_error(&output, "连接失败", &format!("{error:#}"), false);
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
                send_error(&output, "连接失败", &format!("{error:#}"), false);
                return;
            }
        };

        let sftp = match session.open_sftp().await {
            Ok(sftp) => sftp,
            Err(error) => {
                send_error(&output, "打开 SFTP 失败", &format!("{error:#}"), false);
                let _ = session.disconnect().await;
                return;
            }
        };

        let initial_path = match sftp.canonicalize(".").await {
            Ok(path) => path,
            Err(error) => {
                send_error(&output, "无法获取远程主目录", &format!("{error:#}"), false);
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
                SftpCommand::Download { remote, local } => match sftp.download(&remote, &local).await {
                    Ok(()) => {
                        let _ = output.send(SftpResponse::OperationDone {
                            message: format!("已下载到 {local}"),
                            refresh: false,
                        });
                    }
                    Err(error) => {
                        send_error(&output, "下载失败", &format!("{error:#}"), false);
                    }
                },
                SftpCommand::Upload { local, remote } => match sftp.upload(&local, &remote).await {
                    Ok(()) => {
                        let _ = output.send(SftpResponse::OperationDone {
                            message: format!("已上传 {remote}"),
                            refresh: true,
                        });
                        if let Ok(resolved) = list_and_send(&sftp, &current_path, &output).await {
                            current_path = resolved;
                        }
                    }
                    Err(error) => {
                        send_error(&output, "上传失败", &format!("{error:#}"), false);
                    }
                },
                SftpCommand::CreateDir(path) => match sftp.create_dir(&path).await {
                    Ok(()) => {
                        let _ = output.send(SftpResponse::OperationDone {
                            message: format!("已创建文件夹 {path}"),
                            refresh: true,
                        });
                        if let Ok(resolved) = list_and_send(&sftp, &current_path, &output).await {
                            current_path = resolved;
                        }
                    }
                    Err(error) => {
                        send_error(&output, "创建文件夹失败", &format!("{error:#}"), true);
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
                                message: format!("已删除 {path}"),
                                refresh: true,
                            });
                            if let Ok(resolved) = list_and_send(&sftp, &current_path, &output).await
                            {
                                current_path = resolved;
                            }
                        }
                        Err(error) => {
                            send_error(&output, "删除失败", &format!("{error:#}"), true);
                        }
                    }
                }
                SftpCommand::Rename { old, new } => match sftp.rename(&old, &new).await {
                    Ok(()) => {
                        let _ = output.send(SftpResponse::OperationDone {
                            message: format!("已重命名为 {new}"),
                            refresh: true,
                        });
                        if let Ok(resolved) = list_and_send(&sftp, &current_path, &output).await {
                            current_path = resolved;
                        }
                    }
                    Err(error) => {
                        send_error(&output, "重命名失败", &format!("{error:#}"), true);
                    }
                },
                SftpCommand::Shutdown => break,
            }
        }

        let _ = sftp.close().await;
        let _ = session.disconnect().await;
    });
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
                &format!("无法读取目录 {path}"),
                &format!("{error:#}"),
                false,
            );
            Err(error)
        }
    }
}

fn send_error(
    output: &UnboundedSender<SftpResponse>,
    context: &str,
    message: &str,
    refresh: bool,
) {
    let _ = output.send(SftpResponse::Error {
        context: context.to_string(),
        message: message.to_string(),
        refresh,
    });
}
