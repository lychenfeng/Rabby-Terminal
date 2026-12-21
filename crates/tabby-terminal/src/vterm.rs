use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::term::{point_to_viewport, Config, Term, TermMode};
use alacritty_terminal::vte::ansi::Processor;
use alacritty_terminal::vte::ansi::{Color, NamedColor};
use crossbeam_channel::{Receiver, Sender};
use std::sync::Arc;

use crate::ansi_color::{Color256, ColorValue};
use crate::color::{ColorScheme, Rgb as SchemeRgb};
use crate::search::{SearchEngine, SearchMatch, SearchOptions};
use crate::selection::{Selection, SelectionMode};
use crate::terminal::TerminalSize;

pub use alacritty_terminal::event::Event as TermEvent;

/// Listener that forwards terminal events into a channel (no GPUI refs).
pub struct ChannelListener {
    tx: Sender<TermEvent>,
}

impl ChannelListener {
    pub fn new(tx: Sender<TermEvent>) -> Self {
        Self { tx }
    }
}

impl EventListener for ChannelListener {
    fn send_event(&self, event: Event) {
        let _ = self.tx.try_send(event);
    }
}

/// A renderable cell snapshot (char + colors + flags), decoupled from alacritty types.
#[derive(Debug, Clone, PartialEq)]
pub struct SnapshotCell {
    pub ch: char,
    pub fg: ColorValue,
    pub bg: ColorValue,
    pub flags: CellFlags,
    pub is_wide_spacer: bool,
}

/// Simplified cell flags for rendering.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CellFlags {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub inverse: bool,
    pub hidden: bool,
    pub strikeout: bool,
    pub wide_char: bool,
    pub wide_char_spacer: bool,
    pub dim: bool,
}

/// Cursor information for rendering.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CursorInfo {
    pub line: usize,
    pub column: usize,
    pub shape: CursorShapeKind,
    pub visible: bool,
    pub blinking: bool,
}

/// Cursor shape kinds (mirrors vte::ansi::CursorShape).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CursorShapeKind {
    #[default]
    Block,
    Underline,
    Beam,
    HollowBlock,
    Hidden,
}

/// A full render snapshot of the visible terminal grid.
#[derive(Debug, Clone)]
pub struct RenderSnapshot {
    pub rows: Vec<Vec<SnapshotCell>>,
    pub cursor: CursorInfo,
    pub colors: Palette,
    pub display_offset: usize,
    pub title: Option<String>,
}

/// Resolved color palette (16 ANSI + fg/bg/cursor).
#[derive(Debug, Clone)]
pub struct Palette {
    pub foreground: SchemeRgb,
    pub background: SchemeRgb,
    pub cursor: SchemeRgb,
    pub ansi: [SchemeRgb; 16],
}

impl Default for Palette {
    fn default() -> Self {
        let scheme = ColorScheme::default();
        Self {
            foreground: scheme.foreground,
            background: scheme.background,
            cursor: scheme.cursor,
            ansi: scheme.colors,
        }
    }
}

impl Palette {
    pub fn from_scheme(scheme: &ColorScheme) -> Self {
        Self {
            foreground: scheme.foreground,
            background: scheme.background,
            cursor: scheme.cursor,
            ansi: scheme.colors,
        }
    }

    pub fn from_colors(colors: &Colors, scheme: &ColorScheme) -> Self {
        let mut ansi = scheme.colors;
        for (i, slot) in ansi.iter_mut().enumerate() {
            if let Some(rgb) = colors[i] {
                *slot = SchemeRgb::new(rgb.r, rgb.g, rgb.b);
            }
        }
        let fg = colors[NamedColor::Foreground as usize]
            .map(|rgb| SchemeRgb::new(rgb.r, rgb.g, rgb.b))
            .unwrap_or(scheme.foreground);
        let bg = colors[NamedColor::Background as usize]
            .map(|rgb| SchemeRgb::new(rgb.r, rgb.g, rgb.b))
            .unwrap_or(scheme.background);
        let cursor = colors[NamedColor::Cursor as usize]
            .map(|rgb| SchemeRgb::new(rgb.r, rgb.g, rgb.b))
            .unwrap_or(scheme.cursor);
        Self {
            foreground: fg,
            background: bg,
            cursor,
            ansi,
        }
    }
}

