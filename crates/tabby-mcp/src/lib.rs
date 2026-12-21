//! Embedded MCP (Model Context Protocol) server for Rabby Terminal.
//!
//! Exposes terminal capabilities to external AI agents over Streamable HTTP
//! (`POST /mcp` + SSE responses) on loopback, authenticated with a Bearer
//! token. All host interactions go through the [`McpBackend`] trait so this
//! crate stays independent of GPUI.

pub mod backend;
pub mod exec;
pub mod server;
pub mod transport;

pub use backend::{ExecResult, McpBackend, ProfileInfo, TabInfo};
pub use exec::{exec_local, CommandOutput};
pub use server::{RabbyMcpServer, DEFAULT_COMMAND_TIMEOUT_MS, MAX_COMMAND_TIMEOUT_MS};
pub use transport::RunningMcpServer;

/// Length in hex characters of a generated MCP bearer token (256 bits).
pub const TOKEN_LENGTH: usize = 64;

/// Generate a random bearer token (64 lowercase hex characters).
pub fn generate_token() -> String {
    let mut bytes = [0u8; TOKEN_LENGTH / 2];
    if getrandom::fill(&mut bytes).is_err() {
        // Extremely unlikely; fall back to a time/pid mix rather than panic.
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = ((nanos >> (index % 16)) as u8).wrapping_mul(index as u8 + 1);
        }
    }
    let mut token = String::with_capacity(TOKEN_LENGTH);
    for byte in bytes {
        token.push_str(&format!("{byte:02x}"));
    }
    token
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_tokens_are_hex_and_unique() {
        let a = generate_token();
        let b = generate_token();
        assert_eq!(a.len(), TOKEN_LENGTH);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }
}
