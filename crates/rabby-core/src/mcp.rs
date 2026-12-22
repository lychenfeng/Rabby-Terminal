//! MCP (Model Context Protocol) configuration and command policy.
//!
//! The policy engine is pure logic with no GUI or transport dependencies so it
//! can be unit-tested in isolation. It only governs commands issued through the
//! MCP `run_command` tool; interactive typing in the terminal is unaffected.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Default TCP port the embedded MCP HTTP server listens on (loopback only).
pub const DEFAULT_MCP_PORT: u16 = 7642;

/// The only supported MCP transport: Streamable HTTP (POST + SSE).
pub const MCP_TRANSPORT_STREAMABLE_HTTP: &str = "streamable-http";

/// Default deny list applied out of the box (`denylist` policy).
pub const DEFAULT_MCP_DENY: &[&str] = &[
    "rm -rf *",
    "rm -fr *",
    "rm -r *",
    "sudo",
    "sudo *",
    "su",
    "doas *",
    "shutdown",
    "reboot",
    "halt",
    "poweroff",
    "mkfs*",
    "dd",
    "dd *",
    "chmod -R 777 *",
    "chown -R *",
    "> /dev/sd*",
    "format *",
    "del /f /s /q *",
    "rmdir /s /q *",
];

/// Settings for the embedded MCP server (`settings.yaml` → `mcp`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpSettings {
    /// Master switch. Off by default; enabling starts the loopback HTTP server.
    pub enabled: bool,
    /// Loopback port for the Streamable HTTP endpoint (`http://127.0.0.1:<port>/mcp`).
    pub port: u16,
    /// Transport name; only `streamable-http` is supported.
    pub transport: String,
    /// Policy mode: `denylist` (default), `allowlist`, or `read_only`.
    pub policy: String,
    /// Whether the `run_command` tool may execute commands at all.
    pub allow_commands: bool,
    /// Whether session control tools (open/close/select tabs, open profiles) are allowed.
    pub allow_session_control: bool,
    /// Allow list used when `policy == "allowlist"` (glob patterns).
    pub allow: Vec<String>,
    /// Deny list (glob patterns). Always evaluated before `allow`.
    pub deny: Vec<String>,
}

impl Default for McpSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            port: DEFAULT_MCP_PORT,
            transport: MCP_TRANSPORT_STREAMABLE_HTTP.to_string(),
            policy: "denylist".to_string(),
            allow_commands: true,
            allow_session_control: true,
            allow: Vec::new(),
            deny: DEFAULT_MCP_DENY.iter().map(|s| s.to_string()).collect(),
        }
    }
}

/// Outcome of checking a command against the MCP command policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandDecision {
    Allowed,
    Denied(String),
}

impl CommandDecision {
    pub fn is_allowed(&self) -> bool {
        matches!(self, CommandDecision::Allowed)
    }
}

/// Check a full shell command line against the configured MCP policy.
///
/// The command is split into individual command segments on shell control
/// operators (`;`, `&&`, `||`, `|`, `&`, newline) and command substitutions
/// (`$(...)`, backticks) are extracted and checked recursively. Every segment
/// is checked independently so that a permitted prefix cannot smuggle a denied
/// command after `;`/`|`/`&&`. Deny patterns always take precedence over the
/// allow list.
pub fn check_command(settings: &McpSettings, command: &str) -> CommandDecision {
    if !settings.allow_commands {
        return CommandDecision::Denied("command execution is disabled in MCP settings".into());
    }
    if settings.policy == "read_only" {
        return CommandDecision::Denied("MCP policy is read-only".into());
    }
    let segments = match lex_segments(command) {
        Ok(segments) => segments,
        Err(error) => return CommandDecision::Denied(error),
    };
    if segments.is_empty() {
        return CommandDecision::Denied("empty command".into());
    }
    for segment in &segments {
        if let Err(reason) = check_segment(settings, segment) {
            return CommandDecision::Denied(reason);
        }
    }
    CommandDecision::Allowed
}