/// Headless terminal core backed by `alacritty_terminal`. No GPUI dependency.
pub struct TerminalCore {
    term: Arc<FairMutex<Term<ChannelListener>>>,
    parser: Processor,
    event_rx: Receiver<TermEvent>,
    size: TerminalSize,
    scheme: ColorScheme,
    palette: Palette,
    selection: Option<Selection>,
    search: SearchEngine,
    title: Option<String>,
}

impl TerminalCore {
    pub fn new(size: TerminalSize, scheme: &ColorScheme) -> Self {
        Self::with_history(size, scheme, 10_000)
    }

    pub fn with_history(size: TerminalSize, scheme: &ColorScheme, history: usize) -> Self {
        let (event_tx, event_rx) = crossbeam_channel::unbounded();
        let listener = ChannelListener::new(event_tx);
        let config = Config {
            scrolling_history: history,
            ..Default::default()
        };
        let dimensions = CoreDimensions {
            cols: size.cols,
            rows: size.rows,
        };
        let term = Term::new(config, &dimensions, listener);
        Self {
            term: Arc::new(FairMutex::new(term)),
            parser: Processor::new(),
            event_rx,
            size,
            scheme: scheme.clone(),
            palette: Palette::from_scheme(scheme),
            selection: None,
            search: SearchEngine::new(),
            title: None,
        }
    }

    /// Switch the color scheme used for default and ANSI colors.
    pub fn set_color_scheme(&mut self, scheme: ColorScheme) {
        self.palette = Palette::from_scheme(&scheme);
        self.scheme = scheme;
    }

    /// Change the scrollback history capacity at runtime.
    pub fn set_scrollback(&mut self, history: usize) {
        let mut term = self.term.lock_unfair();
        term.set_options(Config {
            scrolling_history: history,
            ..Config::default()
        });
    }

    /// Feed raw bytes from the PTY/SSH stream into the terminal.
    pub fn input(&mut self, bytes: &[u8]) {
        let mut term = self.term.lock_unfair();
        self.parser.advance(&mut *term, bytes);
    }

    /// Resize the terminal grid.
    pub fn resize(&mut self, cols: usize, rows: usize) {
        if cols == 0 || rows == 0 {
            return;
        }
        self.size = TerminalSize { cols, rows };
        let dimensions = CoreDimensions { cols, rows };
        let mut term = self.term.lock_unfair();
        term.resize(dimensions);
    }

    /// Scroll the display (scrollback navigation).
    pub fn scroll(&mut self, scroll: Scroll) {
        let mut term = self.term.lock_unfair();
        term.scroll_display(scroll);
    }

    pub fn scroll_delta(&mut self, delta: i32) {
        self.scroll(Scroll::Delta(delta));
    }

    pub fn page_up(&mut self) {
        self.scroll(Scroll::PageUp);
    }

    pub fn page_down(&mut self) {
        self.scroll(Scroll::PageDown);
    }

    pub fn scroll_to_top(&mut self) {
        self.scroll(Scroll::Top);
    }

    pub fn scroll_to_bottom(&mut self) {
        self.scroll(Scroll::Bottom);
    }

    pub fn display_offset(&self) -> usize {
        self.term.lock_unfair().grid().display_offset()
    }

    pub fn history_size(&self) -> usize {
        use alacritty_terminal::grid::Dimensions;
        self.term.lock_unfair().grid().history_size()
    }

