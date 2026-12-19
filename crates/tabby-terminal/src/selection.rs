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

        let mut result = String::new();

        match self.mode {
            SelectionMode::Line => {
                // Select entire lines
                let start = self.start_y.min(grid_lines.len().saturating_sub(1));
                let end = self.end_y.min(grid_lines.len().saturating_sub(1));

                for y in start..=end {
                    if let Some(line) = grid_lines.get(y) {
                        result.push_str(line);
                        result.push('\n');
                    }
                }
            }
            _ => {
                // Normal or word selection
                if self.start_y == self.end_y {
                    // Single line
                    if let Some(line) = grid_lines.get(self.start_y) {
                        let start = self.start_x.min(line.len());
                        let end = (self.end_x + 1).min(line.len());
                        if start < end {
                            result.push_str(&line[start..end]);
                        }
                    }
                } else {
                    // Multi-line
                    if let Some(first_line) = grid_lines.get(self.start_y) {
                        let start = self.start_x.min(first_line.len());
                        result.push_str(&first_line[start..]);
                        result.push('\n');
                    }

                    for y in (self.start_y + 1)..self.end_y {
                        if let Some(line) = grid_lines.get(y) {
                            result.push_str(line);
                            result.push('\n');
                        }
                    }

                    if let Some(last_line) = grid_lines.get(self.end_y) {
                        let end = (self.end_x + 1).min(last_line.len());
                        result.push_str(&last_line[..end]);
                    }
                }
            }
        }

        result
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
}