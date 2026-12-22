pub mod terminal;
pub mod color;
pub mod grid;
pub mod cursor;
pub mod scrollback;
pub mod unicode;
pub mod backpressure;
pub mod selection;
pub mod search;
pub mod ansi_color;
pub mod vterm;
pub mod view;
pub mod zmodem;

pub use terminal::TerminalSession;
pub use color::ColorScheme;
pub use grid::{Cell, Color, Grid};
pub use cursor::{Cursor, CursorBlink, CursorShape, CursorVisibility};
pub use scrollback::ScrollbackBuffer;
pub use unicode::{char_width, string_width, truncate_to_width};
pub use backpressure::BackpressureController;
pub use selection::{Selection, SelectionMode};
pub use search::{SearchEngine, SearchMatch, SearchOptions};
pub use ansi_color::{AnsiColor, Color256, ColorConverter, ColorValue, TrueColor};
pub use vterm::{
    ChannelListener, CursorInfo, CursorShapeKind, Palette, RenderSnapshot, SnapshotCell,
    TerminalCore,
};
pub use view::{install_key_bindings, InputWriter, TerminalView, TerminalViewConfig};
pub use zmodem::{ZmodemEvent, ZmodemMonitor, scan_for_zmodem};