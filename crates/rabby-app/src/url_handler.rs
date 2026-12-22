//! URL protocol handler for `rabby-terminal://` links (FR-PL06 / T-E02).
//!
//! Parses incoming `rabby-terminal://` URLs into connection actions. The protocol
//! registration (Info.plist / .desktop / registry) is platform-specific and
//! handled at packaging time; this module handles the parsing/dispatch side.

use anyhow::{Context, Result};

/// A parsed rabby-terminal:// URL action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RabbyUrl {
    /// `rabby-terminal://ssh/user@host:port` — open an SSH connection.
    Ssh {
        user: Option<String>,
        host: String,
        port: Option<u16>,
    },
    /// `rabby-terminal://ssh?host=...&user=...&port=...` — query-param form.
    SshQuery {
        host: String,
        user: Option<String>,
        port: Option<u16>,
    },
    /// `rabby-terminal://local` — open a local shell.
    Local,
    /// `rabby-terminal://serial/port?baud=...` — open a serial connection.
    Serial { port: String, baud: Option<u32> },
    /// `rabby-terminal://telnet/host:port` — open a telnet connection.
    Telnet { host: String, port: Option<u16> },
    /// `rabby-terminal://settings` — open the settings view.
    Settings,
    /// `rabby-terminal://home` — open the home page.
    Home,
    /// Unrecognized but well-formed Rabby Terminal URL.
    Unknown(String),
}

/// The rabby-terminal URL scheme.
pub const SCHEME: &str = "rabby-terminal";

/// Parse a `rabby-terminal://` URL into a [`RabbyUrl`].
pub fn parse_rabby_url(url: &str) -> Result<RabbyUrl> {
    let url = url.trim();

    // Strip the scheme.
    let rest = url
        .strip_prefix(&format!("{}://", SCHEME))
        .or_else(|| url.strip_prefix(&format!("{}:", SCHEME)))
        .with_context(|| format!("Not a rabby-terminal:// URL: {}", url))?;

    // Split host part from query string.
    let (authority, query) = match rest.find('?') {
        Some(pos) => (&rest[..pos], Some(&rest[pos + 1..])),
        None => (rest, None),
    };

    // Split the authority into scheme-specific part and path.
    let (kind, target) = match authority.find('/') {
        Some(pos) => (&authority[..pos], Some(&authority[pos + 1..])),
        None => (authority, None),
    };

    match kind {
        "ssh" => {
            // rabby-terminal://ssh/user@host:port or rabby-terminal://ssh/host
            let target = target.unwrap_or("");
            if target.is_empty() {
                // Query-param form: rabby-terminal://ssh?host=...
                if let Some(q) = query {
                    return parse_ssh_query(q);
                }
                anyhow::bail!("Missing host in rabby-terminal://ssh URL");
            }
            parse_ssh_authority(target)
        }
        "local" => Ok(RabbyUrl::Local),
        "serial" => {
            let target = target.unwrap_or("");
            let baud = query_and_baud(query);
            if target.is_empty() {
                anyhow::bail!("Missing port in rabby-terminal://serial URL");
            }
            Ok(RabbyUrl::Serial {
                port: target.to_string(),
                baud,
            })
        }
        "telnet" => {
            let target = target.unwrap_or("");
            if target.is_empty() {
                anyhow::bail!("Missing host in rabby-terminal://telnet URL");
            }
            parse_telnet_authority(target)
        }
        "settings" => Ok(RabbyUrl::Settings),
        "home" => Ok(RabbyUrl::Home),
        other => Ok(RabbyUrl::Unknown(other.to_string())),
    }
}

fn parse_ssh_authority(target: &str) -> Result<RabbyUrl> {
    // user@host:port or host:port or host
    let (user, host_port) = match target.find('@') {
        Some(pos) => (Some(target[..pos].to_string()), &target[pos + 1..]),
        None => (None, target),
    };

    let (host, port) = match host_port.rfind(':') {
        Some(pos) => {
            let host = &host_port[..pos];
            let port: u16 = host_port[pos + 1..]
                .parse()
                .with_context(|| format!("Invalid port in SSH URL: {}", &host_port[pos + 1..]))?;
            (host.to_string(), Some(port))
        }
        None => (host_port.to_string(), None),
    };

    if host.is_empty() {
        anyhow::bail!("Empty host in rabby-terminal://ssh URL");
    }

    Ok(RabbyUrl::Ssh { user, host, port })
}

fn parse_ssh_query(query: &str) -> Result<RabbyUrl> {
    let mut host = None;
    let mut user = None;
    let mut port = None;

    for pair in query.split('&') {
        let mut kv = pair.splitn(2, '=');
        let key = kv.next().unwrap_or("");
        let value = kv.next().unwrap_or("");
        match key {
            "host" | "hostname" => host = Some(value.to_string()),
            "user" | "username" => user = Some(value.to_string()),
            "port" => {
                port = Some(
                    value
                        .parse()
                        .with_context(|| format!("Invalid port in SSH query: {}", value))?,
                )
            }
            _ => {}
        }
    }

    let host = host.context("Missing host parameter in rabby-terminal://ssh query")?;
    Ok(RabbyUrl::SshQuery { host, user, port })
}

