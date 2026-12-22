use anyhow::{Context, Result};
use async_trait::async_trait;
use std::path::{Path, PathBuf};

/// A storage backend for sync packages (FR-SY01..SY05).
#[async_trait]
pub trait Backend: Send + Sync {
    /// Test connectivity and credentials (FR-SY05).
    async fn test(&self) -> Result<()>;

    /// Store bytes at the given path (creating parent directories as needed).
    async fn put(&self, path: &str, data: &[u8]) -> Result<()>;

    /// Read bytes from the given path.
    async fn get(&self, path: &str) -> Result<Vec<u8>>;

    /// Whether an object exists at the given path.
    async fn exists(&self, path: &str) -> Result<bool>;

    /// List objects under the given prefix.
    async fn list(&self, prefix: &str) -> Result<Vec<String>>;

    /// Delete the object at the given path.
    async fn delete(&self, path: &str) -> Result<()>;

    /// A human-readable name for this backend type.
    fn name(&self) -> &str;
}

/// Configuration for a sync backend.
#[derive(Debug, Clone)]
pub enum BackendConfig {
    /// Local directory backend (FR-SY03, offline backup / testing).
    LocalDir { path: PathBuf },
    /// WebDAV backend (FR-SY01).
    WebDAV {
        url: String,
        username: Option<String>,
        password: Option<String>,
        bearer_token: Option<String>,
    },
    /// S3-compatible backend (FR-SY02).
    S3 {
        endpoint: Option<String>,
        region: String,
        bucket: String,
        access_key: String,
        secret_key: String,
        path_style: bool,
    },
}

/// Create a backend from configuration.
pub fn create_backend(config: &BackendConfig) -> Result<Box<dyn Backend>> {
    match config {
        BackendConfig::LocalDir { path } => Ok(Box::new(LocalDirBackend::new(path.clone()))),
        BackendConfig::WebDAV {
            url,
            username,
            password,
            bearer_token,
        } => Ok(Box::new(crate::webdav::WebDavBackend::new(
            url.clone(),
            username.clone(),
            password.clone(),
            bearer_token.clone(),
        )?)),
        BackendConfig::S3 {
            endpoint,
            region,
            bucket,
            access_key,
            secret_key,
            path_style,
        } => Ok(Box::new(crate::s3::S3Backend::new(
            endpoint.as_deref(),
            region,
            bucket,
            access_key,
            secret_key,
            *path_style,
        )?)),
    }
}

/// A local-directory sync backend (FR-SY03). Useful for offline backup and testing.
pub struct LocalDirBackend {
    root: PathBuf,
}

impl LocalDirBackend {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn resolve(&self, path: &str) -> PathBuf {
        self.root.join(path)
    }
}

#[async_trait]
impl Backend for LocalDirBackend {
    async fn test(&self) -> Result<()> {
        std::fs::create_dir_all(&self.root)
            .with_context(|| format!("Failed to create backend directory: {:?}", self.root))?;
        Ok(())
    }

    async fn put(&self, path: &str, data: &[u8]) -> Result<()> {
        let full_path = self.resolve(path);
        if let Some(parent) = full_path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("Failed to create directory: {:?}", parent))?;
        }
        std::fs::write(&full_path, data)
            .with_context(|| format!("Failed to write file: {:?}", full_path))?;
        Ok(())
    }

    async fn get(&self, path: &str) -> Result<Vec<u8>> {
        let full_path = self.resolve(path);
        std::fs::read(&full_path).with_context(|| format!("Failed to read file: {:?}", full_path))
    }

    async fn exists(&self, path: &str) -> Result<bool> {
        Ok(self.resolve(path).is_file())
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>> {
        let search_dir = if prefix.is_empty() {
            self.root.clone()
        } else {
            self.resolve(prefix)
        };

        if !search_dir.exists() {
            return Ok(Vec::new());
        }

        let mut results = Vec::new();
        Self::walk_dir(&search_dir, &self.root, &mut results)?;
        Ok(results)
    }

    async fn delete(&self, path: &str) -> Result<()> {
        let full_path = self.resolve(path);
        if full_path.is_dir() {
            std::fs::remove_dir_all(&full_path)
                .with_context(|| format!("Failed to remove directory: {:?}", full_path))?;
        } else {
            std::fs::remove_file(&full_path)
                .with_context(|| format!("Failed to remove file: {:?}", full_path))?;
        }
        Ok(())
    }

    fn name(&self) -> &str {
        "local-dir"
    }
}

