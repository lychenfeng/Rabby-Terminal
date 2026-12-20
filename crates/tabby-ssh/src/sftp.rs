use anyhow::{Context, Result};
use russh_sftp::client::SftpSession;
use std::sync::Arc;

use crate::client::SshSession;

/// High-level SFTP client wrapping russh-sftp.
pub struct SftpClient {
    session: SftpSession,
}

/// A directory entry from an SFTP listing.
#[derive(Debug, Clone)]
pub struct SftpEntry {
    pub name: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
}

impl SftpClient {
    /// Create an SFTP client from an SSH session's shell channel's underlying connection.
    ///
    /// Note: In a full implementation, this would open a dedicated SFTP subsystem channel.
    /// For now, this provides the API surface; actual integration requires the channel
    /// to be passed from the SSH session.
    pub async fn from_channel<S>(stream: S) -> Result<Self>
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    {
        let session = SftpSession::new(stream)
            .await
            .context("Failed to initialize SFTP session")?;
        Ok(Self { session })
    }

    /// List a directory.
    pub async fn list(&self, path: &str) -> Result<Vec<SftpEntry>> {
        let read_dir = self
            .session
            .read_dir(path)
            .await
            .with_context(|| format!("Failed to read directory {}", path))?;

        let mut entries = Vec::new();
        for entry in read_dir {
            let metadata = entry.metadata();
            entries.push(SftpEntry {
                name: entry.file_name(),
                is_dir: metadata.is_dir(),
                is_symlink: metadata.is_symlink(),
                size: metadata.size.unwrap_or(0),
            });
        }
        Ok(entries)
    }

    /// Read a file's contents.
    pub async fn read_file(&self, path: &str) -> Result<Vec<u8>> {
        self.session
            .read(path)
            .await
            .with_context(|| format!("Failed to read file {}", path))
    }

    /// Write data to a file (creates or overwrites).
    pub async fn write_file(&self, path: &str, data: &[u8]) -> Result<()> {
        self.session
            .write(path, data)
            .await
            .with_context(|| format!("Failed to write file {}", path))
    }

    /// Create a directory.
    pub async fn create_dir(&self, path: &str) -> Result<()> {
        self.session
            .create_dir(path)
            .await
            .with_context(|| format!("Failed to create directory {}", path))
    }

    /// Remove a file.
    pub async fn remove_file(&self, path: &str) -> Result<()> {
        self.session
            .remove_file(path)
            .await
            .with_context(|| format!("Failed to remove file {}", path))
    }

    /// Remove a directory.
    pub async fn remove_dir(&self, path: &str) -> Result<()> {
        self.session
            .remove_dir(path)
            .await
            .with_context(|| format!("Failed to remove directory {}", path))
    }

    /// Rename/move a file or directory.
    pub async fn rename(&self, old: &str, new: &str) -> Result<()> {
        self.session
            .rename(old, new)
            .await
            .with_context(|| format!("Failed to rename {} to {}", old, new))
    }

    /// Check if a path exists.
    pub async fn exists(&self, path: &str) -> Result<bool> {
        self.session
            .try_exists(path)
            .await
            .with_context(|| format!("Failed to check existence of {}", path))
    }

    /// Get metadata for a path.
    pub async fn metadata(&self, path: &str) -> Result<SftpMetadata> {
        let meta = self
            .session
            .metadata(path)
            .await
            .with_context(|| format!("Failed to get metadata for {}", path))?;
        Ok(SftpMetadata {
            is_dir: meta.is_dir(),
            is_symlink: meta.is_symlink(),
            size: meta.size.unwrap_or(0),
        })
    }

    /// Upload a local file to the remote path.
    pub async fn upload(&self, local_path: &str, remote_path: &str) -> Result<()> {
        let data = std::fs::read(local_path)
            .with_context(|| format!("Failed to read local file {}", local_path))?;
        self.write_file(remote_path, &data).await
    }

    /// Download a remote file to a local path.
    pub async fn download(&self, remote_path: &str, local_path: &str) -> Result<()> {
        let data = self.read_file(remote_path).await?;
        std::fs::write(local_path, data)
            .with_context(|| format!("Failed to write local file {}", local_path))?;
        Ok(())
    }

    /// Close the SFTP session.
    pub async fn close(self) -> Result<()> {
        self.session.close().await.context("Failed to close SFTP session")?;
        Ok(())
    }
}

/// Simplified metadata for an SFTP path.
#[derive(Debug, Clone)]
pub struct SftpMetadata {
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sftp_entry_creation() {
        let entry = SftpEntry {
            name: "test.txt".to_string(),
            is_dir: false,
            is_symlink: false,
            size: 1024,
        };
        assert_eq!(entry.name, "test.txt");
        assert!(!entry.is_dir);
        assert_eq!(entry.size, 1024);
    }

    #[test]
    fn test_sftp_metadata_creation() {
        let meta = SftpMetadata {
            is_dir: true,
            is_symlink: false,
            size: 0,
        };
        assert!(meta.is_dir);
        assert_eq!(meta.size, 0);
    }
}