    /// Shared handle to the underlying alacritty grid, used by the view's
    /// scrollbar adapter to read and update the scrollback position.
    pub(crate) fn shared_term(&self) -> Arc<FairMutex<Term<ChannelListener>>> {
        self.term.clone()
    }

    /// Drain pending terminal events (title changes, clipboard, exit, etc.).
    pub fn drain_events(&mut self) -> Vec<TermEvent> {
        let mut events = Vec::new();
        while let Ok(event) = self.event_rx.try_recv() {
            if let TermEvent::Title(title) = &event {
                self.title = Some(title.clone());
            }
            events.push(event);
        }
        events
    }

    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// Take a full render snapshot of the visible grid.
    pub fn snapshot(&self) -> RenderSnapshot {
        let term = self.term.lock_unfair();
        let grid = term.grid();
        let offset = grid.display_offset();

        let mut rows = Vec::with_capacity(self.size.rows);
        for _ in 0..self.size.rows {
            rows.push(Vec::with_capacity(self.size.cols));
        }

        for indexed in grid.display_iter() {
            // Grid lines are relative to the screen origin: when the view is
            // scrolled back into history they become negative. Map them to
            // viewport-relative rows using the current display offset.
            let Some(viewport) = point_to_viewport(offset, indexed.point) else {
                continue;
            };
            if viewport.line < self.size.rows && viewport.column.0 < self.size.cols {
                rows[viewport.line].push(self.snapshot_cell(indexed.cell, &term));
            }
        }

        // Fill any missing cells (shouldn't happen, but be safe).
        for row in rows.iter_mut() {
            while row.len() < self.size.cols {
                row.push(SnapshotCell::default());
            }
        }

        let cursor_point = term.grid().cursor.point;
        let cursor_style = term.cursor_style();
        let cursor_viewport_line = point_to_viewport(offset, cursor_point)
            .map(|viewport| viewport.line)
            .filter(|line| *line < self.size.rows);
        let cursor = CursorInfo {
            line: cursor_viewport_line.unwrap_or(0),
            column: cursor_point.column.0 as usize,
            shape: match cursor_style.shape {
                alacritty_terminal::vte::ansi::CursorShape::Block => CursorShapeKind::Block,
                alacritty_terminal::vte::ansi::CursorShape::Underline => CursorShapeKind::Underline,
                alacritty_terminal::vte::ansi::CursorShape::Beam => CursorShapeKind::Beam,
                alacritty_terminal::vte::ansi::CursorShape::HollowBlock => {
                    CursorShapeKind::HollowBlock
                }
                alacritty_terminal::vte::ansi::CursorShape::Hidden => CursorShapeKind::Hidden,
            },
            visible: cursor_viewport_line.is_some()
                && cursor_style.shape != alacritty_terminal::vte::ansi::CursorShape::Hidden,
            blinking: cursor_style.blinking,
        };

        let palette = Palette::from_colors(term.colors(), &self.scheme);

        RenderSnapshot {
            rows,
            cursor,
            colors: palette,
            display_offset: offset,
            title: self.title.clone(),
        }
    }

    fn snapshot_cell(&self, cell: &Cell, term: &Term<ChannelListener>) -> SnapshotCell {
        let flags = cell.flags;
        SnapshotCell {
            ch: cell.c,
            fg: self.resolve_color(cell.fg, term),
            bg: self.resolve_color(cell.bg, term),
            is_wide_spacer: flags.contains(Flags::WIDE_CHAR_SPACER),
            flags: CellFlags {
                bold: flags.contains(Flags::BOLD) || flags.contains(Flags::DIM_BOLD),
                italic: flags.contains(Flags::ITALIC) || flags.contains(Flags::BOLD_ITALIC),
                underline: flags.intersects(Flags::ALL_UNDERLINES),
                inverse: flags.contains(Flags::INVERSE),
                hidden: flags.contains(Flags::HIDDEN),
                strikeout: flags.contains(Flags::STRIKEOUT),
                wide_char: flags.contains(Flags::WIDE_CHAR),
                wide_char_spacer: flags.contains(Flags::WIDE_CHAR_SPACER),
                dim: flags.contains(Flags::DIM) || flags.contains(Flags::DIM_BOLD),
            },
        }
    }

