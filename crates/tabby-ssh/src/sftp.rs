use anyhow::{Context, Result};
use russh_sftp::client::SftpSession;
use russh_sftp::protocol::OpenFlags;
use std::io::SeekFrom;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

/// Outcome of a streaming transfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferOutcome {
    Completed,
    Cancelled,
}

/// How a transfer should proceed given what already exists at the destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TransferPlan {
    Restart,
    Complete,
    Resume(u64),
}

fn plan_transfer(existing_size: Option<u64>, source_size: u64) -> TransferPlan {
    match existing_size {
        Some(size) if size == source_size => TransferPlan::Complete,
        Some(size) if size > 0 && size < source_size => TransferPlan::Resume(size),
        _ => TransferPlan::Restart,
    }
}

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
        let cancel = AtomicBool::new(false);
        let outcome = self
            .upload_with_progress(local_path, remote_path, &cancel, &mut |_| {})
            .await?;
        if outcome == TransferOutcome::Cancelled {
            anyhow::bail!("Upload cancelled");
        }
        Ok(())
    }

    /// Upload a local file with progress reporting and cancellation support.
    pub async fn upload_with_progress(
        &self,
        local_path: &str,
        remote_path: &str,
        cancel: &AtomicBool,
        on_progress: &mut dyn FnMut(u64),
    ) -> Result<TransferOutcome> {
        let mut local = tokio::fs::File::open(local_path)
            .await
            .with_context(|| format!("Failed to open local file {}", local_path))?;
        let source_size = local
            .metadata()
            .await
            .with_context(|| format!("Failed to stat local file {}", local_path))?
            .len();
        let existing_size = match self.metadata(remote_path).await {
            Ok(meta) if meta.is_dir => {
                anyhow::bail!("Remote path {} is a directory", remote_path);
            }
            Ok(meta) => Some(meta.size),
            Err(_) => None,
        };
        let plan = plan_transfer(existing_size, source_size);
        if plan == TransferPlan::Complete {
            on_progress(source_size);
            return Ok(TransferOutcome::Completed);
        }
        let offset = match plan {
            TransferPlan::Resume(offset) => offset,
            _ => 0,
        };
        let mut remote = if offset > 0 {
            let mut file = self
                .session
                .open_with_flags(remote_path, OpenFlags::WRITE)
                .await
                .with_context(|| {
                    format!("Failed to open remote file {} for resume", remote_path)
                })?;
            file.seek(SeekFrom::Start(offset))
                .await
                .with_context(|| format!("Failed to seek remote file {}", remote_path))?;
            file
        } else {
            self.session
                .create(remote_path)
                .await
                .with_context(|| format!("Failed to create remote file {}", remote_path))?
        };
        if offset > 0 {
            local
                .seek(SeekFrom::Start(offset))
                .await
                .with_context(|| format!("Failed to seek local file {}", local_path))?;
        }
        let mut buffer = vec![0u8; 64 * 1024];
        let mut transferred = offset;
        if offset > 0 {
            on_progress(transferred);
        }
        loop {
            if cancel.load(Ordering::Relaxed) {
                let _ = remote.close().await;
                return Ok(TransferOutcome::Cancelled);
            }
            let read = local
                .read(&mut buffer)
                .await
                .with_context(|| format!("Failed to read local file {}", local_path))?;
            if read == 0 {
                break;
            }
            remote
                .write_all(&buffer[..read])
                .await
                .with_context(|| format!("Failed to write remote file {}", remote_path))?;
            transferred += read as u64;
            on_progress(transferred);
        }
        remote
            .close()
            .await
            .with_context(|| format!("Failed to close remote file {}", remote_path))?;
        Ok(TransferOutcome::Completed)
    }

    /// Download a remote file to a local path, streaming the contents.
    pub async fn download(&self, remote_path: &str, local_path: &str) -> Result<()> {
        let cancel = AtomicBool::new(false);
        let outcome = self
            .download_with_progress(remote_path, local_path, &cancel, &mut |_| {})
            .await?;
        if outcome == TransferOutcome::Cancelled {
            anyhow::bail!("Download cancelled");
        }
        Ok(())
    }

    /// Download a remote file with progress reporting and cancellation support.
    pub async fn download_with_progress(
        &self,
        remote_path: &str,
        local_path: &str,
        cancel: &AtomicBool,
        on_progress: &mut dyn FnMut(u64),
    ) -> Result<TransferOutcome> {
        let source_size = self
            .metadata(remote_path)
            .await
            .with_context(|| format!("Failed to stat remote file {}", remote_path))?
            .size;
        let existing_size = tokio::fs::metadata(local_path)
            .await
            .ok()
            .filter(|meta| meta.is_file())
            .map(|meta| meta.len());
        let plan = plan_transfer(existing_size, source_size);
        if plan == TransferPlan::Complete {
            on_progress(source_size);
            return Ok(TransferOutcome::Completed);
        }
        let offset = match plan {
            TransferPlan::Resume(offset) => offset,
            _ => 0,
        };
        let mut remote = self
            .session
            .open(remote_path)
            .await
            .with_context(|| format!("Failed to open remote file {}", remote_path))?;
        if offset > 0 {
            remote
                .seek(SeekFrom::Start(offset))
                .await
                .with_context(|| format!("Failed to seek remote file {}", remote_path))?;
        }
        let mut local = if offset > 0 {
            tokio::fs::OpenOptions::new()
                .write(true)
                .open(local_path)
                .await
                .with_context(|| format!("Failed to open local file {}", local_path))?
        } else {
            tokio::fs::File::create(local_path)
                .await
                .with_context(|| format!("Failed to create local file {}", local_path))?
        };
        if offset > 0 {
            local
                .seek(SeekFrom::Start(offset))
                .await
                .with_context(|| format!("Failed to seek local file {}", local_path))?;
        }
        let mut buffer = vec![0u8; 64 * 1024];
        let mut transferred = offset;
        if offset > 0 {
            on_progress(transferred);
        }
        loop {
            if cancel.load(Ordering::Relaxed) {
                let _ = local.flush().await;
                let _ = remote.close().await;
                return Ok(TransferOutcome::Cancelled);
            }
            let read = remote
                .read(&mut buffer)
                .await
                .with_context(|| format!("Failed to read remote file {}", remote_path))?;
            if read == 0 {
                break;
            }
            local
                .write_all(&buffer[..read])
                .await
                .with_context(|| format!("Failed to write local file {}", local_path))?;
            transferred += read as u64;
            on_progress(transferred);
        }
        local
            .flush()
            .await
            .with_context(|| format!("Failed to flush local file {}", local_path))?;
        remote
            .close()
            .await
            .with_context(|| format!("Failed to close remote file {}", remote_path))?;
        Ok(TransferOutcome::Completed)
    }

    /// Close the SFTP session.
    pub async fn close(self) -> Result<()> {
        self.session
            .close()
            .await
            .context("Failed to close SFTP session")?;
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
    fn test_plan_transfer_resumes_partial_destination() {
        assert_eq!(plan_transfer(Some(40), 100), TransferPlan::Resume(40));
        assert_eq!(plan_transfer(Some(1), 2), TransferPlan::Resume(1));
    }

    #[test]
    fn test_plan_transfer_restarts_when_destination_is_missing_or_larger() {
        assert_eq!(plan_transfer(None, 100), TransferPlan::Restart);
        assert_eq!(plan_transfer(Some(0), 100), TransferPlan::Restart);
        assert_eq!(plan_transfer(Some(200), 100), TransferPlan::Restart);
        assert_eq!(plan_transfer(None, 0), TransferPlan::Restart);
    }

    #[test]
    fn test_plan_transfer_skips_completed_destination() {
        assert_eq!(plan_transfer(Some(100), 100), TransferPlan::Complete);
        assert_eq!(plan_transfer(Some(0), 0), TransferPlan::Complete);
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
