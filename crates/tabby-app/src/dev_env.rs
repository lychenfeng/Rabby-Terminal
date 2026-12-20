//! Development-only `.env` loader.
//!
//! This module is compiled into debug builds only. It reads a `.env` file from the
//! current directory (falling back to the workspace root) so local development secrets
//! such as the account vault master password do not need to be typed on every launch.
//! Release builds never read `.env`.

use std::path::PathBuf;

const ENV_FILE_VAR: &str = "RABBY_TERMINAL_DEV_ENV_FILE";
const MASTER_PASSWORD_VAR: &str = "RABBY_TERMINAL_DEV_MASTER_PASSWORD";
/// Legacy variable names still honored for compatibility.
const LEGACY_ENV_FILE_VAR: &str = "TABBY_DEV_ENV_FILE";
const LEGACY_MASTER_PASSWORD_VAR: &str = "TABBY_DEV_MASTER_PASSWORD";

/// Load variables from `.env` without overriding variables already present in the
/// process environment.
pub fn load() {
    let Some(path) = env_file_path() else {
        return;
    };
    let Ok(contents) = std::fs::read_to_string(&path) else {
        tracing::debug!("No dev .env file at {}", path.display());
        return;
    };
    for (key, value) in parse_env(&contents) {
        if std::env::var_os(&key).is_none() {
            std::env::set_var(key, value);
        }
    }
    tracing::debug!("Loaded dev env file {}", path.display());
}

/// The development master password, if configured in `.env` or the environment.
pub fn master_password() -> Option<String> {
    std::env::var(MASTER_PASSWORD_VAR)
        .or_else(|_| std::env::var(LEGACY_MASTER_PASSWORD_VAR))
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn env_file_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os(ENV_FILE_VAR)
        .or_else(|| std::env::var_os(LEGACY_ENV_FILE_VAR))
    {
        return Some(PathBuf::from(path));
    }
    if let Ok(cwd) = std::env::current_dir() {
        let candidate = cwd.join(".env");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.env");
    if workspace.is_file() {
        return Some(workspace);
    }
    None
}

fn parse_env(contents: &str) -> Vec<(String, String)> {
    let mut vars = Vec::new();
    for line in contents.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line
            .strip_prefix("export ")
            .map(str::trim_start)
            .unwrap_or(line);
        let Some((key, raw_value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if key.is_empty() {
            continue;
        }
        let raw_value = raw_value.trim();
        let value = if raw_value.len() >= 2
            && ((raw_value.starts_with('"') && raw_value.ends_with('"'))
                || (raw_value.starts_with('\'') && raw_value.ends_with('\'')))
        {
            raw_value[1..raw_value.len() - 1].to_string()
        } else {
            raw_value
                .split(" #")
                .next()
                .unwrap_or(raw_value)
                .trim()
                .to_string()
        };
        vars.push((key.to_string(), value));
    }
    vars
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_env_handles_quotes_and_comments() {
        let parsed = parse_env(
            "# comment\n\
             RABBY_TERMINAL_DEV_MASTER_PASSWORD='!secret'\n\
             export OTHER=\"quoted value\"\n\
             PLAIN=value # trailing comment\n",
        );
        assert_eq!(
            parsed,
            vec![
                (
                    "RABBY_TERMINAL_DEV_MASTER_PASSWORD".to_string(),
                    "!secret".to_string()
                ),
                ("OTHER".to_string(), "quoted value".to_string()),
                ("PLAIN".to_string(), "value".to_string()),
            ]
        );
    }
}