    fn resolve_color(&self, color: Color, term: &Term<ChannelListener>) -> ColorValue {
        match color {
            Color::Named(NamedColor::Foreground)
            | Color::Named(NamedColor::Background)
            | Color::Named(NamedColor::Cursor) => ColorValue::Default,
            Color::Named(named) => {
                let index = named as usize;
                if let Some(rgb) = term.colors()[index] {
                    ColorValue::Rgb(rgb.r, rgb.g, rgb.b)
                } else if index < 16 {
                    let rgb = self.scheme.colors[index];
                    ColorValue::Rgb(rgb.r, rgb.g, rgb.b)
                } else {
                    ColorValue::Default
                }
            }
            Color::Spec(rgb) => ColorValue::Rgb(rgb.r, rgb.g, rgb.b),
            Color::Indexed(index) => {
                let (r, g, b) = if (index as usize) < 16 {
                    let rgb = self.scheme.colors[index as usize];
                    (rgb.r, rgb.g, rgb.b)
                } else {
                    Color256::to_rgb(index)
                };
                ColorValue::Rgb(r, g, b)
            }
        }
    }

    /// Get the visible text lines (for search/selection).
    pub fn visible_lines(&self) -> Vec<String> {
        let term = self.term.lock_unfair();
        let grid = term.grid();
        let mut lines = Vec::new();
        let mut current = String::new();
        let mut current_line: Option<i32> = None;

        for indexed in grid.display_iter() {
            let point = indexed.point;
            let line = point.line.0;
            if current_line != Some(line) {
                if let Some(_) = current_line {
                    lines.push(std::mem::take(&mut current));
                }
                current_line = Some(line);
            }
            current.push(indexed.cell.c);
        }
        if !current.is_empty() {
            lines.push(current);
        }
        lines
    }

    /// Read the terminal grid as plain text lines.
    ///
    /// When `include_scrollback` is false only the visible screen lines are
    /// returned (accounting for the current display offset); when true the
    /// whole scrollback history plus screen is returned. Trailing spaces on
    /// each line and trailing blank lines are trimmed. `max_lines` keeps only
    /// the last N lines.
    pub fn text_lines(&self, include_scrollback: bool, max_lines: Option<usize>) -> Vec<String> {
        use alacritty_terminal::index::Line;
        let term = self.term.lock_unfair();
        let grid = term.grid();
        let offset = grid.display_offset() as i32;
        let (start_line, end_line) = if include_scrollback {
            (grid.topmost_line(), grid.bottommost_line())
        } else {
            (Line(-offset), Line(grid.screen_lines() as i32 - 1 - offset))
        };
        let mut lines = Vec::new();
        let mut line = start_line;
        while line <= end_line {
            let row = &grid[line];
            let text: String = row.into_iter().map(|cell| cell.c).collect();
            lines.push(text.trim_end().to_string());
            line = Line(line.0 + 1);
        }
        while lines.last().is_some_and(|line| line.is_empty()) {
            lines.pop();
        }
        if let Some(max_lines) = max_lines {
            if lines.len() > max_lines {
                lines.drain(0..lines.len() - max_lines);
            }
        }
        lines
    }

    /// Set the active selection.
    pub fn set_selection(&mut self, selection: Option<Selection>) {
        self.selection = selection;
    }

    pub fn selection(&self) -> Option<&Selection> {
        self.selection.as_ref()
    }

    pub fn clear_selection(&mut self) {
        self.selection = None;
    }

