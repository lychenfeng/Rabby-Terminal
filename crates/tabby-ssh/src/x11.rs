use anyhow::{Context, Result};
use russh::client::Handle;

use crate::client::SshHandler;

/// X11 forwarding configuration (FR-SSH09).
#[derive(Debug, Clone)]
pub struct X11Config {
    /// The X11 display to forward to (e.g., "localhost:10.0").
    pub display: String,
    /// Whether to apply X11 security extension (false = no auth, less secure).
    pub auth: bool,
    /// Whether to forward the X11 authentication cookie.
    pub forward_cookie: bool,
}

impl Default for X11Config {
    fn default() -> Self {
        Self {
            display: String::new(),
            auth: true,
            forward_cookie: true,
        }
    }
}

/// Request X11 forwarding on an established SSH session's channel.
///
/// This sends an `x11-req` channel request to the server. After acceptance,
/// the server will forward X11 connections through the SSH channel.
pub async fn request_x11_forwarding(
    handle: &Handle<SshHandler>,
    config: &X11Config,
) -> Result<()> {
    // Open a session channel for X11 forwarding.
    let mut channel = handle
        .channel_open_session()
        .await
        .context("Failed to open session channel for X11")?;

    // Request X11 forwarding.
    channel
        .request_x11(
            true,
            false,
            "xauth",
            "",
            config.display.parse().unwrap_or(0),
        )
        .await
        .context("Failed to request X11 forwarding")?;

    tracing::info!(
        "X11 forwarding requested for display {}",
        config.display
    );

    Ok(())
}

/// Parse an X11 display string like "localhost:10.0" or "127.0.0.1:0".
pub fn parse_x11_display(display: &str) -> Result<(String, u32, u32)> {
    let display = display.trim();

    // Format: host:screenNumber.screenNumber or host:screenNumber
    let colon_pos = display
        .rfind(':')
        .context("Invalid X11 display: missing ':' separator")?;

    let host = &display[..colon_pos];
    let screens = &display[colon_pos + 1..];

    let mut parts = screens.split('.');
    let screen_number: u32 = parts
        .next()
        .context("Invalid X11 display: missing screen number")?
        .parse()
        .context("Invalid X11 display: screen number is not a number")?;
    let screen_number_sub: u32 = parts
        .next()
        .unwrap_or("0")
        .parse()
        .context("Invalid X11 display: sub-screen number is not a number")?;

    if host.is_empty() {
        anyhow::bail!("Invalid X11 display: empty host");
    }

    Ok((host.to_string(), screen_number, screen_number_sub))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_x11_config_default() {
        let config = X11Config::default();
        assert!(config.auth);
        assert!(config.forward_cookie);
        assert!(config.display.is_empty());
    }

    #[test]
    fn test_parse_x11_display_full() {
        let (host, screen, sub_screen) = parse_x11_display("localhost:10.0").unwrap();
        assert_eq!(host, "localhost");
        assert_eq!(screen, 10);
        assert_eq!(sub_screen, 0);
    }

    #[test]
    fn test_parse_x11_display_simple() {
        let (host, screen, sub_screen) = parse_x11_display("127.0.0.1:0").unwrap();
        assert_eq!(host, "127.0.0.1");
        assert_eq!(screen, 0);
        assert_eq!(sub_screen, 0);
    }

    #[test]
    fn test_parse_x11_display_with_subscreen() {
        let (host, screen, sub_screen) = parse_x11_display("example.com:1.2").unwrap();
        assert_eq!(host, "example.com");
        assert_eq!(screen, 1);
        assert_eq!(sub_screen, 2);
    }

    #[test]
    fn test_parse_x11_display_invalid() {
        assert!(parse_x11_display("invalid").is_err());
        assert!(parse_x11_display(":10.0").is_err());
        assert!(parse_x11_display("localhost:abc").is_err());
    }
}