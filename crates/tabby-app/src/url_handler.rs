use anyhow::{Context, Result};

/// URL protocol handler for `tabby://` links (FR-PL06 / T-E02).
///
/// Parses incoming `tabby://` URLs into connection actions. The protocol
/// registration (Info.plist / .desktop / registry) is platform-specific and
/// handled at packaging time; this module handles the parsing/dispatch side.

/// A parsed tabby:// URL action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TabbyUrl {
    /// `tabby://ssh/user@host:port` — open an SSH connection.
    Ssh { user: Option<String>, host: String, port: Option<u16> },
    /// `tabby://ssh?host=...&user=...&port=...` — query-param form.
    SshQuery {
        host: String,
        user: Option<String>,
        port: Option<u16>,
    },
    /// `tabby://local` — open a local shell.
    Local,
    /// `tabby://serial/port?baud=...` — open a serial connection.
    Serial { port: String, baud: Option<u32> },
    /// `tabby://telnet/host:port` — open a telnet connection.
    Telnet { host: String, port: Option<u16> },
    /// `tabby://settings` — open the settings view.
    Settings,
    /// `tabby://home` — open the home page.
    Home,
    /// Unrecognized but well-formed tabby URL.
    Unknown(String),
}

/// The tabby URL scheme.
pub const SCHEME: &str = "tabby";

/// Parse a `tabby://` URL into a [`TabbyUrl`].
pub fn parse_tabby_url(url: &str) -> Result<TabbyUrl> {
    let url = url.trim();

    // Strip the scheme.
    let rest = url
        .strip_prefix(&format!("{}://", SCHEME))
        .or_else(|| url.strip_prefix(&format!("{}:", SCHEME)))
        .with_context(|| format!("Not a tabby:// URL: {}", url))?;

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
            // tabby://ssh/user@host:port or tabby://ssh/host
            let target = target.unwrap_or("");
            if target.is_empty() {
                // Query-param form: tabby://ssh?host=...
                if let Some(q) = query {
                    return parse_ssh_query(q);
                }
                anyhow::bail!("Missing host in tabby://ssh URL");
            }
            parse_ssh_authority(target)
        }
        "local" => Ok(TabbyUrl::Local),
        "serial" => {
            let target = target.unwrap_or("");
            let baud = query_and_baud(query);
            if target.is_empty() {
                anyhow::bail!("Missing port in tabby://serial URL");
            }
            Ok(TabbyUrl::Serial {
                port: target.to_string(),
                baud,
            })
        }
        "telnet" => {
            let target = target.unwrap_or("");
            if target.is_empty() {
                anyhow::bail!("Missing host in tabby://telnet URL");
            }
            parse_telnet_authority(target)
        }
        "settings" => Ok(TabbyUrl::Settings),
        "home" => Ok(TabbyUrl::Home),
        other => Ok(TabbyUrl::Unknown(other.to_string())),
    }
}

fn parse_ssh_authority(target: &str) -> Result<TabbyUrl> {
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
        anyhow::bail!("Empty host in tabby://ssh URL");
    }

    Ok(TabbyUrl::Ssh { user, host, port })
}

fn parse_ssh_query(query: &str) -> Result<TabbyUrl> {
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

    let host = host.context("Missing host parameter in tabby://ssh query")?;
    Ok(TabbyUrl::SshQuery { host, user, port })
}

fn parse_telnet_authority(target: &str) -> Result<TabbyUrl> {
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
        anyhow::bail!("Empty host in tabby://telnet URL");
    }
    Ok(TabbyUrl::Telnet { host, port })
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

/// Build a `tabby://ssh/...` URL from connection parameters.
pub fn build_ssh_url(host: &str, user: Option<&str>, port: Option<u16>) -> String {
    let mut url = format!("{}://ssh/", SCHEME);
    if let Some(user) = user {
        url.push_str(user);
        url.push('@');
    }
    url.push_str(host);
    if let Some(port) = port {
        url.push_str(":");
        url.push_str(&port.to_string());
    }
    url
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_ssh_simple() {
        let url = parse_tabby_url("tabby://ssh/example.com").unwrap();
        assert_eq!(
            url,
            TabbyUrl::Ssh {
                user: None,
                host: "example.com".to_string(),
                port: None
            }
        );
    }

    #[test]
    fn test_parse_ssh_with_user_and_port() {
        let url = parse_tabby_url("tabby://ssh/admin@example.com:2222").unwrap();
        assert_eq!(
            url,
            TabbyUrl::Ssh {
                user: Some("admin".to_string()),
                host: "example.com".to_string(),
                port: Some(2222)
            }
        );
    }

    #[test]
    fn test_parse_ssh_query() {
        let url = parse_tabby_url("tabby://ssh?host=example.com&user=root&port=22").unwrap();
        assert_eq!(
            url,
            TabbyUrl::SshQuery {
                host: "example.com".to_string(),
                user: Some("root".to_string()),
                port: Some(22)
            }
        );
    }

    #[test]
    fn test_parse_local() {
        assert_eq!(parse_tabby_url("tabby://local").unwrap(), TabbyUrl::Local);
    }

    #[test]
    fn test_parse_serial() {
        let url = parse_tabby_url("tabby://serial/ttyUSB0?baud=115200").unwrap();
        assert_eq!(
            url,
            TabbyUrl::Serial {
                port: "ttyUSB0".to_string(),
                baud: Some(115200)
            }
        );
    }

    #[test]
    fn test_parse_telnet() {
        let url = parse_tabby_url("tabby://telnet/example.com:23").unwrap();
        assert_eq!(
            url,
            TabbyUrl::Telnet {
                host: "example.com".to_string(),
                port: Some(23)
            }
        );
    }

    #[test]
    fn test_parse_settings() {
        assert_eq!(parse_tabby_url("tabby://settings").unwrap(), TabbyUrl::Settings);
    }

    #[test]
    fn test_parse_home() {
        assert_eq!(parse_tabby_url("tabby://home").unwrap(), TabbyUrl::Home);
    }

    #[test]
    fn test_parse_unknown() {
        let url = parse_tabby_url("tabby://foo/bar").unwrap();
        assert_eq!(url, TabbyUrl::Unknown("foo".to_string()));
    }

    #[test]
    fn test_parse_invalid() {
        assert!(parse_tabby_url("http://example.com").is_err());
        assert!(parse_tabby_url("tabby://ssh").is_err());
        assert!(parse_tabby_url("tabby://ssh/").is_err());
    }

    #[test]
    fn test_build_ssh_url() {
        assert_eq!(
            build_ssh_url("example.com", None, None),
            "tabby://ssh/example.com"
        );
        assert_eq!(
            build_ssh_url("example.com", Some("admin"), Some(2222)),
            "tabby://ssh/admin@example.com:2222"
        );
    }

    #[test]
    fn test_roundtrip() {
        let url = build_ssh_url("example.com", Some("root"), Some(22));
        let parsed = parse_tabby_url(&url).unwrap();
        assert_eq!(
            parsed,
            TabbyUrl::Ssh {
                user: Some("root".to_string()),
                host: "example.com".to_string(),
                port: Some(22)
            }
        );
    }
}