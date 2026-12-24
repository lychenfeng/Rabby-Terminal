use anyhow::{Context, Result};
use russh_sftp::client::SftpSession;
use russh_sftp::protocol::{FileAttributes, OpenFlags};
use std::io::SeekFrom;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

/// Outcome of a streaming transfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferOutcome {
    Completed,
    Cancelled,
}

/// Controls a running transfer: pause/resume and cancellation.
///
/// Shared between the session command loop (which toggles it) and the
/// transfer task (which polls it between chunks).
#[derive(Debug, Default)]
pub struct TransferControl {
    cancel: AtomicBool,
    paused: AtomicBool,
}

impl TransferControl {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.paused.store(false, Ordering::Relaxed);
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    pub fn pause(&self) {
        self.paused.store(true, Ordering::Relaxed);
    }

    pub fn resume(&self) {
        self.paused.store(false, Ordering::Relaxed);
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    /// Wait while paused. Returns `true` when the transfer was cancelled.
    async fn wait_if_paused(&self) -> bool {
        while self.paused.load(Ordering::Relaxed) && !self.is_cancelled() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        self.is_cancelled()
    }
}

/// Per-transfer options.
#[derive(Debug, Clone, Copy, Default)]
pub struct TransferOptions {
    /// Optional upload/download rate limit in bytes per second.
    pub rate_limit_bps: Option<u64>,
    /// Preserve the source modification time on the destination file.
    pub preserve_mtime: bool,
}

/// How a transfer should proceed given what already exists at the destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TransferPlan {
    Restart,
    Resume(u64),
}

