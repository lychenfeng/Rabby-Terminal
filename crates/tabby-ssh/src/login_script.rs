use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio::io::AsyncWriteExt;

/// A login script step: a command to execute after shell opens (FR-SSH10).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoginScriptStep {
    /// The command to send.
    pub command: String,
    /// Delay in milliseconds before sending this command.
    pub delay_ms: u64,
}

impl LoginScriptStep {
    pub fn new(command: &str) -> Self {
        Self {
            command: command.to_string(),
            delay_ms: 0,
        }
    }

    pub fn with_delay(mut self, delay_ms: u64) -> Self {
        self.delay_ms = delay_ms;
        self
    }
}

/// A login script: a sequence of commands to execute after connecting.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LoginScript {
    pub steps: Vec<LoginScriptStep>,
}

impl LoginScript {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a command step.
    pub fn add_command(&mut self, command: &str) -> &mut Self {
        self.steps.push(LoginScriptStep::new(command));
        self
    }

    /// Add a command step with a delay.
    pub fn add_command_with_delay(&mut self, command: &str, delay_ms: u64) -> &mut Self {
        self.steps.push(LoginScriptStep::new(command).with_delay(delay_ms));
        self
    }

    /// Get the total delay across all steps.
    pub fn total_delay(&self) -> Duration {
        Duration::from_millis(self.steps.iter().map(|s| s.delay_ms).sum())
    }

    /// Execute the login script by writing each command to the provided writer,
    /// with delays between steps.
    pub async fn execute<W>(&self, mut writer: W) -> anyhow::Result<()>
    where
        W: tokio::io::AsyncWrite + Unpin,
    {
        for step in &self.steps {
            if step.delay_ms > 0 {
                tokio::time::sleep(Duration::from_millis(step.delay_ms)).await;
            }
            writer
                .write_all(step.command.as_bytes())
                .await?;
            // Send a newline to execute the command.
            writer.write_all(b"\n").await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_login_script_empty() {
        let script = LoginScript::new();
        assert!(script.steps.is_empty());
        assert_eq!(script.total_delay(), Duration::from_millis(0));
    }

    #[test]
    fn test_login_script_add_commands() {
        let mut script = LoginScript::new();
        script.add_command("cd /workspace");
        script.add_command("source ./env.sh");
        script.add_command_with_delay("make build", 500);

        assert_eq!(script.steps.len(), 3);
        assert_eq!(script.total_delay(), Duration::from_millis(500));
    }

    #[test]
    fn test_login_script_step_builder() {
        let step = LoginScriptStep::new("ls -la").with_delay(100);
        assert_eq!(step.command, "ls -la");
        assert_eq!(step.delay_ms, 100);
    }

    #[test]
    fn test_login_script_serde() {
        let mut script = LoginScript::new();
        script.add_command("echo hello");
        let json = serde_json::to_string(&script).unwrap();
        let deserialized: LoginScript = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized.steps.len(), 1);
        assert_eq!(deserialized.steps[0].command, "echo hello");
    }

    #[tokio::test]
    async fn test_login_script_execute() {
        let mut script = LoginScript::new();
        script.add_command("cd /tmp");
        script.add_command("pwd");

        // Use a simple writer that collects bytes.
        struct TestWriter(Vec<u8>);
        impl tokio::io::AsyncWrite for TestWriter {
            fn poll_write(
                mut self: std::pin::Pin<&mut Self>,
                _cx: &mut std::task::Context<'_>,
                buf: &[u8],
            ) -> std::task::Poll<std::io::Result<usize>> {
                self.0.extend_from_slice(buf);
                std::task::Poll::Ready(Ok(buf.len()))
            }
            fn poll_flush(
                self: std::pin::Pin<&mut Self>,
                _cx: &mut std::task::Context<'_>,
            ) -> std::task::Poll<std::io::Result<()>> {
                std::task::Poll::Ready(Ok(()))
            }
            fn poll_shutdown(
                self: std::pin::Pin<&mut Self>,
                _cx: &mut std::task::Context<'_>,
            ) -> std::task::Poll<std::io::Result<()>> {
                std::task::Poll::Ready(Ok(()))
            }
        }

        let mut writer = TestWriter(Vec::new());
        script.execute(&mut writer).await.unwrap();
        let output = String::from_utf8(writer.0).unwrap();
        assert!(output.contains("cd /tmp"));
        assert!(output.contains("pwd"));
    }
}