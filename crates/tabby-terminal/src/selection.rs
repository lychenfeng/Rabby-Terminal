use serde::{Deserialize, Serialize};

/// Selection mode
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SelectionMode {
    /// Normal character selection
    Normal,
    /// Word selection (double-click)
    Word,
    /// Line selection (triple-click)
    Line,
}

/// Text selection in terminal
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    pub start_x: usize,
    pub start_y: usize,
    pub end_x: usize,
    pub end_y: usize,
    pub mode: SelectionMode,
    pub active: bool,
}

impl Selection {
    /// Create a new selection
    pub fn new(start_x: usize, start_y: usize, end_x: usize, end_y: usize) -> Self {
        Self {
            start_x,
            start_y,
            end_x,
            end_y,
            mode: SelectionMode::Normal,
            active: true,
        }
    }

    /// Create a word selection
    pub fn new_word(x: usize, y: usize) -> Self {
        Self {
            start_x: x,
            start_y: y,
            end_x: x,
            end_y: y,
            mode: SelectionMode::Word,
            active: true,
        }
    }

    /// Create a line selection
    pub fn new_line(y: usize) -> Self {
        Self {
            start_x: 0,
            start_y: y,
            end_x: usize::MAX, // Will be clamped to line length
            end_y: y,
            mode: SelectionMode::Line,
            active: true,
        }
    }

    /// Update selection end point
    pub fn update_end(&mut self, x: usize, y: usize) {
        self.end_x = x;
        self.end_y = y;
    }

    /// Check if selection is active
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Clear selection
    pub fn clear(&mut self) {
        self.active = false;
    }

    /// Check if position is within selection
    pub fn contains(&self, x: usize, y: usize) -> bool {
        if !self.active {
            return false;
        }

        match self.mode {
            SelectionMode::Line => self.start_y == y && self.end_y == y,
            _ => {
                if self.start_y == self.end_y {
                    // Single line selection
                    y == self.start_y
                        && x >= self.start_x.min(self.end_x)
                        && x <= self.start_x.max(self.end_x)
                } else {
                    // Multi-line selection
                    (y == self.start_y && x >= self.start_x)
                        || (y == self.end_y && x <= self.end_x)
                        || (y > self.start_y && y < self.end_y)
                }
            }
        }
    }

    /// Get selected text from grid
    pub fn get_selected_text(&self, grid_lines: &[String]) -> String {
        if !self.active || grid_lines.is_empty() {
            return String::new();
        }

        let (start_y, start_x, end_y, end_x) = if self.end_y < self.start_y
            || (self.end_y == self.start_y && self.end_x < self.start_x)
        {
            (self.end_y, self.end_x, self.start_y, self.start_x)
        } else {
            (self.start_y, self.start_x, self.end_y, self.end_x)
        };

        let mut result = String::new();

        match self.mode {
            SelectionMode::Line => {
                let start = start_y.min(grid_lines.len() - 1);
                let end = end_y.min(grid_lines.len() - 1);

                for line in grid_lines.iter().take(end + 1).skip(start) {
                    result.push_str(line.trim_end());
                    result.push('\n');
                }
            }
            _ => {
                if start_y == end_y {
                    if let Some(line) = grid_lines.get(start_y) {
                        result.push_str(take_chars(line, start_x, Some(end_x)).trim_end());
                    }
                } else {
                    if let Some(first_line) = grid_lines.get(start_y) {
                        result.push_str(take_chars(first_line, start_x, None).trim_end());
                        result.push('\n');
                    }

                    for line in grid_lines.iter().take(end_y).skip(start_y + 1) {
                        result.push_str(line.trim_end());
                        result.push('\n');
                    }

                    if let Some(last_line) = grid_lines.get(end_y) {
                        result.push_str(take_chars(last_line, 0, Some(end_x)).trim_end());
                    }
                }
            }
        }

        result
    }
}

/// Take cells `[start, end_inclusive]` from a line by character index.
fn take_chars(line: &str, start: usize, end_inclusive: Option<usize>) -> String {
    let start = start.min(line.chars().count());
    let chars = line.chars().skip(start);
    match end_inclusive {
        Some(end) if end < start => String::new(),
        Some(end) => chars.take(end - start + 1).collect(),
        None => chars.collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_selection_creation() {
        let selection = Selection::new(0, 0, 5, 0);
        assert!(selection.is_active());
        assert_eq!(selection.mode, SelectionMode::Normal);
    }

    #[test]
    fn test_selection_contains() {
        let mut selection = Selection::new(0, 0, 5, 0);

        assert!(selection.contains(0, 0));
        assert!(selection.contains(3, 0));
        assert!(selection.contains(5, 0));
        assert!(!selection.contains(6, 0));
        assert!(!selection.contains(0, 1));
    }

    #[test]
    fn test_selection_clear() {
        let mut selection = Selection::new(0, 0, 5, 0);
        assert!(selection.is_active());

        selection.clear();
        assert!(!selection.is_active());
        assert!(!selection.contains(0, 0));
    }

    #[test]
    fn test_word_selection() {
        let selection = Selection::new_word(5, 0);
        assert_eq!(selection.mode, SelectionMode::Word);
    }

    #[test]
    fn test_line_selection() {
        let selection = Selection::new_line(3);
        assert_eq!(selection.mode, SelectionMode::Line);
        assert_eq!(selection.start_y, 3);
        assert_eq!(selection.end_y, 3);
    }

    #[test]
    fn test_get_selected_text_single_line() {
        let lines = vec![
            "Hello World".to_string(),
            "Second line".to_string(),
        ];

        let selection = Selection::new(0, 0, 4, 0);
        let text = selection.get_selected_text(&lines);
        assert_eq!(text, "Hello");
    }

    #[test]
    fn test_get_selected_text_multi_line() {
        let lines = vec![
            "Hello".to_string(),
            "World".to_string(),
            "Test".to_string(),
        ];

        let selection = Selection::new(0, 0, 4, 1);
        let text = selection.get_selected_text(&lines);
        assert_eq!(text, "Hello\nWorld");
    }

    #[test]
    fn test_get_selected_text_line_mode() {
        let lines = vec![
            "Line 1".to_string(),
            "Line 2".to_string(),
            "Line 3".to_string(),
        ];

        let selection = Selection::new_line(1);
        let text = selection.get_selected_text(&lines);
        assert_eq!(text, "Line 2\n");
    }

    #[test]
    fn test_get_selected_text_wide_chars() {
        let lines = vec!["中文字符abc".to_string()];
        let selection = Selection::new(0, 0, 4, 0);
        assert_eq!(selection.get_selected_text(&lines), "中文字符a");
    }

    #[test]
    fn test_get_selected_text_multiline_unicode() {
        let lines = vec!["第一行".to_string(), "second".to_string()];
        let selection = Selection::new(1, 0, 2, 1);
        assert_eq!(selection.get_selected_text(&lines), "一行\nsec");
    }

    #[test]
    fn test_get_selected_text_reverse_selection() {
        let lines = vec!["Hello World".to_string()];
        let selection = Selection::new(4, 0, 0, 0);
        assert_eq!(selection.get_selected_text(&lines), "Hello");
    }
}