    /// Select the word under a visible grid position (double-click selection).
    pub fn word_selection_at(&self, col: usize, row: usize) -> Option<Selection> {
        let term = self.term.lock_unfair();
        let grid = term.grid();
        let cols = self.size.cols;
        if cols == 0 || row >= self.size.rows {
            return None;
        }

        let mut cells: Vec<Option<char>> = vec![None; cols];
        let offset = grid.display_offset();
        for indexed in grid.display_iter() {
            let Some(viewport) = point_to_viewport(offset, indexed.point) else {
                continue;
            };
            if viewport.line != row {
                continue;
            }
            let column = viewport.column.0;
            if column >= cols {
                continue;
            }
            if indexed.cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            cells[column] = Some(indexed.cell.c);
        }

        let mut col = col.min(cols - 1);
        if cells[col].is_none() && col > 0 && cells[col - 1].is_some() {
            col -= 1;
        }
        let ch = cells[col]?;
        if is_word_separator(ch) {
            return None;
        }

        let mut start = col;
        while start > 0 {
            match cells[start - 1] {
                Some(c) if !is_word_separator(c) => start -= 1,
                None if start >= 2 && cells[start - 2].is_some_and(|c| !is_word_separator(c)) => {
                    start -= 2;
                }
                _ => break,
            }
        }

        let mut end = col;
        while end + 1 < cols {
            match cells[end + 1] {
                Some(c) if !is_word_separator(c) => end += 1,
                None if end + 2 < cols
                    && cells[end].is_some()
                    && cells[end + 2].is_some_and(|c| !is_word_separator(c)) =>
                {
                    end += 2;
                }
                _ => break,
            }
        }

        let mut selection = Selection::new(start, row, end, row);
        selection.mode = SelectionMode::Word;
        Some(selection)
    }

    /// Get selected text as a string.
    pub fn selected_text(&self) -> Option<String> {
        let selection = self.selection.as_ref()?;
        if !selection.is_active() {
            return None;
        }
        let term = self.term.lock_unfair();
        let grid = term.grid();
        let cols = self.size.cols;
        let rows = self.size.rows;
        if cols == 0 || rows == 0 {
            return None;
        }

        let (start_y, start_x, end_y, end_x) =
            if (selection.end_y, selection.end_x) < (selection.start_y, selection.start_x) {
                (
                    selection.end_y,
                    selection.end_x,
                    selection.start_y,
                    selection.start_x,
                )
            } else {
                (
                    selection.start_y,
                    selection.start_x,
                    selection.end_y,
                    selection.end_x,
                )
            };

        let mut cells: Vec<Vec<Option<char>>> = vec![vec![None; cols]; rows];
        let offset = grid.display_offset();
        for indexed in grid.display_iter() {
            let Some(viewport) = point_to_viewport(offset, indexed.point) else {
                continue;
            };
            let row = viewport.line;
            let col = viewport.column.0;
            if row < rows && col < cols && !indexed.cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                cells[row][col] = Some(indexed.cell.c);
            }
        }

        let take = |row: usize, from: usize, to: Option<usize>| -> String {
            if row >= rows {
                return String::new();
            }
            let from = from.min(cols - 1);
            let to = to.map(|t| t.min(cols - 1)).unwrap_or(cols - 1);
            if to < from {
                return String::new();
            }
            let mut out = String::new();
            for c in cells[row][from..=to].iter().flatten() {
                out.push(*c);
            }
            out.trim_end().to_string()
        };

        let mut result = String::new();
        if selection.mode == SelectionMode::Line {
            let last_row = end_y.min(rows - 1);
            for row in start_y..=last_row {
                result.push_str(&take(row, 0, None));
                result.push('\n');
            }
        } else if start_y == end_y {
            result.push_str(&take(start_y, start_x, Some(end_x)));
        } else {
            result.push_str(&take(start_y, start_x, None));
            result.push('\n');
            for row in (start_y + 1)..end_y {
                result.push_str(&take(row, 0, None));
                result.push('\n');
            }
            result.push_str(&take(end_y, 0, Some(end_x)));
        }

