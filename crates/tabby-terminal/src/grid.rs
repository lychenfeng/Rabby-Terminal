use serde::{Deserialize, Serialize};

/// Terminal grid cell
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cell {
    pub char: char,
    pub fg: Color,
    pub bg: Color,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

impl Default for Cell {
    fn default() -> Self {
        Self {
            char: ' ',
            fg: Color::Default,
            bg: Color::Default,
            bold: false,
            italic: false,
            underline: false,
        }
    }
}

/// Color representation
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Color {
    Default,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

impl Default for Color {
    fn default() -> Self {
        Self::Default
    }
}

/// Terminal grid
#[derive(Debug, Clone)]
pub struct Grid {
    cells: Vec<Vec<Cell>>,
    cols: usize,
    rows: usize,
    cursor_x: usize,
    cursor_y: usize,
}

impl Grid {
    /// Create a new grid with the given dimensions
    pub fn new(cols: usize, rows: usize) -> Self {
        let cells = vec![vec![Cell::default(); cols]; rows];
        Self {
            cells,
            cols,
            rows,
            cursor_x: 0,
            cursor_y: 0,
        }
    }

    /// Get grid dimensions
    pub fn size(&self) -> (usize, usize) {
        (self.cols, self.rows)
    }

    /// Get cursor position
    pub fn cursor_position(&self) -> (usize, usize) {
        (self.cursor_x, self.cursor_y)
    }

    /// Set cursor position
    pub fn set_cursor(&mut self, x: usize, y: usize) {
        self.cursor_x = x.min(self.cols - 1);
        self.cursor_y = y.min(self.rows - 1);
    }

    /// Get cell at position
    pub fn cell(&self, x: usize, y: usize) -> Option<&Cell> {
        self.cells.get(y)?.get(x)
    }

    /// Get mutable cell at position
    pub fn cell_mut(&mut self, x: usize, y: usize) -> Option<&mut Cell> {
        self.cells.get_mut(y)?.get_mut(x)
    }

    /// Write a character at the cursor position and advance
    pub fn write_char(&mut self, ch: char) {
        if let Some(cell) = self.cell_mut(self.cursor_x, self.cursor_y) {
            cell.char = ch;
        }

        // Advance cursor
        self.cursor_x += 1;
        if self.cursor_x >= self.cols {
            self.cursor_x = 0;
            self.cursor_y += 1;
            if self.cursor_y >= self.rows {
                // Scroll up
                self.scroll_up(1);
                self.cursor_y = self.rows - 1;
            }
        }
    }

    /// Write a string at the cursor position
    pub fn write_string(&mut self, s: &str) {
        for ch in s.chars() {
            self.write_char(ch);
        }
    }

    /// Clear the entire grid
    pub fn clear(&mut self) {
        for row in &mut self.cells {
            for cell in row.iter_mut() {
                *cell = Cell::default();
            }
        }
        self.cursor_x = 0;
        self.cursor_y = 0;
    }

    /// Clear from cursor to end of line
    pub fn clear_line(&mut self) {
        if let Some(row) = self.cells.get_mut(self.cursor_y) {
            for cell in row.iter_mut().skip(self.cursor_x) {
                *cell = Cell::default();
            }
        }
    }

    /// Clear from cursor to end of screen
    pub fn clear_screen(&mut self) {
        self.clear_line();
        for y in (self.cursor_y + 1)..self.rows {
            if let Some(row) = self.cells.get_mut(y) {
                for cell in row.iter_mut() {
                    *cell = Cell::default();
                }
            }
        }
        self.cursor_x = 0;
        self.cursor_y = 0;
    }

    /// Scroll up by n lines
    pub fn scroll_up(&mut self, n: usize) {
        for _ in 0..n {
            if self.cells.len() > 1 {
                self.cells.remove(0);
                self.cells.push(vec![Cell::default(); self.cols]);
            }
        }
    }

    /// Resize the grid
    pub fn resize(&mut self, cols: usize, rows: usize) {
        // Adjust existing cells
        let mut new_cells = vec![vec![Cell::default(); cols]; rows];

        let copy_rows = self.rows.min(rows);
        let copy_cols = self.cols.min(cols);

        for y in 0..copy_rows {
            for x in 0..copy_cols {
                if let (Some(src), Some(dst)) = (
                    self.cells.get(y).and_then(|row| row.get(x)),
                    new_cells.get_mut(y).and_then(|row| row.get_mut(x)),
                ) {
                    *dst = *src;
                }
            }
        }

        self.cells = new_cells;
        self.cols = cols;
        self.rows = rows;

        // Ensure cursor is within bounds
        self.cursor_x = self.cursor_x.min(cols.saturating_sub(1));
        self.cursor_y = self.cursor_y.min(rows.saturating_sub(1));
    }

    /// Get the entire grid as a 2D slice
    pub fn as_slice(&self) -> &[Vec<Cell>] {
        &self.cells
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_grid_creation() {
        let grid = Grid::new(80, 24);
        assert_eq!(grid.size(), (80, 24));
        assert_eq!(grid.cursor_position(), (0, 0));
    }

    #[test]
    fn test_write_char() {
        let mut grid = Grid::new(80, 24);
        grid.write_char('H');
        grid.write_char('i');

        assert_eq!(grid.cell(0, 0).unwrap().char, 'H');
        assert_eq!(grid.cell(1, 0).unwrap().char, 'i');
        assert_eq!(grid.cursor_position(), (2, 0));
    }

    #[test]
    fn test_write_string() {
        let mut grid = Grid::new(80, 24);
        grid.write_string("Hello");

        assert_eq!(grid.cell(0, 0).unwrap().char, 'H');
        assert_eq!(grid.cell(1, 0).unwrap().char, 'e');
        assert_eq!(grid.cell(2, 0).unwrap().char, 'l');
        assert_eq!(grid.cell(3, 0).unwrap().char, 'l');
        assert_eq!(grid.cell(4, 0).unwrap().char, 'o');
    }

    #[test]
    fn test_cursor_wrap() {
        let mut grid = Grid::new(5, 3);
        grid.write_string("123456789");

        // After writing 9 chars in 5-col grid:
        // - First row: 12345
        // - Second row: 6789
        assert_eq!(grid.cell(0, 0).unwrap().char, '1');
        assert_eq!(grid.cell(4, 0).unwrap().char, '5');
        assert_eq!(grid.cell(0, 1).unwrap().char, '6');
        assert_eq!(grid.cell(3, 1).unwrap().char, '9');
    }

    #[test]
    fn test_clear() {
        let mut grid = Grid::new(10, 5);
        grid.write_string("test");
        grid.clear();

        assert_eq!(grid.cell(0, 0).unwrap().char, ' ');
        assert_eq!(grid.cursor_position(), (0, 0));
    }

    #[test]
    fn test_resize() {
        let mut grid = Grid::new(10, 5);
        grid.write_string("test");
        grid.resize(20, 10);

        assert_eq!(grid.size(), (20, 10));
        // Original content should be preserved
        assert_eq!(grid.cell(0, 0).unwrap().char, 't');
    }

    #[test]
    fn test_scroll() {
        let mut grid = Grid::new(5, 3);
        // Write content to each row
        grid.set_cursor(0, 0);
        grid.write_string("abc");
        grid.set_cursor(0, 1);
        grid.write_string("def");
        grid.set_cursor(0, 2);
        grid.write_string("ghi");

        // Verify initial state
        assert_eq!(grid.cell(0, 0).unwrap().char, 'a');
        assert_eq!(grid.cell(0, 1).unwrap().char, 'd');
        assert_eq!(grid.cell(0, 2).unwrap().char, 'g');

        // Scroll up by 1 line
        grid.scroll_up(1);

        // After scroll: row 0 should have "def", row 1 should have "ghi", row 2 should be empty
        assert_eq!(grid.cell(0, 0).unwrap().char, 'd');
        assert_eq!(grid.cell(0, 1).unwrap().char, 'g');
        assert_eq!(grid.cell(0, 2).unwrap().char, ' ');
    }
}