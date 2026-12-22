use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

/// Terminal dimensions
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct TerminalSize {
    pub cols: usize,
    pub rows: usize,
}

impl Default for TerminalSize {
    fn default() -> Self {
        Self { cols: 80, rows: 24 }
    }
}

/// Terminal session state
/// Note: This is a simplified implementation for now.
/// Full VT100/xterm emulation will be added when alacritty_terminal dependency issues are resolved.
#[derive(Debug)]
pub struct TerminalSession {
    inner: Arc<Mutex<TerminalState>>,
}

#[derive(Debug)]
struct TerminalState {
    size: TerminalSize,
    // Placeholder for terminal grid state
    // Will be replaced with alacritty_terminal::Term when dependency is resolved
}

impl TerminalSession {
    /// Create a new terminal session with the given size
    pub fn new(size: TerminalSize) -> Self {
        Self {
            inner: Arc::new(Mutex::new(TerminalState { size })),
        }
    }

    /// Process input bytes from PTY
    /// Note: Simplified implementation - will process VT sequences when alacritty_terminal is available
    pub fn process_input(&self, _bytes: &[u8]) -> anyhow::Result<()> {
        // For now, just accept the input
        // Full VT parsing will be added later
        Ok(())
    }

    /// Resize the terminal
    pub fn resize(&self, cols: usize, rows: usize) -> anyhow::Result<()> {
        let mut state = self
            .inner
            .lock()
            .map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        state.size = TerminalSize { cols, rows };
        Ok(())
    }

    /// Get current terminal size
    pub fn size(&self) -> anyhow::Result<TerminalSize> {
        let state = self
            .inner
            .lock()
            .map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        Ok(state.size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_terminal_creation() {
        let session = TerminalSession::new(TerminalSize::default());
        assert!(session.size().is_ok());

        let size = session.size().unwrap();
        assert_eq!(size.cols, 80);
        assert_eq!(size.rows, 24);
    }

    #[test]
    fn test_terminal_resize() {
        let session = TerminalSession::new(TerminalSize::default());

        // Resize
        session.resize(100, 30).unwrap();

        let size = session.size().unwrap();
        assert_eq!(size.cols, 100);
        assert_eq!(size.rows, 30);
    }

    #[test]
    fn test_terminal_input() {
        let session = TerminalSession::new(TerminalSize::default());

        // Send some text (will be processed when VT parsing is added)
        session.process_input(b"Hello, World!").unwrap();

        // Should not crash
        assert!(session.size().is_ok());
    }
}
