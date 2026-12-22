//! `rmcp::ServerHandler` implementation exposing Rabby Terminal tools.

use std::sync::{Arc, RwLock};

use rmcp::model::*;
use rmcp::{ErrorData as McpError, RoleServer, ServerHandler};
use serde_json::{json, Map, Value};
use rabby_core::mcp::{check_command, McpSettings};

use crate::backend::{ExecResult, McpBackend};

/// Default command timeout for `run_command` (milliseconds).
pub const DEFAULT_COMMAND_TIMEOUT_MS: u64 = 30_000;
/// Maximum allowed command timeout (milliseconds).
pub const MAX_COMMAND_TIMEOUT_MS: u64 = 600_000;

/// MCP server handler backed by a host [`McpBackend`] and live settings.
#[derive(Clone)]
pub struct RabbyMcpServer {
    backend: Arc<dyn McpBackend>,
    settings: Arc<RwLock<McpSettings>>,
}

impl RabbyMcpServer {
    pub fn new(backend: Arc<dyn McpBackend>, settings: Arc<RwLock<McpSettings>>) -> Self {
        Self { backend, settings }
    }

    fn current_settings(&self) -> McpSettings {
        self.settings
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn session_control_allowed(&self) -> Result<(), Box<CallToolResult>> {
        if self.current_settings().allow_session_control {
            Ok(())
        } else {
            Err(Box::new(tool_error(
                "session control tools are disabled in MCP settings",
            )))
        }
    }
}

pub fn tool_definitions() -> Vec<Tool> {
    let empty_schema = json!({"type": "object", "properties": {}});
    vec![
        Tool::new(
            "list_tabs",
            "List open terminal tabs in Rabby Terminal, including id, title, session type, \
             active state and dimensions.",
            to_schema(empty_schema.clone()),
        ),
        Tool::new(
            "get_screen",
            "Read the text content of a terminal tab's visible screen. Optionally include \
             scrollback history and limit the number of lines.",
            to_schema(json!({
                "type": "object",
                "properties": {
                    "tab_id": {"type": "string", "description": "Tab id; defaults to the active tab"},
                    "max_lines": {"type": "integer", "minimum": 1, "description": "Maximum lines to return (from the end)"},
                    "include_scrollback": {"type": "boolean", "description": "Include scrollback history when true"}
                }
            })),
        ),
        Tool::new(
            "run_command",
            "Execute a shell command and capture its exact stdout, stderr and exit code. \
             Local execution is used unless tab_id refers to an SSH tab, in which case the \
             command runs on the remote host through an SSH exec channel. Commands are \
             subject to the configured MCP allow/deny policy.",
            to_schema(json!({
                "type": "object",
                "properties": {
                    "command": {"type": "string", "description": "Shell command line to execute"},
                    "tab_id": {"type": "string", "description": "Optional SSH tab id to run the command on"},
                    "cwd": {"type": "string", "description": "Local working directory (ignored for SSH tabs)"},
                    "timeout_ms": {"type": "integer", "minimum": 1, "maximum": MAX_COMMAND_TIMEOUT_MS, "description": "Timeout in milliseconds (default 30000)"}
                },
                "required": ["command"]
            })),
        ),
        Tool::new(
            "list_profiles",
            "List saved connection profiles (id, name, type, host, port, user, group). \
             Credentials are never included.",
            to_schema(empty_schema.clone()),
        ),
        Tool::new(
            "open_profile",
            "Open a saved connection profile in a new terminal tab, by profile id or name.",
            to_schema(json!({
                "type": "object",
                "properties": {
                    "profile_id": {"type": "string", "description": "Profile id"},
                    "name": {"type": "string", "description": "Profile name (used when profile_id is absent)"}
                }
            })),
        ),
        Tool::new(
            "new_local_tab",
            "Open a new local terminal tab.",
            to_schema(empty_schema.clone()),
        ),
        Tool::new(
            "select_tab",
            "Switch the active tab to the given tab id.",
            to_schema(json!({
                "type": "object",
                "properties": {"tab_id": {"type": "string", "description": "Tab id to activate"}},
                "required": ["tab_id"]
            })),
        ),
        Tool::new(
            "close_tab",
            "Close the terminal tab with the given tab id.",
            to_schema(json!({
                "type": "object",
                "properties": {"tab_id": {"type": "string", "description": "Tab id to close"}},
                "required": ["tab_id"]
            })),
        ),
    ]
}

fn to_schema(value: Value) -> Arc<Map<String, Value>> {
    Arc::new(value.as_object().cloned().unwrap_or_default())
}

fn tool_error(message: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(message.into())])
}

fn tool_text(text: impl Into<String>) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(text.into())])
}

fn tool_json<T: serde::Serialize>(value: &T) -> CallToolResult {
    match serde_json::to_value(value) {
        Ok(json) => CallToolResult::structured(json),
        Err(error) => tool_error(format!("failed to serialize result: {error}")),
    }
}