fn plan_transfer(existing_size: Option<u64>, source_size: u64) -> TransferPlan {
    match existing_size {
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
    /// Symlink target when `is_symlink` is true.
    pub link_target: Option<String>,
}

impl SftpClient {
    /// Create an SFTP client from an SSH session's shell channel's underlying connection.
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
            let mut link_target = None;
            if is_symlink {
                if let Ok(target) = self.session.metadata(entry.path()).await {
                    is_dir = target.is_dir();
                }
                link_target = self.session.read_link(entry.path()).await.ok();
            }
            entries.push(SftpEntry {
                name: entry.file_name(),
                is_dir,
                is_symlink,
                size: metadata.size.unwrap_or(0),
                modified: metadata.mtime,
                permissions: metadata.permissions,
                link_target,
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

    /// Read at most `max_bytes` of a file, returning `(data, truncated, total_size)`.
    pub async fn read_file_limited(
        &self,
        path: &str,
        max_bytes: usize,
    ) -> Result<(Vec<u8>, bool, u64)> {
        let meta = self.metadata(path).await?;
        if meta.is_dir {
            anyhow::bail!("Path {} is a directory", path);
        }
        let size = meta.size;
        let mut file = self
            .session
            .open(path)
            .await
            .with_context(|| format!("Failed to open remote file {}", path))?;
        let cap = max_bytes.min(size.min(usize::MAX as u64) as usize);
        let mut data = Vec::with_capacity(cap);
        let mut buffer = vec![0u8; 64 * 1024];
        let mut truncated = false;
        loop {
            if data.len() >= max_bytes {
                truncated = true;
                break;
            }
            let read = file
                .read(&mut buffer)
                .await
                .with_context(|| format!("Failed to read remote file {}", path))?;
            if read == 0 {
                break;
            }
            let remaining = max_bytes - data.len();
            if read > remaining {
                data.extend_from_slice(&buffer[..remaining]);
                truncated = true;
                break;
            }
            data.extend_from_slice(&buffer[..read]);
        }
        let _ = file.close().await;
        if size > data.len() as u64 {
            truncated = true;
        }
        Ok((data, truncated, size))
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

    /// Write data to a remote file after checking that it still matches the
    /// size/modification time seen when it was opened. Writes go to a
    /// temporary file in the same directory and are renamed into place, with
    /// an in-place overwrite fallback for servers that refuse rename-over.
    pub async fn write_file_checked(
        &self,
        path: &str,
        data: &[u8],
        expected_size: u64,
        expected_modified: Option<u32>,
    ) -> Result<()> {
        let current = self.metadata(path).await.ok();
        if let Some(current) = &current {
            let changed = current.size != expected_size
                || (expected_modified.is_some() && current.modified != expected_modified);
            if changed {
                anyhow::bail!("remote file changed since it was opened; reload and edit again");
            }
        }
        let permissions = current.as_ref().and_then(|meta| meta.permissions);
        self.write_file_atomic(path, data, permissions).await
    }

    async fn write_file_atomic(
        &self,
        path: &str,
        data: &[u8],
        permissions: Option<u32>,
    ) -> Result<()> {
        let directory = match path.rsplit_once('/') {
            Some((dir, _)) if !dir.is_empty() => format!("{dir}/"),
            Some(_) => "/".to_string(),
            None => String::new(),
        };
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let temp = format!("{directory}.rabby-tmp-{}-{stamp}.tmp", std::process::id());
        let mut file = self
            .session
            .create(&temp)
            .await
            .with_context(|| format!("Failed to create temporary file {}", temp))?;
        if let Err(error) = file.write_all(data).await {
            let _ = file.close().await;
            let _ = self.remove_file(&temp).await;
            return Err(error).context("Failed to write temporary file");
        }
        if let Err(error) = file.close().await {
            let _ = self.remove_file(&temp).await;
            return Err(error).context("Failed to close temporary file");
        }
        if let Some(mode) = permissions {
            let _ = self.set_permissions(&temp, mode & 0o7777).await;
        }
        match self.session.rename(&temp, path).await {
            Ok(()) => Ok(()),
            Err(rename_error) => {
                let _ = self.remove_file(&temp).await;
                self.write_file(path, data).await.map_err(|write_error| {
                    anyhow::anyhow!(
                        "Failed to replace {path} atomically ({rename_error:#}); direct overwrite failed: {write_error:#}"
                    )
                })
            }
        }
    }

    /// Copy a remote file or directory tree to another remote path by
    /// streaming through SFTP. Directory permissions and modification times
    /// are preserved; symlinks inside directories are skipped.
    pub async fn copy_path(&self, source: &str, dest: &str) -> Result<()> {
        let meta = self
            .metadata(source)
            .await
            .with_context(|| format!("Failed to stat remote path {}", source))?;
        if meta.is_symlink {
            anyhow::bail!("Cannot copy remote symlink {}", source);
        }
        if meta.is_dir {
            self.create_dir(dest)
                .await
                .with_context(|| format!("Failed to create directory {}", dest))?;
            for entry in self.list(source).await? {
                if entry.is_symlink {
                    continue;
                }
                let child_source = join_sftp_path(source, &entry.name);
                let child_dest = join_sftp_path(dest, &entry.name);
                Box::pin(self.copy_path(&child_source, &child_dest)).await?;
            }
        } else {
            let mut reader = self
                .session
                .open(source)
                .await
                .with_context(|| format!("Failed to open remote file {}", source))?;
            let mut writer = self
                .session
                .create(dest)
                .await
                .with_context(|| format!("Failed to create remote file {}", dest))?;
            let mut buffer = vec![0u8; 64 * 1024];
            loop {
                let read = reader
                    .read(&mut buffer)
                    .await
                    .with_context(|| format!("Failed to read remote file {}", source))?;
                if read == 0 {
                    break;
                }
                writer
                    .write_all(&buffer[..read])
                    .await
                    .with_context(|| format!("Failed to write remote file {}", dest))?;
            }
            writer
                .close()
                .await
                .with_context(|| format!("Failed to close remote file {}", dest))?;
            let _ = reader.close().await;
        }
        if let Some(mode) = meta.permissions {
            let _ = self.set_permissions(dest, mode & 0o7777).await;
        }
        if let Some(mtime) = meta.modified {
            let _ = self.set_mtime(dest, mtime).await;
        }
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

    /// Recursively remove a remote directory tree. Symlinks are removed as
    /// links rather than followed, avoiding loops and out-of-tree deletion.
    pub async fn remove_dir_all(&self, path: &str) -> Result<()> {
        let entries = self.list(path).await?;
        for entry in entries {
            let child = join_remote(path, &entry.name);
            if entry.is_dir && !entry.is_symlink {
                Box::pin(self.remove_dir_all(&child)).await?;
            } else {
                self.remove_file(&child).await?;
            }
        }
        self.remove_dir(path).await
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
            modified: meta.mtime,
            permissions: meta.permissions,
        })
    }

    /// Change a path's permission bits (e.g. `0o755`), preserving the file type bits.
    pub async fn set_permissions(&self, path: &str, mode: u32) -> Result<()> {
        let existing_mode = self
            .session
            .symlink_metadata(path)
            .await
            .ok()
            .and_then(|meta| meta.permissions)
            .unwrap_or(0);
        let type_bits = existing_mode & 0o170000;
        let mut attrs = FileAttributes::empty();
        attrs.permissions = Some(type_bits | (mode & 0o7777));
        self.session
            .set_metadata(path, attrs)
            .await
            .with_context(|| format!("Failed to change permissions of {}", path))
    }

    /// Set a remote file's modification time (seconds since the Unix epoch).
    pub async fn set_mtime(&self, path: &str, mtime: u32) -> Result<()> {
        let mut attrs = FileAttributes::empty();
        attrs.atime = Some(mtime);
        attrs.mtime = Some(mtime);
        self.session
            .set_metadata(path, attrs)
            .await
            .with_context(|| format!("Failed to set modification time of {}", path))
    }

    /// Free and total space of the filesystem containing `path`, when the
    /// server supports the `statvfs@openssh.com` extension.
    pub async fn free_space(&self, path: &str) -> Option<(u64, u64)> {
        let info = self.session.fs_info(path).await.ok().flatten()?;
        let unit = if info.fragment_size > 0 {
            info.fragment_size
        } else {
            info.block_size
        };
        if unit == 0 {
            return None;
        }
        Some((info.blocks_avail * unit, info.blocks * unit))
    }

    /// Read a symlink's target.
    pub async fn read_link(&self, path: &str) -> Result<String> {
        self.session
            .read_link(path)
            .await
            .with_context(|| format!("Failed to read link {}", path))
    }

    /// Upload a local file to the remote path, streaming the contents.
    pub async fn upload(&self, local_path: &str, remote_path: &str) -> Result<()> {
        let control = TransferControl::new();
        let outcome = self
            .upload_with_progress(
                local_path,
                remote_path,
                &control,
                &TransferOptions::default(),
                &mut |_| {},
            )
            .await?;
        if outcome == TransferOutcome::Cancelled {
            anyhow::bail!("Upload cancelled");
        }
        Ok(())
    }

    /// Upload a local file with progress reporting, pause/resume, rate
    /// limiting and cancellation support.
    pub async fn upload_with_progress(
        &self,
        local_path: &str,
        remote_path: &str,
        control: &TransferControl,
        options: &TransferOptions,
        on_progress: &mut (dyn FnMut(u64) + Send),
    ) -> Result<TransferOutcome> {
        let mut local = tokio::fs::File::open(local_path)
            .await
            .with_context(|| format!("Failed to open local file {}", local_path))?;
        let local_meta = local
            .metadata()
            .await
            .with_context(|| format!("Failed to stat local file {}", local_path))?;
        let source_size = local_meta.len();
        let modified = local_meta.modified().ok();
        let existing_size = match self.metadata(remote_path).await {
            Ok(meta) if meta.is_dir => {
                anyhow::bail!("Remote path {} is a directory", remote_path);
            }
            Ok(meta) => Some(meta.size),
            Err(_) => None,
        };
        let offset = match plan_transfer(existing_size, source_size) {
            TransferPlan::Resume(offset) => offset,
            TransferPlan::Restart => 0,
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
        let started = Instant::now();
        if offset > 0 {
            on_progress(transferred);
        }
        loop {
            if control.wait_if_paused().await {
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
            throttle(options.rate_limit_bps, started, transferred).await;
        }
        remote
            .close()
            .await
            .with_context(|| format!("Failed to close remote file {}", remote_path))?;
        if transferred != source_size {
            anyhow::bail!(
                "Upload size mismatch for {}: expected {} bytes, transferred {}",
                remote_path,
                source_size,
                transferred
            );
        }
        if let Some(mode) = local_file_mode(&local_meta) {
            let _ = self.set_permissions(remote_path, mode).await;
        }
        if options.preserve_mtime {
            if let Some(modified) = modified.and_then(system_time_secs) {
                let _ = self.set_mtime(remote_path, modified).await;
            }
        }
        Ok(TransferOutcome::Completed)
    }

    /// Download a remote file to a local path, streaming the contents.
    pub async fn download(&self, remote_path: &str, local_path: &str) -> Result<()> {
        let control = TransferControl::new();
        let outcome = self
            .download_with_progress(
                remote_path,
                local_path,
                &control,
                &TransferOptions::default(),
                &mut |_| {},
            )
            .await?;
        if outcome == TransferOutcome::Cancelled {
            anyhow::bail!("Download cancelled");
        }
        Ok(())
    }

    /// Download a remote file with progress reporting, pause/resume, rate
    /// limiting and cancellation support.
    pub async fn download_with_progress(
        &self,
        remote_path: &str,
        local_path: &str,
        control: &TransferControl,
        options: &TransferOptions,
        on_progress: &mut (dyn FnMut(u64) + Send),
    ) -> Result<TransferOutcome> {
        let meta = self
            .metadata(remote_path)
            .await
            .with_context(|| format!("Failed to stat remote file {}", remote_path))?;
        let source_size = meta.size;
        let existing_size = tokio::fs::metadata(local_path)
            .await
            .ok()
            .filter(|meta| meta.is_file())
            .map(|meta| meta.len());
        let offset = match plan_transfer(existing_size, source_size) {
            TransferPlan::Resume(offset) => offset,
            TransferPlan::Restart => 0,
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
        let started = Instant::now();
        if offset > 0 {
            on_progress(transferred);
        }
        loop {
            if control.wait_if_paused().await {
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
            throttle(options.rate_limit_bps, started, transferred).await;
        }
        local
            .flush()
            .await
            .with_context(|| format!("Failed to flush local file {}", local_path))?;
        remote
            .close()
            .await
            .with_context(|| format!("Failed to close remote file {}", remote_path))?;
        if transferred != source_size {
            anyhow::bail!(
                "Download size mismatch for {}: expected {} bytes, transferred {}",
                remote_path,
                source_size,
                transferred
            );
        }
        let local_permissions = meta.permissions.map(|mode| mode & 0o7777);
        let mtime = if options.preserve_mtime {
            meta.modified
        } else {
            None
        };
        if local_permissions.is_some() || mtime.is_some() {
            let path = local_path.to_string();
            let _ = tokio::task::spawn_blocking(move || {
                #[cfg(unix)]
                if let Some(mode) = local_permissions {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode));
                }
                if let Some(mtime) = mtime {
                    let time = UNIX_EPOCH + Duration::from_secs(mtime as u64);
                    if let Ok(file) = std::fs::OpenOptions::new().write(true).open(&path) {
                        let _ = file.set_modified(time);
                    }
                }
                #[cfg(not(unix))]
                let _ = &path;
            })
            .await;
        }
        Ok(TransferOutcome::Completed)
    }

    /// Close the SFTP session.
    pub async fn close(&self) -> Result<()> {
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
    pub modified: Option<u32>,
    pub permissions: Option<u32>,
}

fn join_remote(base: &str, name: &str) -> String {
    if base == "/" {
        format!("/{name}")
    } else if base.ends_with('/') {
        format!("{base}{name}")
    } else {
        format!("{base}/{name}")
    }
}

fn system_time_secs(time: SystemTime) -> Option<u32> {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_secs().min(u32::MAX as u64) as u32)
}

async fn throttle(rate_limit_bps: Option<u64>, started: Instant, transferred: u64) {
    let Some(limit) = rate_limit_bps.filter(|limit| *limit > 0) else {
        return;
    };
    let expected = Duration::from_secs_f64(transferred as f64 / limit as f64);
    let elapsed = started.elapsed();
    if expected > elapsed {
        tokio::time::sleep(expected - elapsed).await;
    }
}

fn local_file_mode(meta: &std::fs::Metadata) -> Option<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        Some(meta.permissions().mode() & 0o7777)
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        None
    }
}

fn join_sftp_path(base: &str, name: &str) -> String {
    if base == "/" {
        format!("/{name}")
    } else if base.ends_with('/') {
        format!("{base}{name}")
    } else {
        format!("{base}/{name}")
    }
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
            link_target: None,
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
    fn test_plan_transfer_restarts_when_destination_is_missing_or_not_smaller() {
        assert_eq!(plan_transfer(None, 100), TransferPlan::Restart);
        assert_eq!(plan_transfer(Some(0), 100), TransferPlan::Restart);
        assert_eq!(plan_transfer(Some(200), 100), TransferPlan::Restart);
        assert_eq!(plan_transfer(Some(100), 100), TransferPlan::Restart);

        assert_eq!(plan_transfer(Some(0), 0), TransferPlan::Restart);
        assert_eq!(plan_transfer(None, 0), TransferPlan::Restart);
    }

    #[test]
    fn test_sftp_metadata_creation() {
        let meta = SftpMetadata {
            is_dir: true,
            is_symlink: false,
            size: 0,
            modified: None,
            permissions: Some(0o040755),
        };
        assert!(meta.is_dir);
        assert_eq!(meta.size, 0);
    }

    #[test]
    fn test_transfer_control_pause_resume_cancel() {
        let control = TransferControl::new();
        assert!(!control.is_paused());
        assert!(!control.is_cancelled());
        control.pause();
        assert!(control.is_paused());
        control.resume();
        assert!(!control.is_paused());
        control.pause();
        control.cancel();
        assert!(control.is_cancelled());
        assert!(!control.is_paused());
    }
}