fn check_segment(settings: &McpSettings, segment: &str) -> Result<(), String> {
    let words = shell_words::split(segment)
        .map_err(|error| format!("cannot parse command segment `{segment}`: {error}"))?;
    if words.is_empty() {
        return Ok(());
    }
    let (program, program_path) = match program_of(&words) {
        Some(program) => program,
        None => return Err(format!("cannot parse command segment `{segment}`")),
    };
    if matches_any(&settings.deny, segment, &program, &program_path) {
        return Err(format!("command denied by MCP deny list: `{segment}`"));
    }
    if settings.policy == "allowlist" {
        if settings.allow.is_empty() {
            return Err("MCP allow list is empty; all commands are denied".into());
        }
        if !matches_any(&settings.allow, segment, &program, &program_path) {
            return Err(format!("command is not in the MCP allow list: `{segment}`"));
        }
    }
    Ok(())
}

/// Extract the executable token, stripping leading `NAME=value` env assignments.
/// Returns `(program_basename, program_path)`.
fn program_of(words: &[String]) -> Option<(String, String)> {
    let mut index = 0;
    while index < words.len() && is_env_assignment(&words[index]) {
        index += 1;
    }
    let token = words.get(index)?;
    if token.is_empty() {
        return None;
    }
    let basename = token
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(token.as_str())
        .to_string();
    Some((basename, token.clone()))
}