        Some(result)
    }

    /// Search the visible content.
    pub fn search(&mut self, query: &str, options: SearchOptions) -> &[SearchMatch] {
        self.search.set_query(query);
        self.search.set_options(options);
        let lines = self.visible_lines();
        self.search.search(&lines)
    }

    pub fn search_matches(&self) -> &[SearchMatch] {
        self.search.matches()
    }

    pub fn search_current_index(&self) -> Option<usize> {
        self.search.current_index()
    }

    pub fn search_next(&mut self) -> Option<&SearchMatch> {
        self.search.next_match()
    }

    pub fn search_prev(&mut self) -> Option<&SearchMatch> {
        self.search.prev_match()
    }

    pub fn clear_search(&mut self) {
        self.search.clear();
    }

    /// Check if a mode is active (e.g. application cursor keys, alternate screen).
    pub fn mode(&self, mode: TermMode) -> bool {
        self.term.lock_unfair().mode().contains(mode)
    }

    pub fn size(&self) -> TerminalSize {
        self.size
    }

    /// Get the underlying term handle (for advanced use / event loop integration).
    pub fn term_handle(&self) -> Arc<FairMutex<Term<ChannelListener>>> {
        self.term.clone()
    }
}

/// Characters that delimit a word for double-click selection.
fn is_word_separator(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '(' | ')'
                | '['
                | ']'
                | '{'
                | '}'
                | '<'
                | '>'
                | '"'
                | '\''
                | ','
                | ';'
                | '|'
                | '\\'
                | '，'
                | '。'
                | '！'
                | '？'
                | '；'
                | '：'
                | '、'
                | '（'
                | '）'
                | '【'
                | '】'
                | '《'
                | '》'
                | '“'
                | '”'
                | '‘'
                | '’'
        )
}

/// Dimensions helper for `Term::new` / `Term::resize`.
struct CoreDimensions {
    cols: usize,
    rows: usize,
}

