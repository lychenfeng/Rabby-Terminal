//! End-to-end tests for the embedded Streamable HTTP MCP server.

use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use serde_json::{json, Value};
use tabby_core::mcp::McpSettings;
use tabby_mcp::backend::{BoxFuture, ExecResult, McpBackend, ProfileInfo, TabInfo};
use tabby_mcp::RunningMcpServer;

const TOKEN: &str = "test-token-0123456789abcdef";

#[derive(Clone, Default)]
struct MockState {
    tabs: Vec<TabInfo>,
    screen: String,
    profiles: Vec<ProfileInfo>,
    commands: Arc<Mutex<Vec<String>>>,
    close_calls: Arc<Mutex<Vec<String>>>,
}

#[derive(Clone)]
struct MockBackend {
    state: Arc<Mutex<MockState>>,
}

impl MockBackend {
    fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(MockState {
                tabs: vec![TabInfo {
                    id: "tab-1".into(),
                    title: "Local".into(),
                    kind: "local".into(),
                    active: true,
                    cols: 80,
                    rows: 24,
                }],
                screen: "hello from screen".into(),
                profiles: vec![ProfileInfo {
                    id: "p1".into(),
                    name: "Prod".into(),
                    kind: "ssh".into(),
                    host: Some("example.com".into()),
                    port: Some(22),
                    user: Some("alice".into()),
                    group: None,
                }],
                ..Default::default()
            })),
        }
    }
}

impl McpBackend for MockBackend {
    fn list_tabs(&self) -> BoxFuture<'_, Result<Vec<TabInfo>, String>> {
        let tabs = self.state.lock().unwrap().tabs.clone();
        Box::pin(async move { Ok(tabs) })
    }

    fn get_screen(
        &self,
        _tab_id: Option<String>,
        _max_lines: Option<usize>,
        _include_scrollback: bool,
    ) -> BoxFuture<'_, Result<String, String>> {
        let screen = self.state.lock().unwrap().screen.clone();
        Box::pin(async move { Ok(screen) })
    }

    fn open_local_tab(&self) -> BoxFuture<'_, Result<TabInfo, String>> {
        Box::pin(async {
            Ok(TabInfo {
                id: "tab-new".into(),
                title: "Local".into(),
                kind: "local".into(),
                active: true,
                cols: 80,
                rows: 24,
            })
        })
    }

    fn open_profile(&self, id_or_name: String) -> BoxFuture<'_, Result<TabInfo, String>> {
        Box::pin(async move {
            Ok(TabInfo {
                id: "tab-profile".into(),
                title: id_or_name,
                kind: "ssh".into(),
                active: true,
                cols: 80,
                rows: 24,
            })
        })
    }

    fn select_tab(&self, _tab_id: String) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }

    fn close_tab(&self, tab_id: String) -> BoxFuture<'_, Result<(), String>> {
        self.state
            .lock()
            .unwrap()
            .close_calls
            .lock()
            .unwrap()
            .push(tab_id);
        Box::pin(async { Ok(()) })
    }

    fn list_profiles(&self) -> BoxFuture<'_, Result<Vec<ProfileInfo>, String>> {
        let profiles = self.state.lock().unwrap().profiles.clone();
        Box::pin(async move { Ok(profiles) })
    }

    fn run_command(
        &self,
        _tab_id: Option<String>,
        command: String,
        _cwd: Option<String>,
        _timeout_ms: u64,
    ) -> BoxFuture<'_, Result<ExecResult, String>> {
        self.state
            .lock()
            .unwrap()
            .commands
            .lock()
            .unwrap()
            .push(command.clone());
        Box::pin(async move {
            if command.contains("fail") {
                Ok(ExecResult {
                    stdout: String::new(),
                    stderr: "boom".into(),
                    exit_code: Some(2),
                    signal: None,
                    timed_out: false,
                    truncated: false,
                    error: None,
                })
            } else {
                Ok(ExecResult {
                    stdout: format!("ran: {command}"),
                    stderr: String::new(),
                    exit_code: Some(0),
                    signal: None,
                    timed_out: false,
                    truncated: false,
                    error: None,
                })
            }
        })
    }
}

fn start_server(settings: McpSettings) -> (RunningMcpServer, String, MockBackend) {
    let backend = MockBackend::new();
    let server = RunningMcpServer::start(
        Arc::new(backend.clone()),
        Arc::new(RwLock::new(settings)),
        0,
        TOKEN.to_string(),
    )
    .expect("server start");
    let endpoint = server.endpoint();
    (server, endpoint, backend)
}

fn parse_sse_or_json(body: &str) -> Vec<Value> {
    let trimmed = body.trim();
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
            return vec![value];
        }
    }
    let mut messages = Vec::new();
    for line in body.lines() {
        if let Some(data) = line.strip_prefix("data:") {
            let data = data.trim();
            if data.is_empty() {
                continue;
            }
            if let Ok(value) = serde_json::from_str::<Value>(data) {
                messages.push(value);
            }
        }
    }
    messages
}

