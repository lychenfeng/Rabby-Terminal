//! End-to-end check for interactive password retry: when the server rejects
//! the first password, the client keeps the transport open and can authenticate
//! with a second password on the same connection.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use rabby_ssh::{KnownHosts, SshConnectError, SshCredentials, SshSession};
use russh::keys::ssh_key::{Algorithm, PrivateKey};
use russh::server::{Auth, Handler as ServerHandler, Msg, Response, Session};
use russh::{Channel, ChannelId, MethodSet};

#[derive(Clone)]
struct TestServer {
    accepted: Arc<AtomicUsize>,
    password: &'static str,
    keyboard_interactive: bool,
    prompts: Arc<AtomicUsize>,
}

impl russh::server::Server for TestServer {
    type Handler = Self;
    fn new_client(&mut self, _: Option<std::net::SocketAddr>) -> Self {
        self.clone()
    }
}

impl TestServer {
    fn new(password: &'static str, keyboard_interactive: bool) -> Self {
        Self {
            accepted: Arc::new(AtomicUsize::new(0)),
            password,
            keyboard_interactive,
            prompts: Arc::new(AtomicUsize::new(0)),
        }
    }
}

#[async_trait]
impl ServerHandler for TestServer {
    type Error = russh::Error;

    async fn auth_password(&mut self, _user: &str, password: &str) -> Result<Auth, Self::Error> {
        // In keyboard-interactive mode the password method is always rejected
        // so the test can observe the client falling back to k-i.
        if !self.keyboard_interactive && password == self.password {
            self.accepted.fetch_add(1, Ordering::SeqCst);
            Ok(Auth::Accept)
        } else if self.keyboard_interactive {
            Ok(Auth::Reject {
                proceed_with_methods: Some(MethodSet::KEYBOARD_INTERACTIVE),
            })
        } else {
            Ok(Auth::Reject {
                proceed_with_methods: Some(MethodSet::PASSWORD),
            })
        }
    }

    async fn auth_keyboard_interactive(
        &mut self,
        _user: &str,
        _submethods: &str,
        response: Option<Response<'async_trait>>,
    ) -> Result<Auth, Self::Error> {
        if !self.keyboard_interactive {
            return Ok(Auth::Reject {
                proceed_with_methods: Some(MethodSet::PASSWORD),
            });
        }
        match response {
            None => {
                // First step: ask for a password prompt.
                self.prompts.fetch_add(1, Ordering::SeqCst);
                Ok(Auth::Partial {
                    name: std::borrow::Cow::Borrowed("Password"),
                    instructions: std::borrow::Cow::Borrowed(""),
                    prompts: std::borrow::Cow::Borrowed(&[(
                        std::borrow::Cow::Borrowed("Password: "),
                        false,
                    )]),
                })
            }
            Some(mut response) => {
                // Second step: check the answer sent by the client.
                let answer = response.next();
                if answer.as_deref() == Some(self.password.as_bytes()) {
                    self.accepted.fetch_add(1, Ordering::SeqCst);
                    Ok(Auth::Accept)
                } else {
                    Ok(Auth::Reject {
                        proceed_with_methods: Some(MethodSet::KEYBOARD_INTERACTIVE),
                    })
                }
            }
        }
    }

    async fn channel_open_session(
        &mut self,
        _channel: Channel<Msg>,
        _session: &mut Session,
    ) -> Result<bool, Self::Error> {
        Ok(true)
    }

    async fn exec_request(
        &mut self,
        channel: ChannelId,
        _data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.data(channel, b"pong".to_vec().into())?;
        session.exit_status_request(channel, 0)?;
        session.eof(channel)?;
        session.close(channel)?;
        Ok(())
    }
}

async fn spawn_server(server: TestServer) -> u16 {
    let key = PrivateKey::random(
        &mut russh::keys::ssh_key::rand_core::OsRng,
        Algorithm::Ed25519,
    )
    .expect("generate host key");
    let mut config = russh::server::Config::default();
    config.keys.push(key);
    config.auth_rejection_time = Duration::from_millis(50);
    config.auth_rejection_time_initial = Some(Duration::from_millis(10));
    let config = Arc::new(config);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().unwrap().port();

    tokio::spawn(async move {
        loop {
            let Ok((socket, _)) = listener.accept().await else {
                break;
            };
            if let Ok(stream) =
                russh::server::run_stream(config.clone(), socket, server.clone()).await
            {
                tokio::spawn(async move {
                    let _ = stream.await;
                });
            }
        }
    });
    port
}

fn accept_any_host() -> Arc<Mutex<KnownHosts>> {
    Arc::new(Mutex::new(KnownHosts::new()))
}

/// Serializes tests that override `HOME` so they do not interfere with each
/// other while writing `known_hosts` files.
static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[tokio::test]
async fn retry_password_reuses_open_connection() {
    let _lock = ENV_LOCK.lock().await;
    let home = tempfile::tempdir().unwrap();
    let _home = EnvGuard::set("HOME", home.path());
    let server = TestServer::new("correct", false);
    let port = spawn_server(server.clone()).await;

    let error = match SshSession::connect_accepting_new_hosts(
        "127.0.0.1",
        port,
        "alice",
        SshCredentials::Password("wrong".to_string()),
        accept_any_host(),
    )
    .await
    {
        Ok(_) => panic!("wrong password must not succeed"),
        Err(error) => error,
    };
    assert!(matches!(error, SshConnectError::Auth { .. }));

    let mut session = SshSession::retry_password(error, "correct")
        .await
        .expect("second password should authenticate on the same connection");
    let output = session.exec("ping").await.expect("exec");
    assert_eq!(String::from_utf8_lossy(&output), "pong");
    assert_eq!(server.accepted.load(Ordering::SeqCst), 1);
    let _ = session.disconnect().await;
}

