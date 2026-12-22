use std::path::Path;

use anyhow::{Context, Result};

/// The GitHub repository that publishes Rabby Terminal releases.
///
/// Override at compile time with `RABBY_TERMINAL_UPDATE_OWNER` /
/// `RABBY_TERMINAL_UPDATE_REPO` env vars during CI (the legacy `TABBY_UPDATE_*`
/// vars are also honored), or edit the defaults here.
pub const DEFAULT_REPO_OWNER: &str = "lychenfeng";
pub const DEFAULT_REPO_NAME: &str = "Rabby-Terminal";

/// Release asset names to try, most preferred first, for the current platform.
#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
pub const PLATFORM_ASSET_NAMES: &[&str] = &[
    "rabby-terminal-windows-x64-setup.exe",
    "rabby-terminal-windows-x64.zip",
];
#[cfg(all(target_os = "windows", target_arch = "aarch64"))]
pub const PLATFORM_ASSET_NAMES: &[&str] = &[
    "rabby-terminal-windows-arm64-setup.exe",
    "rabby-terminal-windows-arm64.zip",
];
#[cfg(all(target_os = "macos", target_arch = "x86_64"))]
pub const PLATFORM_ASSET_NAMES: &[&str] = &[
    "rabby-terminal-macos-x86_64.dmg",
    "rabby-terminal-macos-x86_64.zip",
];
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub const PLATFORM_ASSET_NAMES: &[&str] = &[
    "rabby-terminal-macos-arm64.dmg",
    "rabby-terminal-macos-arm64.zip",
];
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub const PLATFORM_ASSET_NAMES: &[&str] = &[
    "rabby-terminal-linux-amd64.deb",
    "rabby-terminal-linux-x86_64.deb",
    "rabby-terminal-linux-x86_64.tar.gz",
];
#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
pub const PLATFORM_ASSET_NAMES: &[&str] = &[
    "rabby-terminal-linux-arm64.deb",
    "rabby-terminal-linux-aarch64.deb",
    "rabby-terminal-linux-aarch64.tar.gz",
];
#[cfg(not(any(
    all(
        target_os = "windows",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ),
    all(
        target_os = "macos",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ),
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ),
)))]
pub const PLATFORM_ASSET_NAMES: &[&str] = &[];

/// A downloadable GitHub release asset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateAsset {
    pub name: String,
    pub download_url: String,
    /// Optional GitHub-provided digest, e.g. `sha256:<hex>`.
    pub digest: Option<String>,
}

/// A newer release found by [`Updater::check_release`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvailableUpdate {
    pub version: String,
    pub assets: Vec<UpdateAsset>,
    pub release_url: Option<String>,
}

