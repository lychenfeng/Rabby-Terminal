pub mod terminal;
pub mod color;
pub mod grid;
pub mod cursor;
pub mod scrollback;
pub mod unicode;
pub mod backpressure;
pub mod selection;
pub mod search;

pub use terminal::TerminalSession;
pub use color::ColorScheme;
pub use grid::{Cell, Color, Grid};
pub use cursor::{Cursor, CursorBlink, CursorShape, CursorVisibility};
pub use scrollback::ScrollbackBuffer;
pub use unicode::{char_width, string_width, truncate_to_width};
pub use backpressure::BackpressureController;
pub use selection::{Selection, SelectionMode};
pub use search::{SearchEngine, SearchMatch, SearchOptions};