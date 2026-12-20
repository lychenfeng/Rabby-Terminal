use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

use crate::extension::{Extension, ExtensionHost, check_compatibility};

/// Metadata describing an extension package (manifest).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ExtensionManifest {
    /// Unique extension identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Extension version (semver).
    pub version: String,
    /// Minimum required extension API version.
    pub api_version: String,
    /// Entry point description (for future WASM/dylib loading).
    #[serde(default)]
    pub entry: Option<String>,
    /// Permissions requested by the extension (FR-EXT04).
    #[serde(default)]
    pub permissions: Vec<String>,
}

/// A discovered extension package.
#[derive(Debug, Clone)]
pub struct DiscoveredExtension {
    pub manifest: ExtensionManifest,
    pub path: PathBuf,
}

/// Discover extension packages in a directory.
///
/// Extensions are discovered by looking for `tabby-extension.json` manifest
/// files in subdirectories of the given path.
pub fn discover_extensions(dir: &Path) -> Result<Vec<DiscoveredExtension>> {
    if !dir.exists() {
        return Ok(Vec::new());
    }

    let mut extensions = Vec::new();
    let entries = std::fs::read_dir(dir)
        .with_context(|| format!("Failed to read extension directory: {:?}", dir))?;

    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }

        let manifest_path = path.join("tabby-extension.json");
        if !manifest_path.exists() {
            continue;
        }

        let content = std::fs::read_to_string(&manifest_path)
            .with_context(|| format!("Failed to read manifest: {:?}", manifest_path))?;
        let manifest: ExtensionManifest = serde_json::from_str(&content)
            .with_context(|| format!("Failed to parse manifest: {:?}", manifest_path))?;

        extensions.push(DiscoveredExtension { manifest, path });
    }

    Ok(extensions)
}

/// Check if a discovered extension is compatible with the host API version.
pub fn check_extension_compatibility(ext: &DiscoveredExtension) -> Result<()> {
    let required = parse_semver(&ext.manifest.api_version)
        .context("Invalid API version in extension manifest")?;
    let current = crate::extension::EXTENSION_API_VERSION;

    if !current.is_compatible_with(&required) {
        anyhow::bail!(
            "Extension '{}' requires API version {} but host provides {}",
            ext.manifest.id,
            ext.manifest.api_version,
            current
        );
    }
    Ok(())
}

/// Parse a "major.minor.patch" version string.
fn parse_semver(s: &str) -> Option<crate::extension::SemVer> {
    let parts: Vec<&str> = s.split('.').collect();
    if parts.len() != 3 {
        return None;
    }
    Some(crate::extension::SemVer {
        major: parts[0].parse().ok()?,
        minor: parts[1].parse().ok()?,
        patch: parts[2].parse().ok()?,
    })
}

/// Load and register all compatible extensions from a directory.
///
/// Note: This registers extensions that are compiled into the host (native
/// extensions). Dynamic/WASM loading is a future milestone (T-G04).
pub fn load_extensions(
    dir: &Path,
    host: &mut ExtensionHost,
    native_extensions: &[Box<dyn Extension>],
) -> Result<(Vec<String>, Vec<String>)> {
    let mut loaded = Vec::new();
    let mut rejected = Vec::new();

    // Register native (compiled-in) extensions.
    for ext in native_extensions {
        match check_compatibility(ext.as_ref()) {
            Ok(()) => {
                ext.register(host);
                loaded.push(ext.id().to_string());
            }
            Err(e) => {
                rejected.push(e);
            }
        }
    }

    // Discover and validate manifest-based extensions.
    let discovered = discover_extensions(dir)?;
    for disc in discovered {
        match check_extension_compatibility(&disc) {
            Ok(()) => {
                // Manifest validated; actual registration requires a native
                // impl or WASM runtime (future). For now, log acceptance.
                tracing::info!(
                    "Extension '{}' v{} is compatible (registration pending runtime)",
                    disc.manifest.id,
                    disc.manifest.version
                );
                loaded.push(disc.manifest.id);
            }
            Err(e) => {
                rejected.push(e.to_string());
            }
        }
    }

    Ok((loaded, rejected))
}

