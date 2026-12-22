#[cfg(unix)]
use std::env;
#[cfg(windows)]
use std::process::Command;

/// Shell information
#[derive(Debug, Clone)]
pub struct ShellInfo {
    pub name: String,
    pub path: String,
    pub is_default: bool,
}

/// Shell detector for finding available shells
pub struct ShellDetector;

impl ShellDetector {
    /// Detect the default shell
    pub fn detect_default() -> Option<ShellInfo> {
        #[cfg(unix)]
        {
            if let Ok(shell) = env::var("SHELL") {
                return Some(ShellInfo {
                    name: shell.rsplit('/').next().unwrap_or("shell").to_string(),
                    path: shell.clone(),
                    is_default: true,
                });
            }
            None
        }

        #[cfg(windows)]
        {
            // On Windows, try to detect available shells
            if let Ok(output) = Command::new("powershell")
                .arg("-Command")
                .arg("echo 'powershell'")
                .output()
            {
                if output.status.success() {
                    return Some(ShellInfo {
                        name: "powershell".to_string(),
                        path: "powershell".to_string(),
                        is_default: true,
                    });
                }
            }

            Some(ShellInfo {
                name: "cmd".to_string(),
                path: "cmd.exe".to_string(),
                is_default: true,
            })
        }

        #[cfg(not(any(unix, windows)))]
        {
            None
        }
    }

    /// List all available shells (simplified implementation)
    pub fn list_shells() -> Vec<ShellInfo> {
        let mut shells = Vec::new();

        #[cfg(unix)]
        {
            // Common shell paths on Unix-like systems
            let common_shells = vec![
                ("/bin/bash", "bash"),
                ("/bin/zsh", "zsh"),
                ("/bin/sh", "sh"),
                ("/bin/fish", "fish"),
                ("/usr/bin/bash", "bash"),
                ("/usr/bin/zsh", "zsh"),
                ("/usr/local/bin/bash", "bash"),
                ("/usr/local/bin/zsh", "zsh"),
                ("/opt/homebrew/bin/bash", "bash"),
                ("/opt/homebrew/bin/zsh", "zsh"),
            ];

            for (path, name) in common_shells {
                if std::path::Path::new(path).exists() {
                    shells.push(ShellInfo {
                        name: name.to_string(),
                        path: path.to_string(),
                        is_default: false,
                    });
                }
            }
        }

        #[cfg(windows)]
        {
            // Windows shells
            shells.push(ShellInfo {
                name: "cmd".to_string(),
                path: "cmd.exe".to_string(),
                is_default: false,
            });
            shells.push(ShellInfo {
                name: "powershell".to_string(),
                path: "powershell.exe".to_string(),
                is_default: false,
            });
            shells.push(ShellInfo {
                name: "pwsh".to_string(),
                path: "pwsh.exe".to_string(),
                is_default: false,
            });
        }

        shells
    }

    /// Get shell name from path
    pub fn shell_name_from_path(path: &str) -> String {
        path.rsplit('/')
            .next()
            .or_else(|| path.rsplit('\\').next())
            .unwrap_or(path)
            .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_default_shell() {
        let shell = ShellDetector::detect_default();
        // On most systems, we should detect some shell
        assert!(shell.is_some() || cfg!(target_os = "windows"));
    }

    #[test]
    fn test_list_shells() {
        let shells = ShellDetector::list_shells();
        // Should return at least one shell on most systems
        assert!(!shells.is_empty() || cfg!(target_os = "windows"));
    }

    #[test]
    fn test_shell_name_from_path() {
        assert_eq!(ShellDetector::shell_name_from_path("/bin/zsh"), "zsh");
        assert_eq!(ShellDetector::shell_name_from_path("/usr/bin/bash"), "bash");
        assert_eq!(ShellDetector::shell_name_from_path("cmd.exe"), "cmd.exe");
    }
}