fn param_str(args: &Map<String, Value>, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn param_u64(args: &Map<String, Value>, key: &str) -> Option<u64> {
    args.get(key).and_then(Value::as_u64)
}

fn param_bool(args: &Map<String, Value>, key: &str) -> Option<bool> {
    args.get(key).and_then(Value::as_bool)
}

impl RabbyMcpServer {
    async fn dispatch(
        &self,
        name: &str,
        args: Map<String, Value>,
    ) -> Result<CallToolResult, McpError> {
        let settings = self.current_settings();
        match name {
            "list_tabs" => match self.backend.list_tabs().await {
                Ok(tabs) => Ok(tool_json(&tabs)),
                Err(error) => Ok(tool_error(error)),
            },
            "get_screen" => {
                let tab_id = param_str(&args, "tab_id");
                let max_lines = param_u64(&args, "max_lines").map(|n| n as usize);
                let include_scrollback = param_bool(&args, "include_scrollback").unwrap_or(false);
                match self
                    .backend
                    .get_screen(tab_id, max_lines, include_scrollback)
                    .await
                {
                    Ok(text) => Ok(tool_text(text)),
                    Err(error) => Ok(tool_error(error)),
                }
            }
            "run_command" => {
                let Some(command) = param_str(&args, "command") else {
                    return Ok(tool_error("missing required parameter `command`"));
                };
                match check_command(&settings, &command) {
                    rabby_core::mcp::CommandDecision::Denied(reason) => {
                        tracing::info!(tool = "run_command", command = %command, "MCP command denied: {reason}");
                        Ok(tool_error(reason))
                    }
                    rabby_core::mcp::CommandDecision::Allowed => {
                        let timeout_ms = param_u64(&args, "timeout_ms")
                            .unwrap_or(DEFAULT_COMMAND_TIMEOUT_MS)
                            .clamp(1, MAX_COMMAND_TIMEOUT_MS);
                        let tab_id = param_str(&args, "tab_id");
                        let cwd = param_str(&args, "cwd");
                        tracing::info!(tool = "run_command", command = %command, timeout_ms, "MCP command allowed");
                        match self
                            .backend
                            .run_command(tab_id, command, cwd, timeout_ms)
                            .await
                        {
                            Ok(result) => Ok(tool_json(&result)),
                            Err(error) => Ok(tool_json(&ExecResult {
                                error: Some(error),
                                ..ExecResult::default()
                            })),
                        }
                    }
                }
            }
            "list_profiles" => match self.backend.list_profiles().await {
                Ok(profiles) => Ok(tool_json(&profiles)),
                Err(error) => Ok(tool_error(error)),
            },
            "open_profile" => {
                if let Err(error) = self.session_control_allowed() {
                    return Ok(*error);
                }
                let Some(id_or_name) =
                    param_str(&args, "profile_id").or_else(|| param_str(&args, "name"))
                else {
                    return Ok(tool_error("provide `profile_id` or `name`"));
                };
                match self.backend.open_profile(id_or_name).await {
                    Ok(tab) => Ok(tool_json(&tab)),
                    Err(error) => Ok(tool_error(error)),
                }
            }
            "new_local_tab" => {
                if let Err(error) = self.session_control_allowed() {
                    return Ok(*error);
                }
                match self.backend.open_local_tab().await {
                    Ok(tab) => Ok(tool_json(&tab)),
                    Err(error) => Ok(tool_error(error)),
                }
            }
            "select_tab" => {
                if let Err(error) = self.session_control_allowed() {
                    return Ok(*error);
                }
                let Some(tab_id) = param_str(&args, "tab_id") else {
                    return Ok(tool_error("missing required parameter `tab_id`"));
                };
                match self.backend.select_tab(tab_id).await {
                    Ok(()) => Ok(tool_text("ok")),
                    Err(error) => Ok(tool_error(error)),
                }
            }
            "close_tab" => {
                if let Err(error) = self.session_control_allowed() {
                    return Ok(*error);
                }
                let Some(tab_id) = param_str(&args, "tab_id") else {
                    return Ok(tool_error("missing required parameter `tab_id`"));
                };
                match self.backend.close_tab(tab_id).await {
                    Ok(()) => Ok(tool_text("ok")),
                    Err(error) => Ok(tool_error(error)),
                }
            }
            other => Err(McpError::invalid_params(
                format!("unknown tool `{other}`"),
                None,
            )),
        }
    }
}

impl ServerHandler for RabbyMcpServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                "rabby-terminal",
                env!("RABBY_VERSION"),
            ))
            .with_instructions(
                "Rabby Terminal MCP server. Tools operate on the running terminal app. \
                 run_command executes shell commands subject to the user's configured \
                 allow/deny policy and returns exact stdout, stderr and exit code.",
            )
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        tool_definitions()
            .into_iter()
            .find(|tool| tool.name == name)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: rmcp::service::RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        Ok(ListToolsResult::with_all_items(tool_definitions()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: rmcp::service::RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let args = request.arguments.unwrap_or_default();
        let result = self.dispatch(request.name.as_ref(), args).await?;
        Ok(result.into())
    }
}
