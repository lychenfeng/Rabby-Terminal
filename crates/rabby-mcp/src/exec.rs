//! Local command execution with exact stdout/stderr/exit code capture.
//!
//! Each call spawns an independent shell subprocess (no PTY), so output is not
//! mixed with terminal escape sequences and the exit status is exact.

use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt};

/// Maximum bytes captured per stream (stdout / stderr).
pub const MAX_OUTPUT_BYTES: usize = 1024 * 1024;

/// Result of executing a command through the MCP server.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
    /// Signal name when the process was terminated by a signal (Unix).
    pub signal: Option<String>,
    pub timed_out: bool,
    pub truncated: bool,
}

/// Execute `command` via the platform shell (`sh -c` / `cmd /C`) and capture
/// stdout, stderr and the exit code.
pub async fn exec_local(
    command: &str,
    cwd: Option<&str>,
    timeout: Duration,
) -> Result<CommandOutput, String> {
    let mut cmd = shell_command(command);
    if let Some(dir) = cwd.filter(|dir| !dir.trim().is_empty()) {
        let path = std::path::Path::new(dir);
        if !path.is_dir() {
            return Err(format!("working directory does not exist: {dir}"));
        }
        cmd.current_dir(path);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    cmd.process_group(0);

    let mut child = cmd
        .spawn()
        .map_err(|error| format!("failed to spawn command: {error}"))?;
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let stdout_buf = Arc::new(Mutex::new(CappedBuffer::default()));
    let stderr_buf = Arc::new(Mutex::new(CappedBuffer::default()));
    let stdout_reader = spawn_reader(stdout_pipe, stdout_buf.clone());
    let stderr_reader = spawn_reader(stderr_pipe, stderr_buf.clone());

    let wait_result = tokio::time::timeout(timeout, child.wait()).await;
    let timed_out = wait_result.is_err();
    let status = match wait_result {
        Ok(Ok(status)) => Some(status),
        Ok(Err(error)) => {
            return Err(format!("failed to wait for command: {error}"));
        }
        Err(_) => {
            kill_process_tree(&mut child).await;
            None
        }
    };

    if let Some(handle) = stdout_reader {
        let _ = tokio::time::timeout(Duration::from_secs(2), handle).await;
    }
    if let Some(handle) = stderr_reader {
        let _ = tokio::time::timeout(Duration::from_secs(2), handle).await;
    }

    let (stdout, stdout_truncated) = take_buffer(&stdout_buf);
    let (stderr, stderr_truncated) = take_buffer(&stderr_buf);

    let exit_code = status.as_ref().and_then(|status| status.code());
    let signal = signal_name(status.as_ref());

    Ok(CommandOutput {
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
        exit_code,
        signal,
        timed_out,
        truncated: stdout_truncated || stderr_truncated,
    })
}

#[cfg(not(target_os = "windows"))]
fn shell_command(command: &str) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new("sh");
    cmd.arg("-c").arg(command);
    cmd
}

#[cfg(target_os = "windows")]
fn shell_command(command: &str) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new("cmd.exe");
    cmd.arg("/C").arg(command);
    cmd
}

async fn kill_process_tree(child: &mut tokio::process::Child) {
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        // Negative pid signals the whole process group started by the shell.
        unsafe {
            libc::kill(-(pid as i32), libc::SIGKILL);
        }
    }
    let _ = child.start_kill();
    let _ = child.wait().await;
}

#[cfg(unix)]
fn signal_name(status: Option<&std::process::ExitStatus>) -> Option<String> {
    use std::os::unix::process::ExitStatusExt;
    status
        .and_then(|status| status.signal())
        .map(|signal| match signal {
            1 => "SIGHUP".to_string(),
            2 => "SIGINT".to_string(),
            3 => "SIGQUIT".to_string(),
            6 => "SIGABRT".to_string(),
            9 => "SIGKILL".to_string(),
            11 => "SIGSEGV".to_string(),
            13 => "SIGPIPE".to_string(),
            15 => "SIGTERM".to_string(),
            other => format!("SIG{other}"),
        })
}

#[cfg(not(unix))]
fn signal_name(_status: Option<&std::process::ExitStatus>) -> Option<String> {
    None
}

#[derive(Default)]
struct CappedBuffer {
    bytes: Vec<u8>,
    truncated: bool,
}

impl CappedBuffer {
    fn extend(&mut self, chunk: &[u8]) {
        let remaining = MAX_OUTPUT_BYTES.saturating_sub(self.bytes.len());
        if chunk.len() > remaining {
            self.bytes.extend_from_slice(&chunk[..remaining]);
            self.truncated = true;
        } else {
            self.bytes.extend_from_slice(chunk);
        }
    }
}

fn take_buffer(buffer: &Arc<Mutex<CappedBuffer>>) -> (Vec<u8>, bool) {
    let mut guard = buffer
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let taken = std::mem::take(&mut *guard);
    (taken.bytes, taken.truncated)
}

fn spawn_reader<R>(
    pipe: Option<R>,
    buffer: Arc<Mutex<CappedBuffer>>,
) -> Option<tokio::task::JoinHandle<()>>
where
    R: AsyncRead + Unpin + Send + 'static,
{
    let mut reader = pipe?;
    Some(tokio::spawn(async move {
        let mut chunk = [0u8; 8192];
        loop {
            match reader.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let mut guard = buffer
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    guard.extend(&chunk[..n]);
                }
            }
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    #[tokio::test]
    async fn captures_stdout_and_exit_code() {
        let output = exec_local("printf 'hello'", None, Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(output.stdout, "hello");
        assert_eq!(output.stderr, "");
        assert_eq!(output.exit_code, Some(0));
        assert!(!output.timed_out);
        assert!(!output.truncated);
    }

    #[tokio::test]
    async fn captures_stderr_and_non_zero_exit_code() {
        let output = exec_local("printf 'oops' 1>&2; exit 3", None, Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(output.stdout, "");
        assert_eq!(output.stderr, "oops");
        assert_eq!(output.exit_code, Some(3));
    }

    #[tokio::test]
    async fn separates_stdout_and_stderr_interleaved() {
        let output = exec_local(
            "printf 'out1'; printf 'err1' 1>&2; printf 'out2'",
            None,
            Duration::from_secs(5),
        )
        .await
        .unwrap();
        assert_eq!(output.stdout, "out1out2");
        assert_eq!(output.stderr, "err1");
    }

    #[tokio::test]
    async fn reports_missing_cwd() {
        let error = exec_local(
            "true",
            Some("/definitely/not/a/dir"),
            Duration::from_secs(1),
        )
        .await
        .unwrap_err();
        assert!(error.contains("working directory does not exist"));
    }

    #[tokio::test]
    async fn times_out_and_kills_process() {
        let output = exec_local("sleep 30", None, Duration::from_millis(150))
            .await
            .unwrap();
        assert!(output.timed_out);
        assert_eq!(output.exit_code, None);
    }

    #[test]
    fn runtime_helper_is_usable() {
        let rt = runtime();
        let output = rt.block_on(exec_local("echo hi", None, Duration::from_secs(5)));
        assert_eq!(output.unwrap().stdout, "hi\n");
    }
}
