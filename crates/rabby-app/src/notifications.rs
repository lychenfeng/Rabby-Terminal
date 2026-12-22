use anyhow::Result;
use rabby_core::t;

/// Desktop notification helper (FR-PL08 / T-E01).
///
/// Wraps `notify-rust` to show cross-platform desktop notifications
/// for process completion, sync results, and errors.
pub struct Notifier;

impl Notifier {
    /// Show a simple notification with a title and body.
    pub fn notify(title: &str, body: &str) -> Result<()> {
        notify_rust::Notification::new()
            .summary(title)
            .body(body)
            .show()?;
        Ok(())
    }

    /// Show a notification for a completed process/command.
    #[allow(dead_code)]
    pub fn notify_process_complete(command: &str, exit_code: i32) -> Result<()> {
        let title = if exit_code == 0 {
            t!("notifications.process.completed")
        } else {
            t!("notifications.process.failed")
        };
        let body = t!(
            "notifications.process.body",
            command = command,
            exit_code = exit_code
        );
        Self::notify(title, &body)
    }

    /// Show a notification for a sync result.
    #[allow(dead_code)]
    pub fn notify_sync(success: bool, message: &str) -> Result<()> {
        let title = if success {
            t!("notifications.sync.completed")
        } else {
            t!("notifications.sync.failed")
        };
        Self::notify(title, message)
    }

    /// Show an error notification.
    #[allow(dead_code)]
    pub fn notify_error(message: &str) -> Result<()> {
        Self::notify(t!("notifications.error"), message)
    }

    /// Show an informational notification.
    pub fn notify_info(title: &str, message: &str) -> Result<()> {
        Self::notify(title, message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_notifier_constructs() {
        // Notifier is a unit struct; just verify it can be constructed.
        let _notifier = Notifier;
    }

    #[test]
    fn test_notify_does_not_panic() {
        // On a headless CI this may fail to connect to a notification server,
        // but should not panic. We ignore the result.
        let _ = Notifier::notify("Test", "This is a test notification");
    }
}