async fn post(
    client: &reqwest::Client,
    endpoint: &str,
    session: Option<&str>,
    body: Value,
) -> reqwest::Response {
    let mut request = client
        .post(endpoint)
        .header("Authorization", format!("Bearer {TOKEN}"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream");
    if let Some(session) = session {
        request = request.header("Mcp-Session-Id", session);
    }
    request
        .body(body.to_string())
        .send()
        .await
        .expect("request")
}

async fn initialize(client: &reqwest::Client, endpoint: &str) -> String {
    let response = post(
        client,
        endpoint,
        None,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": {"name": "test", "version": "1.0"}
            }
        }),
    )
    .await;
    assert_eq!(response.status(), 200);
    let session = response
        .headers()
        .get("Mcp-Session-Id")
        .expect("session id header")
        .to_str()
        .unwrap()
        .to_string();
    let body = response.text().await.unwrap();
    let messages = parse_sse_or_json(&body);
    assert!(
        messages
            .iter()
            .any(|m| m["result"]["serverInfo"]["name"] == "rabby-terminal"),
        "initialize result missing: {body}"
    );
    let notification = post(
        client,
        endpoint,
        Some(&session),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    )
    .await;
    assert!(notification.status().is_success());
    session
}

async fn call_tool(
    client: &reqwest::Client,
    endpoint: &str,
    session: &str,
    name: &str,
    arguments: Value,
) -> Value {
    let response = post(
        client,
        endpoint,
        Some(session),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {"name": name, "arguments": arguments}
        }),
    )
    .await;
    assert_eq!(response.status(), 200);
    let body = response.text().await.unwrap();
    let messages = parse_sse_or_json(&body);
    messages
        .into_iter()
        .find(|m| m.get("id") == Some(&json!(2)))
        .unwrap_or_else(|| panic!("no tools/call response in {body}"))
}

