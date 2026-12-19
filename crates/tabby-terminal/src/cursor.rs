use serde::{Deserialize, Serialize};

/// Cursor shape
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CursorShape {
    /// Block cursor (default)
    Block,
    /// Underline cursor
    Underline,
    /// Bar/beam cursor
    Bar,
}

impl Default for CursorShape {
    fn default() -> Self {
        Self::Block
    }
}

/// Cursor visibility
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorVisibility {
    Visible,
    Hidden,
}

impl Default for CursorVisibility {
    fn default() -> Self {
        Self::Visible
    }
}

/// Cursor blinking state
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorBlink {
    /// Cursor blinks
    Enabled,
    /// Cursor does not blink
    Disabled,
}

impl Default for CursorBlink {
    fn default() -> Self {
        Self::Enabled
    }
}

/// Cursor state
#[derive(Debug, Clone)]
pub struct Cursor {
    pub x: usize,
    pub y: usize,
    pub shape: CursorShape,
    pub visibility: CursorVisibility,
    pub blink: CursorBlink,
    pub blink_state: bool, // true = on, false = off
}

impl Default for Cursor {
    fn default() -> Self {
        Self {
            x: 0,
            y: 0,
            shape: CursorShape::default(),
            visibility: CursorVisibility::default(),
            blink: CursorBlink::default(),
            blink_state: true,
        }
    }
}

impl Cursor {
    /// Create a new cursor at the given position
    pub fn new(x: usize, y: usize) -> Self {
        Self {
            x,
            y,
            ..Default::default()
        }
    }

    /// Move cursor to position
    pub fn move_to(&mut self, x: usize, y: usize) {
        self.x = x;
        self.y = y;
    }

    /// Move cursor relative to current position
    pub fn move_relative(&mut self, dx: isize, dy: isize) {
        let new_x = self.x as isize + dx;
        let new_y = self.y as isize + dy;

        self.x = new_x.max(0) as usize;
        self.y = new_y.max(0) as usize;
    }

    /// Set cursor shape
    pub fn set_shape(&mut self, shape: CursorShape) {
        self.shape = shape;
    }

    /// Set cursor visibility
    pub fn set_visibility(&mut self, visibility: CursorVisibility) {
        self.visibility = visibility;
    }

    /// Set cursor blink mode
    pub fn set_blink(&mut self, blink: CursorBlink) {
        self.blink = blink;
    }

    /// Toggle blink state (for animation)
    pub fn toggle_blink(&mut self) {
        if self.blink == CursorBlink::Enabled {
            self.blink_state = !self.blink_state;
        }
    }

    /// Check if cursor should be drawn (considering visibility and blink state)
    pub fn should_draw(&self) -> bool {
        self.visibility == CursorVisibility::Visible
            && (self.blink == CursorBlink::Disabled || self.blink_state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cursor_creation() {
        let cursor = Cursor::new(10, 20);
        assert_eq!(cursor.x, 10);
        assert_eq!(cursor.y, 20);
        assert_eq!(cursor.shape, CursorShape::Block);
        assert_eq!(cursor.visibility, CursorVisibility::Visible);
    }

    #[test]
    fn test_cursor_move() {
        let mut cursor = Cursor::new(0, 0);
        cursor.move_to(15, 25);
        assert_eq!(cursor.x, 15);
        assert_eq!(cursor.y, 25);
    }

    #[test]
    fn test_cursor_move_relative() {
        let mut cursor = Cursor::new(10, 10);
        cursor.move_relative(5, -3);
        assert_eq!(cursor.x, 15);
        assert_eq!(cursor.y, 7);

        // Test negative movement (should not go below 0)
        cursor.move_relative(-20, -10);
        assert_eq!(cursor.x, 0);
        assert_eq!(cursor.y, 0);
    }

    #[test]
    fn test_cursor_shape() {
        let mut cursor = Cursor::default();
        assert_eq!(cursor.shape, CursorShape::Block);

        cursor.set_shape(CursorShape::Underline);
        assert_eq!(cursor.shape, CursorShape::Underline);

        cursor.set_shape(CursorShape::Bar);
        assert_eq!(cursor.shape, CursorShape::Bar);
    }

    #[test]
    fn test_cursor_visibility() {
        let mut cursor = Cursor::default();
        assert!(cursor.should_draw());

        cursor.set_visibility(CursorVisibility::Hidden);
        assert!(!cursor.should_draw());

        cursor.set_visibility(CursorVisibility::Visible);
        assert!(cursor.should_draw());
    }

    #[test]
    fn test_cursor_blink() {
        let mut cursor = Cursor::default();
        assert_eq!(cursor.blink, CursorBlink::Enabled);
        assert!(cursor.blink_state);

        cursor.toggle_blink();
        assert!(!cursor.blink_state);

        cursor.toggle_blink();
        assert!(cursor.blink_state);

        cursor.set_blink(CursorBlink::Disabled);
        cursor.toggle_blink(); // Should not change state when disabled
        assert!(cursor.blink_state);
    }
}