#[tokio::test]
async fn retry_password_can_fail_again_and_succeed_later() {
    let _lock = ENV_LOCK.lock().await;
    let home = tempfile::tempdir().unwrap();
    let _home = EnvGuard::set("HOME", home.path());
    let server = TestServer::new("correct", false);
    let port = spawn_server(server.clone()).await;

    let error = match SshSession::connect_accepting_new_hosts(
        "127.0.0.1",
        port,
        "alice",
        SshCredentials::Password("wrong".to_string()),
        accept_any_host(),
    )
    .await
    {
        Ok(_) => panic!("wrong password must not succeed"),
        Err(error) => error,
    };

    let error = match SshSession::retry_password(error, "still-wrong").await {
        Ok(_) => panic!("wrong password must not succeed"),
        Err(error) => error,
    };
    assert!(matches!(error, SshConnectError::Auth { .. }));

    let mut session = SshSession::retry_password(error, "correct")
        .await
        .expect("third attempt should authenticate");
    let output = session.exec("ping").await.expect("exec");
    assert_eq!(String::from_utf8_lossy(&output), "pong");
    assert_eq!(server.accepted.load(Ordering::SeqCst), 1);
    let _ = session.disconnect().await;
}

// ---------------------------------------------------------------------------
// Host key change detection
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct HostKeyServer;

impl russh::server::Server for HostKeyServer {
    type Handler = HostKeyServerHandler;
    fn new_client(&mut self, _: Option<std::net::SocketAddr>) -> Self::Handler {
        HostKeyServerHandler
    }
}

struct HostKeyServerHandler;

#[async_trait]
impl ServerHandler for HostKeyServerHandler {
    type Error = russh::Error;

    async fn auth_password(&mut self, _user: &str, _password: &str) -> Result<Auth, Self::Error> {
        Ok(Auth::Accept)
    }
}

async fn spawn_host_key_server(key: PrivateKey) -> u16 {
    let mut config = russh::server::Config::default();
    config.keys.push(key);
    config.auth_rejection_time = Duration::from_millis(20);
    let config = Arc::new(config);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = HostKeyServer;
    tokio::spawn(async move {
        loop {
            let Ok((socket, _)) = listener.accept().await else {
                break;
            };
            let mut srv = server.clone();
            let handler = russh::server::Server::new_client(&mut srv, None);
            let cfg = config.clone();
            if let Ok(stream) = russh::server::run_stream(cfg, socket, handler).await {
                tokio::spawn(async move {
                    let _ = stream.await;
                });
            }
        }
    });
    port
}

/// Restores an environment variable on drop, even if a test panics.
struct EnvGuard {
    key: &'static str,
    previous: Option<std::ffi::OsString>,
}

impl EnvGuard {
    fn set(key: &'static str, value: impl AsRef<std::ffi::OsStr>) -> Self {
        let previous = std::env::var_os(key);
        std::env::set_var(key, value);
        Self { key, previous }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        match self.previous.take() {
            Some(value) => std::env::set_var(self.key, value),
            None => std::env::remove_var(self.key),
        }
    }
}

#[tokio::test]
async fn host_key_change_is_reported_with_both_keys() {
    let _lock = ENV_LOCK.lock().await;
    let old_key = PrivateKey::random(
        &mut russh::keys::ssh_key::rand_core::OsRng,
        Algorithm::Ed25519,
    )
    .unwrap();
    let new_key = PrivateKey::random(
        &mut russh::keys::ssh_key::rand_core::OsRng,
        Algorithm::Ed25519,
    )
    .unwrap();

    // Start the server with the NEW key, then record the OLD key for its port
    // in an isolated HOME so the handler's ~/.ssh/known_hosts is ours.
    let port = spawn_host_key_server(new_key.clone()).await;
    let home = tempfile::tempdir().unwrap();
    let known_hosts = home.path().join(".ssh").join("known_hosts");
    std::fs::create_dir_all(known_hosts.parent().unwrap()).unwrap();
    std::fs::write(
        &known_hosts,
        format!(
            "[127.0.0.1]:{port} {}\n",
            old_key.public_key().to_openssh().unwrap().trim_end()
        ),
    )
    .unwrap();

    let _guard = EnvGuard::set("HOME", home.path());

    let result = SshSession::connect_accepting_new_hosts(
        "127.0.0.1",
        port,
        "alice",
        SshCredentials::Password("pw".to_string()),
        accept_any_host(),
    )
    .await;

    let error = match result {
        Ok(_) => panic!("changed host key must be rejected"),
        Err(error) => error.into_anyhow(),
    };
    let mismatch = rabby_ssh::host_key_mismatch_from_error(&error)
        .expect("host key mismatch details must be extractable");
    assert_eq!(
        mismatch.recorded_keys.len(),
        1,
        "recorded key must be reported"
    );
    let presented_fingerprint = new_key
        .public_key()
        .fingerprint(russh::keys::ssh_key::HashAlg::Sha256)
        .to_string();
    assert_eq!(mismatch.presented_fingerprint, presented_fingerprint);
    assert_ne!(mismatch.recorded_keys[0], mismatch.presented_key);
}