fn is_env_assignment(word: &str) -> bool {
    let Some((name, _)) = word.split_once('=') else {
        return false;
    };
    let mut chars = name.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Whether any pattern matches the segment. Patterns containing whitespace are
/// matched against the whole command segment (raw and space-normalized);
/// single-token patterns are matched against the executable name/path.
fn matches_any(patterns: &[String], segment: &str, program: &str, program_path: &str) -> bool {
    let words = shell_words::split(segment).unwrap_or_default();
    let normalized = words.join(" ");
    // Same command with the executable path reduced to its basename so that
    // rules like `rm -rf *` also cover `/usr/bin/rm -rf /`.
    let mut basename_words = words.clone();
    let mut index = 0;
    while index < basename_words.len() && is_env_assignment(&basename_words[index]) {
        index += 1;
    }
    if let Some(token) = basename_words.get_mut(index) {
        if let Some(base) = token.rsplit(['/', '\\']).next().filter(|b| !b.is_empty()) {
            *token = base.to_string();
        }
    }
    let normalized_basename = basename_words.join(" ");
    for pattern in patterns {
        let pattern = pattern.trim();
        if pattern.is_empty() {
            continue;
        }
        let matcher = match globset::Glob::new(pattern) {
            Ok(glob) => glob.compile_matcher(),
            Err(_) => continue,
        };
        if pattern.chars().any(char::is_whitespace) {
            if matcher.is_match(segment)
                || matcher.is_match(&normalized)
                || matcher.is_match(&normalized_basename)
            {
                return true;
            }
        } else if matcher.is_match(program) || matcher.is_match(program_path) {
            return true;
        }
    }
    false
}

/// Split a command line into independent command segments, extracting nested
/// command substitutions as additional segments. Returns an error when quotes
/// or command substitutions are unbalanced (callers deny conservatively).
fn lex_segments(input: &str) -> Result<Vec<String>, String> {
    let mut segments: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut chars = input.chars().peekable();
    let mut in_single = false;
    let mut in_double = false;

    while let Some(c) = chars.next() {
        if in_single {
            current.push(c);
            if c == '\'' {
                in_single = false;
            }
            continue;
        }
        if in_double {
            match c {
                '"' => {
                    in_double = false;
                    current.push(c);
                }
                '\\' => {
                    current.push(c);
                    if let Some(next) = chars.next() {
                        current.push(next);
                    }
                }
                '`' => {
                    let inner = extract_backtick(&mut chars)?;
                    segments.extend(lex_segments(&inner)?);
                    current.push('`');
                    current.push_str(&inner);
                    current.push('`');
                }
                '$' if chars.peek() == Some(&'(') => {
                    chars.next();
                    if chars.peek() == Some(&'(') {
                        let inner = extract_arithmetic(&mut chars)?;
                        current.push_str("$(( ");
                        current.push_str(&inner);
                        current.push_str(" ))");
                    } else {
                        let inner = extract_paren(&mut chars)?;
                        segments.extend(lex_segments(&inner)?);
                        current.push_str("$(");
                        current.push_str(&inner);
                        current.push(')');
                    }
                }
                _ => current.push(c),
            }
            continue;
        }
        match c {
            '\'' => {
                in_single = true;
                current.push(c);
            }
            '"' => {
                in_double = true;
                current.push(c);
            }
            '\\' => {
                current.push(c);
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            '`' => {
                let inner = extract_backtick(&mut chars)?;
                segments.extend(lex_segments(&inner)?);
                current.push('`');
                current.push_str(&inner);
                current.push('`');
            }
            '$' if chars.peek() == Some(&'(') => {
                chars.next();
                if chars.peek() == Some(&'(') {
                    let inner = extract_arithmetic(&mut chars)?;
                    current.push_str("$(( ");
                    current.push_str(&inner);
                    current.push_str(" ))");
                } else {
                    let inner = extract_paren(&mut chars)?;
                    segments.extend(lex_segments(&inner)?);
                    current.push_str("$(");
                    current.push_str(&inner);
                    current.push(')');
                }
            }
            ';' | '\n' | '\r' => push_segment(&mut current, &mut segments),
            '|' => {
                if chars.peek() == Some(&'|') {
                    chars.next();
                }
                push_segment(&mut current, &mut segments);
            }
            '&' => {
                let previous = current.chars().rev().find(|ch| !ch.is_whitespace());
                if matches!(previous, Some('>') | Some('<')) {
                    // Redirection operator such as `2>&1` or `&>`: keep in segment.
                    current.push(c);
                    while let Some(&next) = chars.peek() {
                        if next.is_ascii_digit() || next == '-' {
                            current.push(next);
                            chars.next();
                        } else {
                            break;
                        }
                    }
                } else {
                    if chars.peek() == Some(&'&') {
                        chars.next();
                    }
                    push_segment(&mut current, &mut segments);
                }
            }
            _ => current.push(c),
        }
    }
    if in_single || in_double {
        return Err("unterminated quote in command".into());
    }
    push_segment(&mut current, &mut segments);
    Ok(segments)
}

fn push_segment(current: &mut String, segments: &mut Vec<String>) {
    let trimmed = current.trim();
    if !trimmed.is_empty() {
        segments.push(trimmed.to_string());
    }
    current.clear();
}

fn extract_paren(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Result<String, String> {
    let mut depth = 1usize;
    let mut out = String::new();
    let mut in_single = false;
    let mut in_double = false;
    while let Some(c) = chars.next() {
        if in_single {
            out.push(c);
            if c == '\'' {
                in_single = false;
            }
            continue;
        }
        if in_double {
            if c == '"' {
                in_double = false;
                out.push(c);
            } else if c == '\\' {
                out.push(c);
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            } else {
                out.push(c);
            }
            continue;
        }
        match c {
            '\'' => {
                in_single = true;
                out.push(c);
            }
            '"' => {
                in_double = true;
                out.push(c);
            }
            '(' => {
                depth += 1;
                out.push(c);
            }
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Ok(out);
                }
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    Err("unterminated command substitution".into())
}

/// Consume `(<expr>)` after `$((` was seen: strips the matching `))`.
fn extract_arithmetic(
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
) -> Result<String, String> {
    let mut depth = 1usize;
    let mut out = String::new();
    while let Some(c) = chars.next() {
        match c {
            '(' => {
                depth += 1;
                out.push(c);
            }
            ')' => {
                if depth == 1 {
                    // Expect the second closing paren.
                    match chars.peek() {
                        Some(&')') => {
                            chars.next();
                            return Ok(out);
                        }
                        _ => {
                            out.push(c);
                        }
                    }
                } else {
                    depth -= 1;
                    out.push(c);
                }
            }
            _ => out.push(c),
        }
    }
    Err("unterminated arithmetic expansion".into())
}

fn extract_backtick(
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
) -> Result<String, String> {
    let mut out = String::new();
    while let Some(c) = chars.next() {
        match c {
            '`' => return Ok(out),
            '\\' => {
                out.push(c);
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            }
            _ => out.push(c),
        }
    }
    Err("unterminated backtick command substitution".into())
}

/// Validate that a `McpSettings` uses known values (for settings UI/tests).
pub fn validate_settings(settings: &McpSettings) -> Result<(), String> {
    if settings.port == 0 {
        return Err("MCP port must be between 1 and 65535".into());
    }
    if settings.transport != MCP_TRANSPORT_STREAMABLE_HTTP {
        return Err(format!(
            "unsupported MCP transport `{}`; only `{MCP_TRANSPORT_STREAMABLE_HTTP}` is supported",
            settings.transport
        ));
    }
    let known: HashSet<&str> = ["denylist", "allowlist", "read_only"].into_iter().collect();
    if !known.contains(settings.policy.as_str()) {
        return Err(format!("unknown MCP policy `{}`", settings.policy));
    }
    Ok(())
}

/// Split multiline UI text into policy rules (trimmed, skipping blank lines
/// and `#` comments).
pub fn parse_rule_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(policy: &str, allow: &[&str], deny: &[&str]) -> McpSettings {
        McpSettings {
            policy: policy.to_string(),
            allow: allow.iter().map(|s| s.to_string()).collect(),
            deny: deny.iter().map(|s| s.to_string()).collect(),
            ..McpSettings::default()
        }
    }

    #[test]
    fn test_default_settings() {
        let s = McpSettings::default();
        assert!(!s.enabled);
        assert_eq!(s.port, 7642);
        assert_eq!(s.transport, "streamable-http");
        assert_eq!(s.policy, "denylist");
        assert!(s.allow_commands);
        assert!(s.allow_session_control);
        assert!(s.deny.iter().any(|p| p == "sudo"));
        assert!(s.allow.is_empty());
        assert_eq!(validate_settings(&s), Ok(()));
    }

    #[test]
    fn test_settings_roundtrip_yaml() {
        let s = McpSettings {
            enabled: true,
            port: 9000,
            policy: "allowlist".to_string(),
            allow: vec!["git status".to_string(), "ls".to_string()],
            ..Default::default()
        };
        let yaml = serde_yaml::to_string(&s).unwrap();
        let parsed: McpSettings = serde_yaml::from_str(&yaml).unwrap();
        assert!(parsed.enabled);
        assert_eq!(parsed.port, 9000);
        assert_eq!(parsed.policy, "allowlist");
        assert_eq!(parsed.allow, s.allow);
        assert_eq!(parsed.deny, s.deny);
    }

    #[test]
    fn test_missing_fields_use_defaults() {
        let parsed: McpSettings = serde_yaml::from_str("enabled: true\n").unwrap();
        assert!(parsed.enabled);
        assert_eq!(parsed.port, DEFAULT_MCP_PORT);
        assert_eq!(parsed.policy, "denylist");
        assert!(parsed.deny.iter().any(|p| p == "sudo"));
    }

    #[test]
    fn test_denylist_blocks_default_dangerous_commands() {
        let s = McpSettings::default();
        assert!(!check_command(&s, "sudo apt update").is_allowed());
        assert!(!check_command(&s, "rm -rf /tmp/foo").is_allowed());
        assert!(!check_command(&s, "shutdown -h now").is_allowed());
        assert!(!check_command(&s, "reboot").is_allowed());
        assert!(!check_command(&s, "dd if=/dev/zero of=/dev/sda").is_allowed());
    }

    #[test]
    fn test_denylist_allows_safe_commands() {
        let s = McpSettings::default();
        assert!(check_command(&s, "ls -la").is_allowed());
        assert!(check_command(&s, "git status").is_allowed());
        assert!(check_command(&s, "echo hello").is_allowed());
    }

    #[test]
    fn test_deny_takes_precedence_over_allow() {
        let s = settings("allowlist", &["sudo *", "git *"], &["sudo"]);
        assert!(!check_command(&s, "sudo ls").is_allowed());
        assert!(check_command(&s, "git status").is_allowed());
    }

    #[test]
    fn test_control_operator_splits_and_checks_each_segment() {
        let s = settings("allowlist", &["git status"], &["rm -rf *"]);
        assert!(check_command(&s, "git status").is_allowed());
        assert!(!check_command(&s, "git status; rm -rf /").is_allowed());
        assert!(!check_command(&s, "git status && rm -rf /").is_allowed());
        assert!(!check_command(&s, "git status | rm -rf /").is_allowed());
        assert!(!check_command(&s, "git status\nrm -rf /").is_allowed());
        assert!(!check_command(&s, "git status & rm -rf /").is_allowed());
    }

    #[test]
    fn test_command_substitution_is_checked() {
        let s = settings("denylist", &[], &["sudo", "rm -rf *"]);
        assert!(!check_command(&s, "echo $(sudo whoami)").is_allowed());
        assert!(!check_command(&s, "echo `rm -rf /`").is_allowed());
        assert!(!check_command(&s, "echo \"$(rm -rf /)\"").is_allowed());
    }

    #[test]
    fn test_unbalanced_quotes_rejected() {
        let s = McpSettings::default();
        assert!(!check_command(&s, "echo \"unterminated").is_allowed());
        assert!(!check_command(&s, "echo $(ls").is_allowed());
        assert!(!check_command(&s, "echo `ls").is_allowed());
    }

    #[test]
    fn test_allowlist_denies_unlisted_and_empty_list() {
        let s = settings("allowlist", &["git status", "ls"], &[]);
        assert!(check_command(&s, "git status").is_allowed());
        assert!(check_command(&s, "ls -la").is_allowed());
        assert!(!check_command(&s, "cat /etc/passwd").is_allowed());

        let empty = settings("allowlist", &[], &[]);
        assert!(!check_command(&empty, "ls").is_allowed());
    }

    #[test]
    fn test_glob_patterns() {
        let s = settings("denylist", &[], &["rm -rf *", "npm run *"]);
        assert!(!check_command(&s, "npm run build").is_allowed());
        assert!(check_command(&s, "npm install").is_allowed());

        let allow = settings("allowlist", &["git status*", "cargo *"], &[]);
        assert!(check_command(&allow, "git status --short").is_allowed());
        assert!(check_command(&allow, "cargo test").is_allowed());
        assert!(!check_command(&allow, "git push").is_allowed());
    }

    #[test]
    fn test_env_prefix_and_full_path_program_matching() {
        let s = settings("denylist", &[], &["sudo", "rm -rf *"]);
        assert!(!check_command(&s, "FOO=bar sudo ls").is_allowed());
        assert!(!check_command(&s, "/usr/bin/rm -rf /tmp/x").is_allowed());
        assert!(check_command(&s, "LC_ALL=C ls").is_allowed());
    }

    #[test]
    fn test_allow_commands_switch() {
        let s = McpSettings {
            allow_commands: false,
            ..Default::default()
        };
        assert!(!check_command(&s, "ls").is_allowed());
    }

    #[test]
    fn test_read_only_policy() {
        let s = settings("read_only", &["ls"], &[]);
        assert!(!check_command(&s, "ls").is_allowed());
    }

    #[test]
    fn test_redirect_ampersand_is_not_a_separator() {
        let s = settings("denylist", &[], &["rm"]);
        assert!(check_command(&s, "echo hi 2>&1").is_allowed());
        assert!(!check_command(&s, "echo hi 2>&1 && rm x").is_allowed());
    }

    #[test]
    fn test_parse_rule_lines() {
        let lines = parse_rule_lines("  ls  \n\n# comment\ngit status\n");
        assert_eq!(lines, vec!["ls".to_string(), "git status".to_string()]);
    }
}