fn tool_text(response: &Value) -> String {
    response["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

fn tool_is_error(response: &Value) -> bool {
    response["result"]["isError"] == json!(true)
}

#[tokio::test]
async fn rejects_requests_without_valid_token() {
    let (server, endpoint, _backend) = start_server(McpSettings::default());
    let client = reqwest::Client::new();
    let response = client
        .post(&endpoint)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .body(r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);

    let response = client
        .get(endpoint.replace("/mcp", "/health"))
        .header("Authorization", "Bearer wrong-token")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);

    let response = client
        .get(endpoint.replace("/mcp", "/health"))
        .header("Authorization", format!("Bearer {TOKEN}"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    server.stop();
}

#[tokio::test]
async fn lists_all_tools_and_read_only_tools_work() {
    let (server, endpoint, _backend) = start_server(McpSettings::default());
    let client = reqwest::Client::new();
    let session = initialize(&client, &endpoint).await;

    let response = post(
        &client,
        &endpoint,
        Some(&session),
        json!({"jsonrpc": "2.0", "id": 10, "method": "tools/list"}),
    )
    .await;
    let body = response.text().await.unwrap();
    let messages = parse_sse_or_json(&body);
    let tools = messages
        .iter()
        .find(|m| m.get("id") == Some(&json!(10)))
        .and_then(|m| m["result"]["tools"].as_array())
        .cloned()
        .unwrap_or_default();
    let names: Vec<String> = tools
        .iter()
        .filter_map(|tool| tool["name"].as_str().map(str::to_string))
        .collect();
    for expected in [
        "list_tabs",
        "get_screen",
        "run_command",
        "list_profiles",
        "open_profile",
        "new_local_tab",
        "select_tab",
        "close_tab",
    ] {
        assert!(
            names.contains(&expected.to_string()),
            "missing tool {expected}: {names:?}"
        );
    }

    let tabs = call_tool(&client, &endpoint, &session, "list_tabs", json!({})).await;
    assert!(!tool_is_error(&tabs));
    assert!(tool_text(&tabs).contains("tab-1"));

    let screen = call_tool(&client, &endpoint, &session, "get_screen", json!({})).await;
    assert_eq!(tool_text(&screen), "hello from screen");

    let profiles = call_tool(&client, &endpoint, &session, "list_profiles", json!({})).await;
    let text = tool_text(&profiles);
    assert!(text.contains("Prod"));
    assert!(!text.to_lowercase().contains("password"));
    server.stop();
}

#[tokio::test]
async fn run_command_enforces_denylist_and_returns_exact_output() {
    let settings = McpSettings::default();
    let (server, endpoint, backend) = start_server(settings);
    let client = reqwest::Client::new();
    let session = initialize(&client, &endpoint).await;

    let allowed = call_tool(
        &client,
        &endpoint,
        &session,
        "run_command",
        json!({"command": "echo hi"}),
    )
    .await;
    assert!(!tool_is_error(&allowed), "{allowed}");
    let result: Value = serde_json::from_str(&tool_text(&allowed)).unwrap();
    assert_eq!(result["stdout"], "ran: echo hi");
    assert_eq!(result["exit_code"], 0);

    let denied = call_tool(
        &client,
        &endpoint,
        &session,
        "run_command",
        json!({"command": "sudo rm -rf /"}),
    )
    .await;
    assert!(tool_is_error(&denied), "{denied}");
    assert!(tool_text(&denied).contains("denied"));
    assert_eq!(
        backend.state.lock().unwrap().commands.lock().unwrap().len(),
        1
    );
    server.stop();
}

#[tokio::test]
async fn run_command_splits_compound_commands() {
    let settings = McpSettings::default();
    let (server, endpoint, backend) = start_server(settings);
    let client = reqwest::Client::new();
    let session = initialize(&client, &endpoint).await;

    let denied = call_tool(
        &client,
        &endpoint,
        &session,
        "run_command",
        json!({"command": "echo hi; sudo whoami"}),
    )
    .await;
    assert!(tool_is_error(&denied));
    assert!(backend
        .state
        .lock()
        .unwrap()
        .commands
        .lock()
        .unwrap()
        .is_empty());

    let failed = call_tool(
        &client,
        &endpoint,
        &session,
        "run_command",
        json!({"command": "echo fail"}),
    )
    .await;
    let result: Value = serde_json::from_str(&tool_text(&failed)).unwrap();
    assert_eq!(result["stderr"], "boom");
    assert_eq!(result["exit_code"], 2);
    server.stop();
}

#[tokio::test]
async fn allowlist_and_session_control_and_read_only_policy() {
    let settings = McpSettings {
        policy: "allowlist".into(),
        allow: vec!["echo *".into()],
        deny: vec![],
        allow_session_control: false,
        ..McpSettings::default()
    };
    let (server, endpoint, _backend) = start_server(settings);
    let client = reqwest::Client::new();
    let session = initialize(&client, &endpoint).await;

    let allowed = call_tool(
        &client,
        &endpoint,
        &session,
        "run_command",
        json!({"command": "echo ok"}),
    )
    .await;
    assert!(!tool_is_error(&allowed));

    let denied = call_tool(
        &client,
        &endpoint,
        &session,
        "run_command",
        json!({"command": "ls"}),
    )
    .await;
    assert!(tool_is_error(&denied));

    let closed = call_tool(
        &client,
        &endpoint,
        &session,
        "close_tab",
        json!({"tab_id": "tab-1"}),
    )
    .await;
    assert!(tool_is_error(&closed));
    assert!(tool_text(&closed).contains("session control"));

    let opened = call_tool(&client, &endpoint, &session, "new_local_tab", json!({})).await;
    assert!(tool_is_error(&opened));
    server.stop();
}

#[tokio::test]
async fn settings_update_at_runtime_is_honored() {
    let settings = Arc::new(RwLock::new(McpSettings::default()));
    let backend = MockBackend::new();
    let server =
        RunningMcpServer::start(Arc::new(backend), settings.clone(), 0, TOKEN.to_string()).unwrap();
    let endpoint = server.endpoint();
    let client = reqwest::Client::new();
    let session = initialize(&client, &endpoint).await;

    let before = call_tool(
        &client,
        &endpoint,
        &session,
        "run_command",
        json!({"command": "echo hi"}),
    )
    .await;
    assert!(!tool_is_error(&before));

    settings.write().unwrap().policy = "read_only".into();
    let after = call_tool(
        &client,
        &endpoint,
        &session,
        "run_command",
        json!({"command": "echo hi"}),
    )
    .await;
    assert!(tool_is_error(&after));
    server.stop();
}

#[tokio::test]
async fn rejects_browser_origin_header() {
    let (server, endpoint, _backend) = start_server(McpSettings::default());
    let client = reqwest::Client::new();
    let response = client
        .post(&endpoint)
        .header("Authorization", format!("Bearer {TOKEN}"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .header("Origin", "https://evil.example")
        .body(
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2025-03-26",
                    "capabilities": {},
                    "clientInfo": {"name": "evil", "version": "1"}
                }
            })
            .to_string(),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 403);
    server.stop();
}

#[tokio::test]
async fn rejects_dns_rebinding_host_header() {
    let (server, endpoint, _backend) = start_server(McpSettings::default());
    let client = reqwest::Client::new();
    let response = client
        .post(&endpoint)
        .header("Authorization", format!("Bearer {TOKEN}"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .header("Host", "attacker.example:1234")
        .body(
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2025-03-26",
                    "capabilities": {},
                    "clientInfo": {"name": "evil", "version": "1"}
                }
            })
            .to_string(),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 403);
    server.stop();
}

#[tokio::test]
async fn unreachable_server_does_not_hang_tests() {
    let (server, endpoint, _backend) = start_server(McpSettings::default());
    assert!(endpoint.contains("127.0.0.1"));
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let health = client
        .get(endpoint.replace("/mcp", "/health"))
        .header("Authorization", format!("Bearer {TOKEN}"))
        .send()
        .await
        .unwrap();
    assert_eq!(health.status(), 200);
    server.stop();
}
