use serde::{Deserialize, Serialize};

/// Scrollback buffer for terminal history
#[derive(Debug, Clone)]
pub struct ScrollbackBuffer {
    lines: Vec<String>,
    max_lines: usize,
    scroll_offset: usize, // 0 = bottom (current), >0 = scrolled up
}

impl ScrollbackBuffer {
    /// Create a new scrollback buffer with the given max lines
    pub fn new(max_lines: usize) -> Self {
        Self {
            lines: Vec::with_capacity(max_lines),
            max_lines,
            scroll_offset: 0,
        }
    }

    /// Add a line to the buffer
    pub fn push_line(&mut self, line: String) {
        if self.lines.len() >= self.max_lines {
            self.lines.remove(0);
        }
        self.lines.push(line);
        // Reset scroll offset when new content is added
        self.scroll_offset = 0;
    }

    /// Get a line by index (0 = oldest visible line)
    pub fn get_line(&self, index: usize) -> Option<&str> {
        let actual_index = if self.scroll_offset > 0 {
            self.lines.len().saturating_sub(1 + index + self.scroll_offset)
        } else {
            index
        };
        self.lines.get(actual_index).map(|s| s.as_str())
    }

    /// Get all visible lines
    pub fn visible_lines(&self) -> &[String] {
        if self.scroll_offset == 0 {
            &self.lines
        } else {
            let start = self.lines.len().saturating_sub(self.scroll_offset);
            &self.lines[start..]
        }
    }

    /// Scroll up by n lines
    pub fn scroll_up(&mut self, n: usize) {
        self.scroll_offset = (self.scroll_offset + n).min(self.lines.len());
    }

    /// Scroll down by n lines
    pub fn scroll_down(&mut self, n: usize) {
        self.scroll_offset = self.scroll_offset.saturating_sub(n);
    }

    /// Scroll to top
    pub fn scroll_to_top(&mut self) {
        self.scroll_offset = self.lines.len();
    }

    /// Scroll to bottom
    pub fn scroll_to_bottom(&mut self) {
        self.scroll_offset = 0;
    }

    /// Check if at bottom (current view)
    pub fn is_at_bottom(&self) -> bool {
        self.scroll_offset == 0
    }

    /// Check if at top
    pub fn is_at_top(&self) -> bool {
        self.scroll_offset >= self.lines.len()
    }

    /// Get total number of lines in buffer
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// Check if buffer is empty
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Clear the buffer
    pub fn clear(&mut self) {
        self.lines.clear();
        self.scroll_offset = 0;
    }

    /// Get current scroll offset
    pub fn scroll_offset(&self) -> usize {
        self.scroll_offset
    }
}

impl Default for ScrollbackBuffer {
    fn default() -> Self {
        Self::new(10000) // Default 10000 lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_scrollback_creation() {
        let buffer = ScrollbackBuffer::new(100);
        assert!(buffer.is_empty());
        assert_eq!(buffer.len(), 0);
    }

    #[test]
    fn test_push_line() {
        let mut buffer = ScrollbackBuffer::new(10);
        buffer.push_line("line 1".to_string());
        buffer.push_line("line 2".to_string());

        assert_eq!(buffer.len(), 2);
        assert_eq!(buffer.get_line(0), Some("line 1"));
        assert_eq!(buffer.get_line(1), Some("line 2"));
    }

    #[test]
    fn test_max_lines() {
        let mut buffer = ScrollbackBuffer::new(3);
        buffer.push_line("1".to_string());
        buffer.push_line("2".to_string());
        buffer.push_line("3".to_string());
        buffer.push_line("4".to_string());

        // Should only keep last 3 lines
        assert_eq!(buffer.len(), 3);
        assert_eq!(buffer.get_line(0), Some("2"));
        assert_eq!(buffer.get_line(1), Some("3"));
        assert_eq!(buffer.get_line(2), Some("4"));
    }

    #[test]
    fn test_scroll() {
        let mut buffer = ScrollbackBuffer::new(10);
        for i in 0..5 {
            buffer.push_line(format!("line {}", i));
        }

        assert!(buffer.is_at_bottom());

        buffer.scroll_up(2);
        assert!(!buffer.is_at_bottom());
        assert_eq!(buffer.scroll_offset(), 2);

        buffer.scroll_down(1);
        assert_eq!(buffer.scroll_offset(), 1);

        buffer.scroll_to_bottom();
        assert!(buffer.is_at_bottom());
    }

    #[test]
    fn test_clear() {
        let mut buffer = ScrollbackBuffer::new(10);
        buffer.push_line("test".to_string());
        assert!(!buffer.is_empty());

        buffer.clear();
        assert!(buffer.is_empty());
        assert_eq!(buffer.len(), 0);
    }
}