impl Dimensions for CoreDimensions {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

impl Default for SnapshotCell {
    fn default() -> Self {
        Self {
            ch: ' ',
            fg: ColorValue::Default,
            bg: ColorValue::Default,
            is_wide_spacer: false,
            flags: CellFlags::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_terminal_core_creation() {
        let core = TerminalCore::new(TerminalSize::default(), &ColorScheme::default());
        assert_eq!(core.size().cols, 80);
        assert_eq!(core.size().rows, 24);
    }

    #[test]
    fn test_input_prints_text() {
        let mut core = TerminalCore::new(TerminalSize::default(), &ColorScheme::default());
        core.input(b"Hello");
        let snapshot = core.snapshot();
        assert_eq!(snapshot.rows[0][0].ch, 'H');
        assert_eq!(snapshot.rows[0][1].ch, 'e');
        assert_eq!(snapshot.rows[0][2].ch, 'l');
        assert_eq!(snapshot.rows[0][3].ch, 'l');
        assert_eq!(snapshot.rows[0][4].ch, 'o');
    }

    #[test]
    fn test_text_lines_visible_and_scrollback() {
        let mut core = TerminalCore::with_history(
            TerminalSize { cols: 20, rows: 3 },
            &ColorScheme::default(),
            100,
        );
        core.input(b"one\r\ntwo\r\nthree\r\nfour\r\nfive");
        let visible = core.text_lines(false, None);
        assert_eq!(visible, vec!["three", "four", "five"]);
        let with_scrollback = core.text_lines(true, None);
        assert_eq!(with_scrollback, vec!["one", "two", "three", "four", "five"]);
        let limited = core.text_lines(true, Some(2));
        assert_eq!(limited, vec!["four", "five"]);
        let visible_limited = core.text_lines(false, Some(1));
        assert_eq!(visible_limited, vec!["five"]);
    }

    #[test]
    fn test_ansi_color() {
        let mut core = TerminalCore::new(TerminalSize::default(), &ColorScheme::default());
        // Red foreground
        core.input(b"\x1b[31mRED\x1b[0m");
        let snapshot = core.snapshot();
        assert_eq!(snapshot.rows[0][0].ch, 'R');
        // fg should be red-ish (205, 49, 49) or similar
        match snapshot.rows[0][0].fg {
            ColorValue::Rgb(r, g, b) => {
                assert!(
                    r > 150,
                    "expected red-ish foreground, got {:?}",
                    snapshot.rows[0][0].fg
                );
                assert!(g < 100);
                assert!(b < 100);
            }
            _ => panic!("expected RGB color"),
        }
    }

    #[test]
    fn test_resize() {
        let mut core = TerminalCore::new(TerminalSize::default(), &ColorScheme::default());
        core.resize(100, 30);
        assert_eq!(core.size().cols, 100);
        assert_eq!(core.size().rows, 30);
        let snapshot = core.snapshot();
        assert_eq!(snapshot.rows.len(), 30);
        assert_eq!(snapshot.rows[0].len(), 100);
    }

    #[test]
    fn test_cursor_moves() {
        let mut core = TerminalCore::new(TerminalSize::default(), &ColorScheme::default());
        core.input(b"abc");
        let snapshot = core.snapshot();
        assert_eq!(snapshot.cursor.column, 3);
        assert_eq!(snapshot.cursor.line, 0);
    }

    #[test]
    fn test_newline_moves_cursor() {
        let mut core = TerminalCore::new(TerminalSize::default(), &ColorScheme::default());
        core.input(b"abc\r\ndef");
        let snapshot = core.snapshot();
        assert_eq!(snapshot.rows[0][0].ch, 'a');
        assert_eq!(snapshot.rows[1][0].ch, 'd');
        assert_eq!(snapshot.cursor.line, 1);
    }

    #[test]
    fn test_clear_screen() {
        let mut core = TerminalCore::new(TerminalSize::default(), &ColorScheme::default());
        core.input(b"hello\x1b[2J");
        let snapshot = core.snapshot();
        assert_eq!(snapshot.rows[0][0].ch, ' ');
    }

    #[test]
    fn test_wide_char() {
        let mut core = TerminalCore::new(TerminalSize::default(), &ColorScheme::default());
        core.input("你好".as_bytes());
        let snapshot = core.snapshot();
        assert_eq!(snapshot.rows[0][0].ch, '你');
        assert!(snapshot.rows[0][0].flags.wide_char);
        assert!(snapshot.rows[0][1].flags.wide_char_spacer);
    }

    #[test]
    fn test_scrollback() {
        let mut core = TerminalCore::with_history(
            TerminalSize { cols: 10, rows: 3 },
            &ColorScheme::default(),
            100,
        );
        // Write more lines than the viewport
        for i in 0..10 {
            core.input(format!("line{}\r\n", i).as_bytes());
        }
        // Should have scrolled; display_offset > 0
        assert!(core.display_offset() > 0 || core.history_size() > 0);
    }

    fn row_text(row: &[SnapshotCell]) -> String {
        row.iter()
            .map(|cell| cell.ch)
            .collect::<String>()
            .trim_end()
            .to_string()
    }

    #[test]
    fn test_snapshot_scrolled_into_history_renders_top_rows() {
        let mut core = TerminalCore::with_history(
            TerminalSize { cols: 10, rows: 3 },
            &ColorScheme::default(),
            100,
        );
        for i in 0..10 {
            core.input(format!("line{i}\r\n").as_bytes());
        }

        // At the bottom, the last three lines are visible.
        let bottom = core.snapshot();
        assert_eq!(bottom.display_offset, 0);
        assert_eq!(row_text(&bottom.rows[0]), "line8");
        assert_eq!(row_text(&bottom.rows[1]), "line9");
        assert_eq!(row_text(&bottom.rows[2]), "");

        // Scroll up two lines: the viewport must show earlier history lines
        // in viewport-relative rows (not drop them because grid lines are
        // negative).
        core.scroll_delta(2);
        let scrolled = core.snapshot();
        assert_eq!(scrolled.display_offset, 2);
        assert_eq!(row_text(&scrolled.rows[0]), "line6");
        assert_eq!(row_text(&scrolled.rows[1]), "line7");
        assert_eq!(row_text(&scrolled.rows[2]), "line8");
        // The live cursor is below the scrolled viewport.
        assert!(!scrolled.cursor.visible);

        // Scrolling back to the bottom restores the live screen.
        core.scroll_delta(-2);
        let restored = core.snapshot();
        assert_eq!(restored.display_offset, 0);
        assert_eq!(row_text(&restored.rows[0]), "line8");
        assert_eq!(row_text(&restored.rows[1]), "line9");

        // Word selection and selected text must also use viewport rows while
        // scrolled; otherwise they inspect the wrong lines.
        core.scroll_delta(2);
        let word = core
            .word_selection_at(0, 0)
            .expect("word at first visible row");
        core.set_selection(Some(word));
        assert_eq!(core.selected_text().as_deref(), Some("line6"));
    }

    #[test]
    fn test_search() {
        let mut core = TerminalCore::new(TerminalSize::default(), &ColorScheme::default());
        core.input(b"hello world\nfoo bar\nhello again");
        let matches = core.search("hello", SearchOptions::default());
        assert!(!matches.is_empty());
    }

    #[test]
    fn test_visible_lines() {
        let mut core = TerminalCore::new(TerminalSize::default(), &ColorScheme::default());
        core.input(b"abc\r\ndef\r\nghi");
        let lines = core.visible_lines();
        assert!(lines.len() >= 3);
        assert!(lines[0].contains("abc"));
    }

    #[test]
    fn test_word_selection() {
        let mut core = TerminalCore::new(TerminalSize::default(), &ColorScheme::default());
        core.input(b"echo /usr/local/bin/file.txt done");
        let selection = core.word_selection_at(8, 0).expect("word selection");
        core.set_selection(Some(selection));
        assert_eq!(
            core.selected_text().as_deref(),
            Some("/usr/local/bin/file.txt")
        );
    }

    #[test]
    fn test_word_selection_unicode() {
        let mut core = TerminalCore::new(TerminalSize::default(), &ColorScheme::default());
        core.input("测试中文词语 abc".as_bytes());
        let selection = core.word_selection_at(4, 0).expect("word selection");
        core.set_selection(Some(selection));
        assert_eq!(core.selected_text().as_deref(), Some("测试中文词语"));
    }

    #[test]
    fn test_word_selection_on_whitespace() {
        let mut core = TerminalCore::new(TerminalSize::default(), &ColorScheme::default());
        core.input(b"abc def");
        assert!(core.word_selection_at(3, 0).is_none());
    }

    #[test]
    fn test_title_osc() {
        let mut core = TerminalCore::new(TerminalSize::default(), &ColorScheme::default());
        core.input(b"\x1b]0;My Title\x07");
        core.drain_events();
        assert_eq!(core.title(), Some("My Title"));
    }

    #[test]
    fn test_bold_flag() {
        let mut core = TerminalCore::new(TerminalSize::default(), &ColorScheme::default());
        core.input(b"\x1b[1mBOLD\x1b[0m");
        let snapshot = core.snapshot();
        assert!(snapshot.rows[0][0].flags.bold);
    }

    #[test]
    fn test_inverse_flag() {
        let mut core = TerminalCore::new(TerminalSize::default(), &ColorScheme::default());
        core.input(b"\x1b[7mINV\x1b[0m");
        let snapshot = core.snapshot();
        assert!(snapshot.rows[0][0].flags.inverse);
    }
}
