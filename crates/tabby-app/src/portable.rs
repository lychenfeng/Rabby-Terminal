//! Portable mode support (FR-PL04 / T-E02).
//!
//! When portable mode is enabled, the app stores all data (config, secrets,
//! sync state) in a `data/` directory next to the executable instead of the
//! platform config directory. This makes the app fully self-contained on
//! removable media (primarily Windows, but works everywhere).

use std::path::PathBuf;

/// Environment variable that forces portable mode on/off.
pub const PORTABLE_ENV_VAR: &str = "RABBY_TERMINAL_PORTABLE";
/// Legacy environment variable still honored for compatibility.
const LEGACY_PORTABLE_ENV_VAR: &str = "TABBY_PORTABLE";

/// Determine whether portable mode is active.
///
/// Checks (in order):
/// 1. The `RABBY_TERMINAL_PORTABLE` environment variable (explicit override;
///    the legacy `TABBY_PORTABLE` variable is also accepted).
/// 2. A `portable.txt` marker file next to the executable.
/// 3. A `data/` directory next to the executable (implicit).
pub fn is_portable() -> bool {
    // Explicit env override.
    for var in [PORTABLE_ENV_VAR, LEGACY_PORTABLE_ENV_VAR] {
        if let Ok(val) = std::env::var(var) {
            return val == "1"
                || val.eq_ignore_ascii_case("true")
                || val.eq_ignore_ascii_case("yes");
        }
    }

    let exe_dir = match executable_dir() {
        Some(dir) => dir,
        None => return false,
    };

    // Marker file.
    if exe_dir.join("portable.txt").exists() {
        return true;
    }

    // Implicit: a data/ directory next to the exe.
    exe_dir.join("data").is_dir()
}

/// Get the data directory for the current mode.
///
/// - Portable: `<exe_dir>/data`
/// - Normal: platform config dir (`~/.config/rabby-terminal` etc.)
pub fn data_dir() -> PathBuf {
    if is_portable() {
        if let Some(dir) = executable_dir() {
            return dir.join("data");
        }
    }
    default_config_dir()
}

/// Get the config file path for the current mode.
pub fn config_path() -> PathBuf {
    data_dir().join("config.yaml")
}

/// Ensure the data directory exists (creating it if needed).
#[allow(dead_code)]
pub fn ensure_data_dir() -> std::io::Result<PathBuf> {
    let dir = data_dir();
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Get the platform default config directory.
fn default_config_dir() -> PathBuf {
    let base = platform_config_base().unwrap_or_else(|| PathBuf::from(".config"));
    tabby_core::config::app_data_dir_in(&base)
}

fn platform_config_base() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        std::env::var("APPDATA").ok().map(PathBuf::from)
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var("HOME")
            .ok()
            .map(|h| PathBuf::from(h).join("Library").join("Application Support"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::env::var("XDG_CONFIG_HOME")
            .ok()
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var("HOME")
                    .ok()
                    .map(|h| PathBuf::from(h).join(".config"))
            })
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
    {
        std::env::var("HOME")
            .ok()
            .map(|h| PathBuf::from(h).join(".config"))
    }
}

/// Get the directory containing the current executable.
fn executable_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
}

/// Enable portable mode by creating the marker file and data dir.
#[allow(dead_code)]
pub fn enable_portable() -> std::io::Result<PathBuf> {
    let exe_dir = executable_dir().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "Cannot locate executable directory",
        )
    })?;
    std::fs::create_dir_all(exe_dir.join("data"))?;
    std::fs::write(
        exe_dir.join("portable.txt"),
        "rabby-terminal portable mode\n",
    )?;
    Ok(exe_dir.join("data"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_portable_env_var() {
        // Without the env var set, portable depends on exe dir markers.
        // Just verify the function doesn't panic.
        let _ = is_portable();
    }

    #[test]
    fn test_data_dir_returns_path() {
        let dir = data_dir();
        assert!(!dir.as_os_str().is_empty());
    }

    #[test]
    fn test_config_path_ends_with_yaml() {
        let path = config_path();
        assert!(path.to_string_lossy().ends_with("config.yaml"));
    }

    #[test]
    fn test_default_config_dir() {
        let dir = default_config_dir();
        assert!(!dir.as_os_str().is_empty());
        assert!(dir.to_string_lossy().contains("rabby-terminal"));
    }

    #[test]
    fn test_executable_dir() {
        // During tests, current_exe points at the test binary.
        let dir = executable_dir();
        assert!(dir.is_some());
    }

    #[test]
    fn test_portable_env_var_name() {
        assert_eq!(PORTABLE_ENV_VAR, "RABBY_TERMINAL_PORTABLE");
    }
}
