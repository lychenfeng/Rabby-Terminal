use anyhow::{Context, Result};
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};

/// PTY session wrapper
pub struct PtySession {
    inner: Arc<Mutex<PtyState>>,
}

struct PtyState {
    #[allow(dead_code)]
    master: Box<dyn portable_pty::MasterPty + Send>,
    writer: Option<Box<dyn Write + Send>>,
    reader: Option<Box<dyn Read + Send>>,
}

impl PtySession {
    /// Spawn a new PTY session with the given shell
    pub fn spawn(shell: &str, cols: u16, rows: u16) -> Result<Self> {
        let pty_system = native_pty_system();

        let pair = pty_system
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("Failed to open PTY")?;

        let mut cmd = CommandBuilder::new(shell);
        cmd.env("TERM", "xterm-256color");

        let _child = pair
            .slave
            .spawn_command(cmd)
            .context("Failed to spawn shell command")?;

        let reader = pair
            .master
            .try_clone_reader()
            .context("Failed to clone PTY reader")?;

        let writer = pair
            .master
            .take_writer()
            .context("Failed to take PTY writer")?;

        Ok(Self {
            inner: Arc::new(Mutex::new(PtyState {
                master: pair.master,
                writer: Some(writer),
                reader: Some(reader),
            })),
        })
    }

    /// Read from PTY (blocking)
    pub fn read(&self, buffer: &mut [u8]) -> Result<usize> {
        let mut state = self
            .inner
            .lock()
            .map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;

        if let Some(ref mut reader) = state.reader {
            reader.read(buffer).context("Failed to read from PTY")
        } else {
            Err(anyhow::anyhow!("PTY reader not available"))
        }
    }

    /// Write to PTY
    pub fn write(&self, data: &[u8]) -> Result<()> {
        let mut state = self
            .inner
            .lock()
            .map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;

        if let Some(ref mut writer) = state.writer {
            writer.write_all(data).context("Failed to write to PTY")?;
            writer.flush().context("Failed to flush PTY writer")?;
            Ok(())
        } else {
            Err(anyhow::anyhow!("PTY writer not available"))
        }
    }

    /// Resize the PTY
    pub fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        let state = self
            .inner
            .lock()
            .map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;

        state
            .master
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("Failed to resize PTY")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore] // PTY tests require a real shell environment
    fn test_pty_spawn() {
        let shell = if cfg!(windows) { "cmd.exe" } else { "/bin/sh" };
        let session = PtySession::spawn(shell, 80, 24);
        assert!(session.is_ok());
    }

    #[test]
    #[ignore] // PTY tests require a real shell environment
    fn test_pty_write_read() {
        let shell = if cfg!(windows) { "cmd.exe" } else { "/bin/sh" };
        let session = PtySession::spawn(shell, 80, 24).unwrap();

        // Write a command
        session.write(b"echo hello\n").unwrap();

        // Read response
        let mut buffer = [0u8; 1024];
        let bytes_read = session.read(&mut buffer).unwrap();
        assert!(bytes_read > 0);
    }
}