fn parse_telnet_authority(target: &str) -> Result<RabbyUrl> {
    let (host, port) = match target.rfind(':') {
        Some(pos) => {
            let host = &target[..pos];
            let port: u16 = target[pos + 1..]
                .parse()
                .with_context(|| format!("Invalid port in telnet URL: {}", &target[pos + 1..]))?;
            (host.to_string(), Some(port))
        }
        None => (target.to_string(), None),
    };
    if host.is_empty() {
        anyhow::bail!("Empty host in rabby-terminal://telnet URL");
    }
    Ok(RabbyUrl::Telnet { host, port })
}

fn query_and_baud(query: Option<&str>) -> Option<u32> {
    let query = query?;
    for pair in query.split('&') {
        let mut kv = pair.splitn(2, '=');
        if kv.next()? == "baud" {
            return kv.next()?.parse().ok();
        }
    }
    None
}

/// Build a `rabby-terminal://ssh/...` URL from connection parameters.
#[allow(dead_code)]
pub fn build_ssh_url(host: &str, user: Option<&str>, port: Option<u16>) -> String {
    let mut url = format!("{}://ssh/", SCHEME);
    if let Some(user) = user {
        url.push_str(user);
        url.push('@');
    }
    url.push_str(host);
    if let Some(port) = port {
        url.push(':');
        url.push_str(&port.to_string());
    }
    url
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_ssh_simple() {
        let url = parse_rabby_url("rabby-terminal://ssh/example.com").unwrap();
        assert_eq!(
            url,
            RabbyUrl::Ssh {
                user: None,
                host: "example.com".to_string(),
                port: None
            }
        );
    }

    #[test]
    fn test_parse_ssh_with_user_and_port() {
        let url = parse_rabby_url("rabby-terminal://ssh/admin@example.com:2222").unwrap();
        assert_eq!(
            url,
            RabbyUrl::Ssh {
                user: Some("admin".to_string()),
                host: "example.com".to_string(),
                port: Some(2222)
            }
        );
    }

    #[test]
    fn test_parse_ssh_query() {
        let url =
            parse_rabby_url("rabby-terminal://ssh?host=example.com&user=root&port=22").unwrap();
        assert_eq!(
            url,
            RabbyUrl::SshQuery {
                host: "example.com".to_string(),
                user: Some("root".to_string()),
                port: Some(22)
            }
        );
    }

    #[test]
    fn test_parse_local() {
        assert_eq!(
            parse_rabby_url("rabby-terminal://local").unwrap(),
            RabbyUrl::Local
        );
    }

    #[test]
    fn test_parse_serial() {
        let url = parse_rabby_url("rabby-terminal://serial/ttyUSB0?baud=115200").unwrap();
        assert_eq!(
            url,
            RabbyUrl::Serial {
                port: "ttyUSB0".to_string(),
                baud: Some(115200)
            }
        );
    }

    #[test]
    fn test_parse_telnet() {
        let url = parse_rabby_url("rabby-terminal://telnet/example.com:23").unwrap();
        assert_eq!(
            url,
            RabbyUrl::Telnet {
                host: "example.com".to_string(),
                port: Some(23)
            }
        );
    }

    #[test]
    fn test_parse_settings() {
        assert_eq!(
            parse_rabby_url("rabby-terminal://settings").unwrap(),
            RabbyUrl::Settings
        );
    }

    #[test]
    fn test_parse_home() {
        assert_eq!(
            parse_rabby_url("rabby-terminal://home").unwrap(),
            RabbyUrl::Home
        );
    }

    #[test]
    fn test_parse_unknown() {
        let url = parse_rabby_url("rabby-terminal://foo/bar").unwrap();
        assert_eq!(url, RabbyUrl::Unknown("foo".to_string()));
    }

    #[test]
    fn test_parse_invalid() {
        assert!(parse_rabby_url("http://example.com").is_err());
        assert!(parse_rabby_url("rabby-terminal://ssh").is_err());
        assert!(parse_rabby_url("rabby-terminal://ssh/").is_err());
    }

    #[test]
    fn test_build_ssh_url() {
        assert_eq!(
            build_ssh_url("example.com", None, None),
            "rabby-terminal://ssh/example.com"
        );
        assert_eq!(
            build_ssh_url("example.com", Some("admin"), Some(2222)),
            "rabby-terminal://ssh/admin@example.com:2222"
        );
    }

    #[test]
    fn test_roundtrip() {
        let url = build_ssh_url("example.com", Some("root"), Some(22));
        let parsed = parse_rabby_url(&url).unwrap();
        assert_eq!(
            parsed,
            RabbyUrl::Ssh {
                user: Some("root".to_string()),
                host: "example.com".to_string(),
                port: Some(22)
            }
        );
    }
}
