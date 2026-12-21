//! Streamable HTTP transport (POST + SSE) for the embedded MCP server.
//!
//! The server binds to loopback only and requires a Bearer token on every
//! request (except the health probe, which is still authenticated).

use std::sync::{Arc, RwLock};
use std::thread::JoinHandle;

use axum::body::Body;
use axum::extract::State;
use axum::http::{Request, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use tabby_core::mcp::McpSettings;
use tokio_util::sync::CancellationToken;

use crate::backend::McpBackend;
use crate::server::RabbyMcpServer;

/// Shared state checked by the bearer-token middleware.
#[derive(Clone)]
struct AuthState {
    token: Arc<String>,
}

/// A running MCP HTTP server bound to `127.0.0.1`.
pub struct RunningMcpServer {
    port: u16,
    cancel: CancellationToken,
    thread: Option<JoinHandle<()>>,
}

impl RunningMcpServer {
    /// Start the Streamable HTTP MCP server on loopback.
    ///
    /// `port == 0` binds an ephemeral port; the actual port is exposed via
    /// [`Self::port`].
    pub fn start(
        backend: Arc<dyn McpBackend>,
        settings: Arc<RwLock<McpSettings>>,
        port: u16,
        token: String,
    ) -> Result<Self, String> {
        if token.trim().is_empty() {
            return Err("MCP auth token must not be empty".into());
        }
        let cancel = CancellationToken::new();
        let thread_cancel = cancel.clone();
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<u16, String>>(1);

        let thread = std::thread::Builder::new()
            .name("tabby-mcp".into())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        let _ = ready_tx.send(Err(format!("failed to start MCP runtime: {error}")));
                        return;
                    }
                };
                runtime.block_on(async move {
                    let listener = match tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
                        Ok(listener) => listener,
                        Err(error) => {
                            let _ = ready_tx
                                .send(Err(format!("failed to bind 127.0.0.1:{port}: {error}")));
                            return;
                        }
                    };
                    let local_port = match listener.local_addr() {
                        Ok(addr) => addr.port(),
                        Err(error) => {
                            let _ = ready_tx
                                .send(Err(format!("failed to read local address: {error}")));
                            return;
                        }
                    };

                    let server = RabbyMcpServer::new(backend, settings);
                    let allowed_hosts = vec![
                        format!("127.0.0.1:{local_port}"),
                        format!("localhost:{local_port}"),
                        "127.0.0.1".to_string(),
                        "localhost".to_string(),
                    ];
                    let allowed_origins = vec![
                        format!("http://127.0.0.1:{local_port}"),
                        format!("http://localhost:{local_port}"),
                    ];
                    let config = StreamableHttpServerConfig::default()
                        .with_allowed_hosts(allowed_hosts)
                        .with_allowed_origins(allowed_origins)
                        .with_legacy_session_mode(true)
                        .with_sse_keep_alive(Some(std::time::Duration::from_secs(15)))
                        .with_cancellation_token(thread_cancel.clone());
                    let service: StreamableHttpService<RabbyMcpServer, LocalSessionManager> =
                        StreamableHttpService::new(
                            move || Ok(server.clone()),
                            Default::default(),
                            config,
                        );

                    let auth_state = AuthState {
                        token: Arc::new(token),
                    };
                    let router = Router::new()
                        .route_service("/mcp", service)
                        .route("/health", get(health))
                        .layer(middleware::from_fn_with_state(
                            auth_state.clone(),
                            require_bearer,
                        ))
                        .with_state(auth_state);

                    if ready_tx.send(Ok(local_port)).is_err() {
                        return;
                    }
                    tracing::info!("MCP server listening on http://127.0.0.1:{local_port}/mcp");
                    let serve = axum::serve(listener, router).with_graceful_shutdown(async move {
                        thread_cancel.cancelled_owned().await;
                    });
                    if let Err(error) = serve.await {
                        tracing::warn!("MCP server stopped with error: {error}");
                    }
                });
            })
            .map_err(|error| format!("failed to spawn MCP thread: {error}"))?;

        let bound_port = match ready_rx.recv() {
            Ok(Ok(port)) => port,
            Ok(Err(error)) => {
                let _ = thread.join();
                return Err(error);
            }
            Err(_) => return Err("MCP server exited before binding".into()),
        };

        Ok(Self {
            port: bound_port,
            cancel,
            thread: Some(thread),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn endpoint(&self) -> String {
        format!("http://127.0.0.1:{}/mcp", self.port)
    }

    /// Stop the server and wait for its thread to exit.
    pub fn stop(mut self) {
        self.cancel.cancel();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for RunningMcpServer {
    fn drop(&mut self) {
        self.cancel.cancel();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

async fn health(State(state): State<AuthState>) -> impl IntoResponse {
    axum::Json(serde_json::json!({
        "ok": true,
        "name": "rabby-terminal",
        "version": env!("CARGO_PKG_VERSION"),
        "auth": !state.token.is_empty(),
    }))
}

async fn require_bearer(
    State(state): State<AuthState>,
    request: Request<Body>,
    next: Next,
) -> Response {
    let authorized = request
        .headers()
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(|provided| constant_time_eq(provided.trim(), state.token.as_str()))
        .unwrap_or(false);
    if !authorized {
        return (
            StatusCode::UNAUTHORIZED,
            [(axum::http::header::WWW_AUTHENTICATE, "Bearer")],
            "Unauthorized: missing or invalid Bearer token",
        )
            .into_response();
    }
    next.run(request).await
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let left = a.as_bytes();
    let right = b.as_bytes();
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in left.iter().zip(right.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constant_time_eq_matches_only_equal_strings() {
        assert!(constant_time_eq("secret", "secret"));
        assert!(!constant_time_eq("secret", "secrex"));
        assert!(!constant_time_eq("secret", "secre"));
        assert!(!constant_time_eq("", "x"));
        assert!(constant_time_eq("", ""));
    }

    #[test]
    fn start_rejects_empty_token() {
        struct Noop;
        impl McpBackend for Noop {
            fn list_tabs(
                &self,
            ) -> crate::backend::BoxFuture<'_, Result<Vec<crate::backend::TabInfo>, String>>
            {
                Box::pin(async { Ok(Vec::new()) })
            }
            fn get_screen(
                &self,
                _tab_id: Option<String>,
                _max_lines: Option<usize>,
                _include_scrollback: bool,
            ) -> crate::backend::BoxFuture<'_, Result<String, String>> {
                Box::pin(async { Ok(String::new()) })
            }
            fn open_local_tab(
                &self,
            ) -> crate::backend::BoxFuture<'_, Result<crate::backend::TabInfo, String>>
            {
                Box::pin(async { Err("unused".into()) })
            }
            fn open_profile(
                &self,
                _id_or_name: String,
            ) -> crate::backend::BoxFuture<'_, Result<crate::backend::TabInfo, String>>
            {
                Box::pin(async { Err("unused".into()) })
            }
            fn select_tab(
                &self,
                _tab_id: String,
            ) -> crate::backend::BoxFuture<'_, Result<(), String>> {
                Box::pin(async { Ok(()) })
            }
            fn close_tab(
                &self,
                _tab_id: String,
            ) -> crate::backend::BoxFuture<'_, Result<(), String>> {
                Box::pin(async { Ok(()) })
            }
            fn list_profiles(
                &self,
            ) -> crate::backend::BoxFuture<'_, Result<Vec<crate::backend::ProfileInfo>, String>>
            {
                Box::pin(async { Ok(Vec::new()) })
            }
            fn run_command(
                &self,
                _tab_id: Option<String>,
                _command: String,
                _cwd: Option<String>,
                _timeout_ms: u64,
            ) -> crate::backend::BoxFuture<'_, Result<crate::backend::ExecResult, String>>
            {
                Box::pin(async { Ok(crate::backend::ExecResult::default()) })
            }
        }
        let result = RunningMcpServer::start(
            Arc::new(Noop),
            Arc::new(RwLock::new(McpSettings::default())),
            0,
            String::new(),
        );
        assert!(result.is_err());
    }
}