/// Pick the first preferred asset name that exists in the release.
pub fn select_asset(assets: &[UpdateAsset], preferred_names: &[&str]) -> Option<UpdateAsset> {
    preferred_names.iter().find_map(|name| {
        assets
            .iter()
            .find(|asset| asset.name.eq_ignore_ascii_case(name))
            .cloned()
    })
}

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

    /// The full GitHub repository URL for the configured owner/repo.
    pub fn repository_url(&self) -> String {
        format!("https://github.com/{}/{}", self.owner, self.repo)
    }

    /// The short `owner/repo` display name.
    pub fn repository_name(&self) -> String {
        format!("{}/{}", self.owner, self.repo)
    }

    fn fetch_releases(&self) -> std::result::Result<Vec<self_update::Release>, String> {
        use self_update::backends::github::ReleaseList;

        ReleaseList::configure()
            .repo_owner(&self.owner)
            .repo_name(&self.repo)
            .build()
            .and_then(|list| list.fetch())
            .map(|releases| releases.into_vec())
            .map_err(|error| error.to_string())
    }

    /// Check whether a newer version is available, returning its release assets.
    pub fn check_release(&self) -> std::result::Result<Option<AvailableUpdate>, String> {
        let releases = self.fetch_releases()?;
        let Some(latest) = releases
            .iter()
            .filter(|release| !release.version().contains('-'))
            .max_by(|left, right| {
                self_update::version::cmp_versions(left.version(), right.version())
                    .unwrap_or_else(|_| left.version().cmp(right.version()))
            })
        else {
            return Ok(None);
        };
        let version = latest.version().to_string();
        let is_newer =
            self_update::version::bump_is_greater(&self.current_version, &version).unwrap_or(false);
        if !is_newer {
            return Ok(None);
        }
        let assets = latest
            .assets()
            .iter()
            .map(|asset| UpdateAsset {
                name: asset.name().to_string(),
                download_url: asset.download_url().to_string(),
                digest: asset.digest().map(str::to_string),
            })
            .collect();
        Ok(Some(AvailableUpdate {
            version,
            assets,
            release_url: latest.release_notes_url().map(str::to_string),
        }))
    }

    /// Check whether a newer version is available (non-interactive).
    ///
    /// Returns [`UpdateCheck::UpdateAvailable`] with the latest version tag
    /// if one exists, [`UpdateCheck::UpToDate`] otherwise.
    pub fn check(&self) -> UpdateCheck {
        match self.check_release() {
            Ok(Some(update)) => UpdateCheck::UpdateAvailable {
                latest: update.version,
            },
            Ok(None) => UpdateCheck::UpToDate,
            Err(error) => UpdateCheck::Error(error),
        }
    }

    /// Download a release asset to `dest`.
    ///
    /// GitHub's release asset API URL requires the octet-stream Accept header
    /// on API-hosted download URLs.
    pub fn download_asset(
        &self,
        asset: &UpdateAsset,
        dest: &Path,
    ) -> std::result::Result<(), String> {
        let mut download = self_update::Download::from_url(asset.download_url.clone());
        download.request_header("Accept", "application/octet-stream");
        download.timeout(std::time::Duration::from_secs(120));
        {
            let file = std::fs::File::create(dest).map_err(|error| error.to_string())?;
            download
                .download_to(file)
                .map_err(|error| error.to_string())?;
        }
        if let Some(digest) = asset.digest.as_deref() {
            verify_sha256(dest, digest)?;
        }
        Ok(())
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

fn verify_sha256(path: &Path, expected: &str) -> std::result::Result<(), String> {
    use sha2::{Digest, Sha256};

    let Some(expected_hex) = expected.strip_prefix("sha256:") else {
        return Ok(());
    };
    let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
    let digest = Sha256::digest(&bytes);
    let actual: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    if actual.eq_ignore_ascii_case(expected_hex.trim()) {
        Ok(())
    } else {
        Err(format!(
            "checksum mismatch: expected {expected_hex}, got {actual}"
        ))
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
        assert_eq!(
            updater.repository_url(),
            "https://github.com/my-org/my-repo"
        );
        assert_eq!(updater.repository_name(), "my-org/my-repo");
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
    fn test_select_asset_prefers_first_available() {
        let assets = vec![
            UpdateAsset {
                name: "rabby-terminal-linux-x86_64.tar.gz".to_string(),
                download_url: "https://example/tar.gz".to_string(),
                digest: None,
            },
            UpdateAsset {
                name: "rabby-terminal-linux-amd64.deb".to_string(),
                download_url: "https://example/deb".to_string(),
                digest: Some("sha256:deadbeef".to_string()),
            },
        ];
        let selected = select_asset(
            &assets,
            &[
                "rabby-terminal-linux-amd64.deb",
                "rabby-terminal-linux-x86_64.tar.gz",
            ],
        )
        .expect("asset selected");
        assert_eq!(selected.name, "rabby-terminal-linux-amd64.deb");

        let fallback = select_asset(
            &assets,
            &[
                "rabby-terminal-linux-arm64.deb",
                "rabby-terminal-linux-x86_64.tar.gz",
            ],
        )
        .expect("fallback asset selected");
        assert_eq!(fallback.name, "rabby-terminal-linux-x86_64.tar.gz");

        assert!(select_asset(&assets, &["missing"]).is_none());
    }

    #[test]
    fn test_verify_sha256() {
        let dir = std::env::temp_dir().join(format!("rabby-updater-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("asset.bin");
        std::fs::write(&path, b"hello").unwrap();
        // sha256("hello")
        let expected = "sha256:2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
        assert!(verify_sha256(&path, expected).is_ok());
        assert!(verify_sha256(&path, "sha256:00").is_err());
        assert!(verify_sha256(&path, "md5:whatever").is_ok());
        let _ = std::fs::remove_dir_all(&dir);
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