impl LocalDirBackend {
    fn walk_dir(dir: &Path, root: &Path, results: &mut Vec<String>) -> Result<()> {
        let entries = std::fs::read_dir(dir)
            .with_context(|| format!("Failed to read directory: {:?}", dir))?;
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() {
                Self::walk_dir(&path, root, results)?;
            } else if let Ok(relative) = path.strip_prefix(root) {
                results.push(relative.to_string_lossy().replace('\\', "/"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[tokio::test]
    async fn test_local_dir_backend_put_get() {
        let dir = TempDir::new().unwrap();
        let backend = LocalDirBackend::new(dir.path().to_path_buf());

        backend.test().await.unwrap();
        backend.put("test/file.enc", b"hello world").await.unwrap();
        let data = backend.get("test/file.enc").await.unwrap();
        assert_eq!(data, b"hello world");
    }

    #[tokio::test]
    async fn test_local_dir_backend_list() {
        let dir = TempDir::new().unwrap();
        let backend = LocalDirBackend::new(dir.path().to_path_buf());

        backend.test().await.unwrap();
        backend.put("a.enc", b"aaa").await.unwrap();
        backend.put("b.enc", b"bbb").await.unwrap();
        backend.put("sub/c.enc", b"ccc").await.unwrap();

        let mut listed = backend.list("").await.unwrap();
        listed.sort();
        assert_eq!(listed.len(), 3);
        assert!(listed.contains(&"a.enc".to_string()));
        assert!(listed.contains(&"sub/c.enc".to_string()));
    }

    #[tokio::test]
    async fn test_local_dir_backend_delete() {
        let dir = TempDir::new().unwrap();
        let backend = LocalDirBackend::new(dir.path().to_path_buf());

        backend.test().await.unwrap();
        backend.put("file.enc", b"data").await.unwrap();
        assert!(backend.get("file.enc").await.is_ok());

        backend.delete("file.enc").await.unwrap();
        assert!(backend.get("file.enc").await.is_err());
    }

    #[tokio::test]
    async fn test_local_dir_backend_overwrite() {
        let dir = TempDir::new().unwrap();
        let backend = LocalDirBackend::new(dir.path().to_path_buf());

        backend.test().await.unwrap();
        backend.put("file.enc", b"old").await.unwrap();
        backend.put("file.enc", b"new").await.unwrap();
        let data = backend.get("file.enc").await.unwrap();
        assert_eq!(data, b"new");
    }

    #[tokio::test]
    async fn test_local_dir_backend_list_empty() {
        let dir = TempDir::new().unwrap();
        let backend = LocalDirBackend::new(dir.path().to_path_buf());
        backend.test().await.unwrap();
        let listed = backend.list("").await.unwrap();
        assert!(listed.is_empty());
    }

    #[tokio::test]
    async fn test_backend_config_creation() {
        let dir = TempDir::new().unwrap();
        let config = BackendConfig::LocalDir {
            path: dir.path().to_path_buf(),
        };
        let backend = create_backend(&config).unwrap();
        assert_eq!(backend.name(), "local-dir");
    }

    #[tokio::test]
    async fn test_webdav_backend_creation() {
        let config = BackendConfig::WebDAV {
            url: "https://dav.example.com".to_string(),
            username: None,
            password: None,
            bearer_token: None,
        };
        let backend = create_backend(&config).unwrap();
        assert_eq!(backend.name(), "webdav");
    }

    #[tokio::test]
    async fn test_s3_backend_creation() {
        let config = BackendConfig::S3 {
            endpoint: None,
            region: "us-east-1".to_string(),
            bucket: "test-bucket".to_string(),
            access_key: "AKIAIOSFODNN7EXAMPLE".to_string(),
            secret_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".to_string(),
            path_style: false,
        };
        let backend = create_backend(&config).unwrap();
        assert_eq!(backend.name(), "s3");
    }
}
