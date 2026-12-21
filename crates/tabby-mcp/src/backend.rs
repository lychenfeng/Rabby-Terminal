//! Host capabilities exposed to MCP tools.
//!
//! The transport/server layer depends only on this trait so it can be tested
//! with a mock backend; `tabby-app` provides the real implementation that
//! forwards UI work to the GPUI foreground task.

use std::future::Future;
use std::pin::Pin;

use serde::{Deserialize, Serialize};

/// A boxed future returned by backend operations.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Description of an open terminal tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabInfo {
    pub id: String,
    pub title: String,
    /// Kind: `local`, `ssh`, `serial`, `telnet` or `sftp`.
    pub kind: String,
    pub active: bool,
    pub cols: usize,
    pub rows: usize,
}

/// Description of a connection profile (no credentials).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileInfo {
    pub id: String,
    pub name: String,
    /// Connection type: `local`, `ssh`, `serial` or `telnet`.
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
}

/// Result of running a command on a session or locally.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecResult {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signal: Option<String>,
    pub timed_out: bool,
    pub truncated: bool,
    /// Extra diagnostic when the command could not start (e.g. SSH error).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Host operations the MCP tools call into.
pub trait McpBackend: Send + Sync + 'static {
    /// List open terminal tabs.
    fn list_tabs(&self) -> BoxFuture<'_, Result<Vec<TabInfo>, String>>;

    /// Get the visible text (and optionally scrollback) of a tab.
    /// When `tab_id` is `None`, the active tab is used.
    fn get_screen(
        &self,
        tab_id: Option<String>,
        max_lines: Option<usize>,
        include_scrollback: bool,
    ) -> BoxFuture<'_, Result<String, String>>;

    /// Open a new local terminal tab; returns its id.
    fn open_local_tab(&self) -> BoxFuture<'_, Result<TabInfo, String>>;

    /// Open a connection profile by id or name; returns the new tab info.
    fn open_profile(&self, id_or_name: String) -> BoxFuture<'_, Result<TabInfo, String>>;

    /// Switch to a tab.
    fn select_tab(&self, tab_id: String) -> BoxFuture<'_, Result<(), String>>;

    /// Close a tab.
    fn close_tab(&self, tab_id: String) -> BoxFuture<'_, Result<(), String>>;

    /// List connection profiles.
    fn list_profiles(&self) -> BoxFuture<'_, Result<Vec<ProfileInfo>, String>>;

    /// Run a command and capture exact stdout/stderr/exit code.
    ///
    /// If `tab_id` names an SSH tab, the command runs on the remote host via a
    /// fresh exec channel. Otherwise (or when `tab_id` is absent) it runs
    /// locally. The caller must already have checked the command policy.
    fn run_command(
        &self,
        tab_id: Option<String>,
        command: String,
        cwd: Option<String>,
        timeout_ms: u64,
    ) -> BoxFuture<'_, Result<ExecResult, String>>;
}
