use anyhow::{Context, Result};

/// The GitHub repository that publishes Rabby Terminal releases.
///
/// Override at compile time with `RABBY_TERMINAL_UPDATE_OWNER` /
/// `RABBY_TERMINAL_UPDATE_REPO` env vars during CI (the legacy `TABBY_UPDATE_*`
/// vars are also honored), or edit the defaults here.
pub const DEFAULT_REPO_OWNER: &str = "rabby-terminal";
pub const DEFAULT_REPO_NAME: &str = "rabby-terminal";

/// The result of checking for updates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheck {
    /// Running the latest version.
    UpToDate,
    /// A newer version is available.
    UpdateAvailable { latest: String },
    /// The check failed (network error, etc.).
    Error(String),
}

/// Auto-update helper (FR-PL07 / T-E02).
///
/// Checks GitHub releases for a newer version and optionally performs the
/// update. The actual binary replacement is handled by `self_update`.
#[allow(dead_code)]
pub struct Updater {
    owner: String,
    repo: String,
    bin_name: String,
    current_version: String,
}

#[allow(dead_code)]
impl Updater {
    /// Create an updater for the current application.
    pub fn new() -> Self {
        Self {
            owner: std::env::var("RABBY_TERMINAL_UPDATE_OWNER")
                .or_else(|_| std::env::var("TABBY_UPDATE_OWNER"))
                .unwrap_or_else(|_| DEFAULT_REPO_OWNER.to_string()),
            repo: std::env::var("RABBY_TERMINAL_UPDATE_REPO")
                .or_else(|_| std::env::var("TABBY_UPDATE_REPO"))
                .unwrap_or_else(|_| DEFAULT_REPO_NAME.to_string()),
            bin_name: "rabby-terminal".to_string(),
            current_version: env!("RABBY_VERSION").to_string(),
        }
    }

    pub fn with_repo(mut self, owner: &str, repo: &str) -> Self {
        self.owner = owner.to_string();
        self.repo = repo.to_string();
        self
    }

    /// Check whether a newer version is available (non-interactive).
    ///
    /// Returns [`UpdateCheck::UpdateAvailable`] with the latest version tag
    /// if one exists, [`UpdateCheck::UpToDate`] otherwise.
    pub fn check(&self) -> UpdateCheck {
        use self_update::backends::github::ReleaseList;

        let releases = match ReleaseList::configure()
            .repo_owner(&self.owner)
            .repo_name(&self.repo)
            .build()
            .and_then(|list| list.fetch())
        {
            Ok(releases) => releases,
            Err(e) => return UpdateCheck::Error(e.to_string()),
        };

        let latest = releases
            .latest()
            .map(|r| r.version().to_string())
            .unwrap_or_default();

        if latest.is_empty() || latest == self.current_version {
            UpdateCheck::UpToDate
        } else {
            UpdateCheck::UpdateAvailable { latest }
        }
    }

    /// Download and install the latest release (interactive; prompts user).
    ///
    /// Returns `true` if an update was performed.
    pub fn update(&self) -> Result<bool> {
        use self_update::backends::github::Update;
        use self_update::VersionStatus;

        let update = Update::configure()
            .repo_owner(&self.owner)
            .repo_name(&self.repo)
            .bin_name(&self.bin_name)
            .current_version(&self.current_version)
            .build()
            .context("Failed to configure updater")?;

        match update.update().context("Update check failed")? {
            VersionStatus::UpToDate(_) => Ok(false),
            VersionStatus::Updated(version) => {
                tracing::info!("Updated to version {}", version);
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    pub fn current_version(&self) -> &str {
        &self.current_version
    }
}

impl Default for Updater {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_updater_new() {
        let updater = Updater::new();
        assert_eq!(updater.current_version(), env!("RABBY_VERSION"));
        assert_eq!(updater.owner, DEFAULT_REPO_OWNER);
        assert_eq!(updater.repo, DEFAULT_REPO_NAME);
    }

    #[test]
    fn test_updater_with_repo() {
        let updater = Updater::new().with_repo("my-org", "my-repo");
        assert_eq!(updater.owner, "my-org");
        assert_eq!(updater.repo, "my-repo");
    }

    #[test]
    fn test_update_check_enum() {
        let up_to_date = UpdateCheck::UpToDate;
        let available = UpdateCheck::UpdateAvailable {
            latest: "1.2.3".to_string(),
        };
        let error = UpdateCheck::Error("network".to_string());

        assert_eq!(up_to_date, UpdateCheck::UpToDate);
        assert_ne!(up_to_date, available);
        assert_ne!(available, error);
    }

    #[test]
    #[ignore] // Requires network access.
    fn test_check_updates() {
        let updater = Updater::new();
        let result = updater.check();
        // Should not panic; result depends on network/repo existence.
        match result {
            UpdateCheck::UpToDate | UpdateCheck::UpdateAvailable { .. } => {}
            UpdateCheck::Error(_) => {}
        }
    }
}
