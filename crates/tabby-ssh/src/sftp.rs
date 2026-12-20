use anyhow::{Context, Result};
use russh_sftp::client::SftpSession;
use tokio::io::AsyncWriteExt;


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
    pub modified: Option<u32>,
    pub permissions: Option<u32>,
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

    /// Resolve a path to its canonical absolute form on the remote host.
    pub async fn canonicalize(&self, path: &str) -> Result<String> {
        self.session
            .canonicalize(path)
            .await
            .with_context(|| format!("Failed to resolve path {}", path))
    }

    /// List a directory, directories first and sorted case-insensitively by name.
    pub async fn list(&self, path: &str) -> Result<Vec<SftpEntry>> {
        let read_dir = self
            .session
            .read_dir(path)
            .await
            .with_context(|| format!("Failed to read directory {}", path))?;

        let mut entries = Vec::new();
        for entry in read_dir {
            let metadata = entry.metadata();
            let is_symlink = metadata.is_symlink();
            let mut is_dir = metadata.is_dir();
            if is_symlink {
                if let Ok(target) = self.session.metadata(entry.path()).await {
                    is_dir = target.is_dir();
                }
            }
            entries.push(SftpEntry {
                name: entry.file_name(),
                is_dir,
                is_symlink,
                size: metadata.size.unwrap_or(0),
                modified: metadata.mtime,
                permissions: metadata.permissions,
            });
        }
        entries.sort_by(|left, right| {
            right
                .is_dir
                .cmp(&left.is_dir)
                .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
        });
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
        let mut file = self
            .session
            .create(path)
            .await
            .with_context(|| format!("Failed to create remote file {}", path))?;
        file.write_all(data)
            .await
            .with_context(|| format!("Failed to write file {}", path))?;
        file.close()
            .await
            .with_context(|| format!("Failed to close file {}", path))?;
        Ok(())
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

    /// Upload a local file to the remote path, streaming the contents.
    pub async fn upload(&self, local_path: &str, remote_path: &str) -> Result<()> {
        let mut local = tokio::fs::File::open(local_path)
            .await
            .with_context(|| format!("Failed to open local file {}", local_path))?;
        let mut remote = self
            .session
            .create(remote_path)
            .await
            .with_context(|| format!("Failed to create remote file {}", remote_path))?;
        tokio::io::copy(&mut local, &mut remote)
            .await
            .with_context(|| format!("Failed to upload {} to {}", local_path, remote_path))?;
        remote
            .close()
            .await
            .with_context(|| format!("Failed to close remote file {}", remote_path))?;
        Ok(())
    }

    /// Download a remote file to a local path, streaming the contents.
    pub async fn download(&self, remote_path: &str, local_path: &str) -> Result<()> {
        let mut remote = self
            .session
            .open(remote_path)
            .await
            .with_context(|| format!("Failed to open remote file {}", remote_path))?;
        let mut local = tokio::fs::File::create(local_path)
            .await
            .with_context(|| format!("Failed to create local file {}", local_path))?;
        tokio::io::copy(&mut remote, &mut local)
            .await
            .with_context(|| format!("Failed to download {} to {}", remote_path, local_path))?;
        local
            .flush()
            .await
            .with_context(|| format!("Failed to flush local file {}", local_path))?;
        remote
            .close()
            .await
            .with_context(|| format!("Failed to close remote file {}", remote_path))?;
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
            modified: Some(1_700_000_000),
            permissions: Some(0o100644),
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