/// The default extension directory (platform-specific).
pub fn default_extension_dir() -> PathBuf {
    std::env::var("HOME")
        .map(|h| {
            PathBuf::from(h)
                .join(".config")
                .join("tabby-rust")
                .join("extensions")
        })
        .unwrap_or_else(|_| PathBuf::from(".config/tabby-rust/extensions"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn write_manifest(dir: &Path, id: &str, api_version: &str) {
        let manifest = ExtensionManifest {
            id: id.to_string(),
            name: format!("{} Name", id),
            version: "1.0.0".to_string(),
            api_version: api_version.to_string(),
            entry: None,
            permissions: vec![],
        };
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(
            dir.join("tabby-extension.json"),
            serde_json::to_string_pretty(&manifest).unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn test_discover_extensions_empty() {
        let dir = TempDir::new().unwrap();
        let extensions = discover_extensions(dir.path()).unwrap();
        assert!(extensions.is_empty());
    }

    #[test]
    fn test_discover_extensions_nonexistent() {
        let extensions = discover_extensions(Path::new("/nonexistent/path")).unwrap();
        assert!(extensions.is_empty());
    }

    #[test]
    fn test_discover_extension() {
        let dir = TempDir::new().unwrap();
        let ext_dir = dir.path().join("my-ext");
        write_manifest(&ext_dir, "my-ext", "1.0.0");

        let extensions = discover_extensions(dir.path()).unwrap();
        assert_eq!(extensions.len(), 1);
        assert_eq!(extensions[0].manifest.id, "my-ext");
        assert_eq!(extensions[0].manifest.api_version, "1.0.0");
    }

    #[test]
    fn test_discover_skips_dirs_without_manifest() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir_all(dir.path().join("no-manifest")).unwrap();
        let extensions = discover_extensions(dir.path()).unwrap();
        assert!(extensions.is_empty());
    }

    #[test]
    fn test_check_compatibility_ok() {
        let dir = TempDir::new().unwrap();
        let ext_dir = dir.path().join("good-ext");
        write_manifest(&ext_dir, "good-ext", "1.0.0");

        let extensions = discover_extensions(dir.path()).unwrap();
        assert!(check_extension_compatibility(&extensions[0]).is_ok());
    }

    #[test]
    fn test_check_compatibility_reject() {
        let dir = TempDir::new().unwrap();
        let ext_dir = dir.path().join("bad-ext");
        write_manifest(&ext_dir, "bad-ext", "99.0.0");

        let extensions = discover_extensions(dir.path()).unwrap();
        assert!(check_extension_compatibility(&extensions[0]).is_err());
    }

    #[test]
    fn test_parse_semver() {
        let v = parse_semver("1.2.3").unwrap();
        assert_eq!(v.major, 1);
        assert_eq!(v.minor, 2);
        assert_eq!(v.patch, 3);

        assert!(parse_semver("invalid").is_none());
        assert!(parse_semver("1.2").is_none());
    }

    #[test]
    fn test_load_extensions_native() {
        struct TestExt;
        impl Extension for TestExt {
            fn id(&self) -> &str {
                "native-test"
            }
            fn name(&self) -> &str {
                "Native Test"
            }
            fn version(&self) -> crate::extension::SemVer {
                crate::extension::SemVer::new(1, 0, 0)
            }
            fn required_api_version(&self) -> crate::extension::SemVer {
                crate::extension::SemVer::new(1, 0, 0)
            }
            fn register(&self, host: &mut ExtensionHost) {
                host.register_command(crate::extension::ExtensionCommand {
                    id: "native-test.cmd".to_string(),
                    title: "Native Test Command".to_string(),
                    category: "Test".to_string(),
                    handler: Box::new(|| {}),
                });
            }
        }

        let dir = TempDir::new().unwrap();
        let mut host = ExtensionHost::new();
        let native: Vec<Box<dyn Extension>> = vec![Box::new(TestExt)];

        let (loaded, rejected) = load_extensions(dir.path(), &mut host, &native).unwrap();
        assert_eq!(loaded, vec!["native-test"]);
        assert!(rejected.is_empty());
        assert!(host.get_command("native-test.cmd").is_some());
    }

    #[test]
    fn test_default_extension_dir() {
        let dir = default_extension_dir();
        assert!(dir.to_string_lossy().contains("extensions"));
    }
}