use alacritty_terminal::grid::{Dimensions as _, Scroll};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::Term;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::{Scrollbar, ScrollbarHandle, ScrollbarMode};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, ActiveTheme, Sizable,
};
use gpui_kit::{
    canvas, div, fill, font, hsla, point, px, size, App, AppContext, Bounds, ClipboardItem,
    Context, Entity, FocusHandle, Focusable, Hsla, InteractiveElement, IntoElement, KeyBinding,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels,
    Point, Render, ScrollDelta, ScrollEvent, SharedString, Size, Styled, Subscription, Task,
    TextAlign, TextRun, UnderlineStyle, Window,
};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::ansi_color::ColorValue;
use crate::color::Rgb as SchemeRgb;
use crate::search::{SearchMatch, SearchOptions};
use crate::selection::Selection;
use crate::vterm::{ChannelListener, CursorShapeKind, TerminalCore};

gpui_kit::actions!(
    terminal_view,
    [SendTab, SendBackTab, Find, FindNext, FindPrev, CloseSearch]
);

const TERMINAL_KEY_CONTEXT: &str = "TerminalView";

/// Register terminal key bindings that must take precedence over the
/// window root's tab-navigation bindings.
pub fn install_key_bindings(cx: &mut App) {
    #[cfg(target_os = "macos")]
    let bindings = [
        KeyBinding::new("tab", SendTab, Some(TERMINAL_KEY_CONTEXT)),
        KeyBinding::new("shift-tab", SendBackTab, Some(TERMINAL_KEY_CONTEXT)),
        KeyBinding::new("cmd-f", Find, Some(TERMINAL_KEY_CONTEXT)),
        KeyBinding::new("cmd-g", FindNext, Some(TERMINAL_KEY_CONTEXT)),
        KeyBinding::new("cmd-shift-g", FindPrev, Some(TERMINAL_KEY_CONTEXT)),
    ];
    #[cfg(not(target_os = "macos"))]
    let bindings = [
        KeyBinding::new("tab", SendTab, Some(TERMINAL_KEY_CONTEXT)),
        KeyBinding::new("shift-tab", SendBackTab, Some(TERMINAL_KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-f", Find, Some(TERMINAL_KEY_CONTEXT)),
        KeyBinding::new("f3", FindNext, Some(TERMINAL_KEY_CONTEXT)),
        KeyBinding::new("shift-f3", FindPrev, Some(TERMINAL_KEY_CONTEXT)),
    ];
    cx.bind_keys(bindings);
}

/// Wrap pasted text for a bracketed-paste aware application.
fn encode_paste(text: &str, bracketed: bool) -> Vec<u8> {
    if !bracketed || text.is_empty() {
        return text.as_bytes().to_vec();
    }
    // Strip the end marker so pasted content cannot break out of the bracket.
    let safe = text.replace("\x1b[201~", "");
    let mut out = Vec::with_capacity(safe.len() + 12);
    out.extend_from_slice(b"\x1b[200~");
    out.extend_from_slice(safe.as_bytes());
    out.extend_from_slice(b"\x1b[201~");
    out
}

/// Terminal view configuration.
#[derive(Debug, Clone)]
pub struct TerminalViewConfig {
    pub font_family: SharedString,
    pub font_size: f32,
    pub line_height: f32,
    pub padding: f32,
    pub cursor_shape: CursorShapeKind,
    pub cursor_blink: bool,
    pub scrollback_lines: usize,
}

impl Default for TerminalViewConfig {
    fn default() -> Self {
        Self {
            font_family: SharedString::new_static("Menlo"),
            font_size: 14.0,
            line_height: 1.8,
            padding: 4.0,
            cursor_shape: CursorShapeKind::Block,
            cursor_blink: true,
            scrollback_lines: 10_000,
        }
    }
}

/// Brushes the terminal's scrollback position as a [`ScrollbarHandle`].
#[derive(Clone)]
struct TerminalScrollHandle {
    term: Arc<FairMutex<Term<ChannelListener>>>,
    viewport: Rc<Cell<Bounds<Pixels>>>,
    cell_height: Rc<Cell<f32>>,
}

impl TerminalScrollHandle {
    fn new(term: Arc<FairMutex<Term<ChannelListener>>>) -> Self {
        Self {
            term,
            viewport: Rc::new(Cell::new(Bounds::default())),
            cell_height: Rc::new(Cell::new(0.0)),
        }
    }

    fn update_viewport(&self, bounds: Bounds<Pixels>, cell_height: Pixels) {
        self.viewport.set(bounds);
        self.cell_height.set(cell_height.as_f32());
    }
}

impl ScrollbarHandle for TerminalScrollHandle {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.viewport.get()
    }

    fn offset(&self) -> Point<Pixels> {
        let cell_height = self.cell_height.get().max(1.0);
        let term = self.term.lock_unfair();
        let grid = term.grid();
        let history = grid.history_size() as f32;
        let display = grid.display_offset() as f32;
        point(px(0.0), px(-(history - display) * cell_height))
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        let cell_height = self.cell_height.get().max(1.0);
        let (history, current) = {
            let term = self.term.lock_unfair();
            let grid = term.grid();
            (grid.history_size(), grid.display_offset())
        };
        let target = (history as f32 + offset.y.as_f32() / cell_height)
            .round()
            .clamp(0.0, history as f32) as usize;
        let delta = target as isize - current as isize;
        if delta != 0 {
            let mut term = self.term.lock_unfair();
            term.scroll_display(Scroll::Delta(delta as i32));
        }
    }

    fn content_size(&self) -> Size<Pixels> {
        let viewport = self.viewport.get();
        let cell_height = self.cell_height.get().max(1.0);
        let history = self.term.lock_unfair().grid().history_size() as f32;
        Size {
            width: viewport.size.width,
            height: viewport.size.height + px(history * cell_height),
        }
    }
}

/// A GPUI view that renders a [`TerminalCore`] and forwards input to it.
pub struct TerminalView {
    core: TerminalCore,
    scroll_handle: TerminalScrollHandle,
    config: TerminalViewConfig,
    focus_handle: FocusHandle,
    /// Cached cell metrics (width/height in pixels).
    cell_width: Pixels,
    cell_height: Pixels,
    /// Top-left corner of the terminal canvas in window coordinates.
    view_origin: Point<Pixels>,
    /// Selection state (in grid coordinates).
    selection_start: Option<(usize, usize)>,
    selection_end: Option<(usize, usize)>,
    is_selecting: bool,
    /// Whether the pointer moved after mouse-down (distinguishes drag from click).
    selection_dragged: bool,
    /// Bytes to write to the PTY/SSH (set by the app layer).
    input_writer: Option<Arc<Mutex<dyn InputWriter>>>,
    /// Cursor blink state.
    cursor_visible: bool,
    blink_task: Option<Task<()>>,
    /// Incremental search state.
    search_open: bool,
    search_query: String,
    search_input: Option<Entity<InputState>>,
    search_matches: Vec<SearchMatch>,
    search_current: Option<usize>,
    _subscriptions: Vec<Subscription>,
}

/// Trait for writing input bytes to the underlying session (PTY/SSH).
pub trait InputWriter: Send + Sync {
    fn write(&self, bytes: &[u8]);
    fn resize(&self, cols: u16, rows: u16);
}

impl TerminalView {
    pub fn new(core: TerminalCore, config: TerminalViewConfig, cx: &mut Context<Self>) -> Self {
        let blink_task = config.cursor_blink.then(|| Self::spawn_blink_task(cx));
        let scroll_handle = TerminalScrollHandle::new(core.shared_term());
        Self {
            core,
            scroll_handle,
            config,
            focus_handle: cx.focus_handle(),
            cell_width: px(8.4),
            cell_height: px(16.8),
            view_origin: Point::default(),
            selection_start: None,
            selection_end: None,
            is_selecting: false,
            selection_dragged: false,
            input_writer: None,
            cursor_visible: true,
            blink_task,
            search_open: false,
            search_query: String::new(),
            search_input: None,
            search_matches: Vec::new(),
            search_current: None,
            _subscriptions: Vec::new(),
        }
    }

    fn spawn_blink_task(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(530))
                .await;
            let updated = this.update(cx, |view, cx| {
                if view.config.cursor_blink {
                    view.cursor_visible = !view.cursor_visible;
                    cx.notify();
                } else if !view.cursor_visible {
                    view.cursor_visible = true;
                    cx.notify();
                }
            });
            if updated.is_err() {
                break;
            }
        })
    }

    /// Replace the view configuration (font, metrics, cursor) at runtime.
    pub fn set_config(&mut self, config: TerminalViewConfig, cx: &mut Context<Self>) {
        if config.cursor_blink && self.blink_task.is_none() {
            self.blink_task = Some(Self::spawn_blink_task(cx));
        } else if !config.cursor_blink {
            self.blink_task = None;
            self.cursor_visible = true;
        }
        self.config = config;
        cx.notify();
    }

    pub fn with_input_writer(mut self, writer: Arc<Mutex<dyn InputWriter>>) -> Self {
        self.input_writer = Some(writer);
        self
    }

    pub fn core(&self) -> &TerminalCore {
        &self.core
    }

    pub fn core_mut(&mut self) -> &mut TerminalCore {
        &mut self.core
    }

    /// Grab keyboard focus so input is routed to this terminal.
    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle.focus(window, cx);
    }

    /// Feed raw bytes from the session into the terminal and repaint.
    pub fn feed_input(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        self.core.input(bytes);
        let _ = self.core.drain_events();
        if self.search_open {
            self.refresh_search();
        }
        cx.notify();
    }

    /// Resize the terminal to fit the given pixel dimensions.
    pub fn resize_to(&mut self, width: Pixels, height: Pixels, cx: &mut Context<Self>) {
        let cols = ((width.as_f32() - self.config.padding * 2.0) / self.cell_width.as_f32()).floor()
            as usize;
        let rows = ((height.as_f32() - self.config.padding * 2.0) / self.cell_height.as_f32())
            .floor() as usize;
        if cols == 0 || rows == 0 {
            return;
        }
        let current = self.core.size();
        if current.cols != cols || current.rows != rows {
            self.core.resize(cols, rows);
            if let Some(ref writer) = self.input_writer {
                writer.lock().unwrap().resize(cols as u16, rows as u16);
            }
            cx.notify();
        }
    }

    fn send_input(&self, bytes: &[u8]) {
        if let Some(ref writer) = self.input_writer {
            writer.lock().unwrap().write(bytes);
        }
    }

    /// Convert a window-space pointer position into a grid cell.
    fn grid_position(&self, position: Point<Pixels>) -> Option<(usize, usize)> {
        let x = (position.x.as_f32() - self.view_origin.x.as_f32() - self.config.padding)
            / self.cell_width.as_f32();
        let y = (position.y.as_f32() - self.view_origin.y.as_f32() - self.config.padding)
            / self.cell_height.as_f32();
        if x < 0.0 || y < 0.0 {
            return None;
        }
        let col = x.floor() as usize;
        let row = y.floor() as usize;
        let size = self.core.size();
        if col < size.cols && row < size.rows {
            Some((col, row))
        } else {
            None
        }
    }

    fn grid_position_clamped(&self, position: Point<Pixels>) -> Option<(usize, usize)> {
        let size = self.core.size();
        if size.cols == 0 || size.rows == 0 {
            return None;
        }
        let x = (position.x.as_f32() - self.view_origin.x.as_f32() - self.config.padding)
            / self.cell_width.as_f32();
        let y = (position.y.as_f32() - self.view_origin.y.as_f32() - self.config.padding)
            / self.cell_height.as_f32();
        let col = x.floor().clamp(0.0, (size.cols - 1) as f32) as usize;
        let row = y.floor().clamp(0.0, (size.rows - 1) as f32) as usize;
        Some((col, row))
    }

    fn copy_selection(&mut self, cx: &mut App) {
        if let Some(text) = self.core.selected_text() {
            if !text.is_empty() {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
        }
    }

    fn paste_from_clipboard(&mut self, cx: &mut App) {
        let bracketed = self
            .core
            .mode(alacritty_terminal::term::TermMode::BRACKETED_PASTE);
        if let Some(item) = cx.read_from_clipboard() {
            for entry in &item.entries {
                if let gpui_kit::ClipboardEntry::String(s) = entry {
                    self.send_input(&encode_paste(&s.text, bracketed));
                }
            }
        }
    }

    fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_input.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
            let subscription =
                cx.subscribe(&input, |this, input, event: &InputEvent, cx| match event {
                    InputEvent::Change => {
                        this.search_query = input.read(cx).value().to_string();
                        this.refresh_search();
                        cx.notify();
                    }
                    InputEvent::PressEnter { shift, .. } => {
                        this.search_query = input.read(cx).value().to_string();
                        if *shift {
                            this.search_prev();
                        } else {
                            this.search_next();
                        }
                        cx.notify();
                    }
                    _ => {}
                });
            self._subscriptions.push(subscription);
            self.search_input = Some(input);
        }
        self.search_open = true;
        if let Some(input) = &self.search_input {
            input.update(cx, |state, cx| state.focus(window, cx));
        }
        self.refresh_search();
        cx.notify();
    }

    fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_open = false;
        self.search_query.clear();
        self.search_matches.clear();
        self.search_current = None;
        self.core.clear_search();
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    fn refresh_search(&mut self) {
        if self.search_query.is_empty() {
            self.core.clear_search();
            self.search_matches.clear();
            self.search_current = None;
        } else {
            let matches = self
                .core
                .search(&self.search_query, SearchOptions::default());
            self.search_matches = matches.to_vec();
            self.search_current = self.core.search_current_index();
        }
    }

    fn search_next(&mut self) {
        if self.search_matches.is_empty() {
            return;
        }
        self.core.search_next();
        self.search_current = self.core.search_current_index();
    }

    fn search_prev(&mut self) {
        if self.search_matches.is_empty() {
            return;
        }
        self.core.search_prev();
        self.search_current = self.core.search_current_index();
    }

    fn handle_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = &keystroke.modifiers;

        // Platform copy shortcut: Cmd+C on macOS, Ctrl+C on Windows/Linux
        // (Ctrl+Shift+C is kept as an alternative copy shortcut everywhere).
        if keystroke.key == "c" {
            let mac_copy = cfg!(target_os = "macos") && modifiers.platform;
            let alternate_copy = modifiers.control && modifiers.shift;
            if mac_copy || alternate_copy {
                self.copy_selection(cx);
                return;
            }
            // Ctrl+C with a selection copies and clears; without one it falls
            // through and is sent as SIGINT.
            if cfg!(not(target_os = "macos"))
                && modifiers.control
                && !modifiers.alt
                && self
                    .core
                    .selected_text()
                    .is_some_and(|text| !text.is_empty())
            {
                self.copy_selection(cx);
                self.selection_start = None;
                self.selection_end = None;
                self.core.clear_selection();
                cx.notify();
                return;
            }
        }
        // Ctrl+Shift+V or Cmd+V: paste
        if ((modifiers.control && modifiers.shift) || modifiers.platform) && keystroke.key == "v" {
            self.paste_from_clipboard(cx);
            return;
        }

        // Encode the keystroke to VT bytes and send to the session.
        let app_cursor = self
            .core
            .mode(alacritty_terminal::term::TermMode::APP_CURSOR);
        if let Some(bytes) = encode_keystroke(keystroke, app_cursor) {
            self.send_input(&bytes);
        }
        cx.notify();
    }

    fn handle_mouse_down(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let is_secondary = event.button == MouseButton::Right
            || (cfg!(target_os = "macos")
                && event.button == MouseButton::Left
                && event.modifiers.control);
        // Right click (and macOS Ctrl+click) or middle click: paste.
        if is_secondary || event.button == MouseButton::Middle {
            self.paste_from_clipboard(cx);
            cx.notify();
            return;
        }
        if event.button == MouseButton::Left {
            if let Some(pos) = self.grid_position(event.position) {
                if event.click_count == 2 {
                    self.select_word_at(pos, cx);
                    cx.notify();
                    return;
                }
                self.selection_start = Some(pos);
                self.selection_end = Some(pos);
                self.selection_dragged = false;
                self.is_selecting = true;
                self.update_selection(cx);
            }
        }
        cx.notify();
    }

    fn handle_mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if self.is_selecting {
            if let Some(pos) = self.grid_position_clamped(event.position) {
                if self.selection_end != Some(pos) {
                    self.selection_end = Some(pos);
                    self.selection_dragged = true;
                    self.update_selection(cx);
                }
            }
        }
    }

    fn handle_mouse_up(&mut self, _event: &MouseUpEvent, cx: &mut Context<Self>) {
        if self.is_selecting {
            self.is_selecting = false;
            if self.selection_dragged {
                // Auto-copy on selection end (copy-on-select).
                self.copy_selection(cx);
            } else {
                self.selection_start = None;
                self.selection_end = None;
                self.core.clear_selection();
            }
        }
        cx.notify();
    }

    fn handle_scroll(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        // GPUI scroll deltas use the same sign convention as terminal
        // scrollback navigation: positive y scrolls up into history, negative
        // y scrolls back down toward the live screen.
        let delta = match event.delta {
            ScrollDelta::Lines(p) => p.y.trunc() as i32,
            ScrollDelta::Pixels(p) => (p.y.as_f32() / self.cell_height.as_f32()).trunc() as i32,
        };
        if delta != 0 {
            self.core.scroll_delta(delta);
            if !self.is_selecting && self.core.selection().is_some() {
                self.selection_start = None;
                self.selection_end = None;
                self.core.clear_selection();
            }
            cx.notify();
        }
    }

    fn select_word_at(&mut self, pos: (usize, usize), cx: &mut Context<Self>) {
        self.is_selecting = false;
        self.selection_dragged = false;
        if let Some(selection) = self.core.word_selection_at(pos.0, pos.1) {
            self.selection_start = Some((selection.start_x, selection.start_y));
            self.selection_end = Some((selection.end_x, selection.end_y));
            self.core.set_selection(Some(selection));
            self.copy_selection(cx);
        } else {
            self.selection_start = None;
            self.selection_end = None;
            self.core.clear_selection();
        }
        cx.notify();
    }

    fn update_selection(&mut self, cx: &mut Context<Self>) {
        if let (Some(start), Some(end)) = (self.selection_start, self.selection_end) {
            let selection = if (start.1, start.0) <= (end.1, end.0) {
                Selection::new(start.0, start.1, end.0, end.1)
            } else {
                Selection::new(end.0, end.1, start.0, start.1)
            };
            self.core.set_selection(Some(selection));
        }
        cx.notify();
    }
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TerminalView {
    fn render(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        let config = self.config.clone();
        let focus_handle = self.focus_handle.clone();
        let entity = cx.entity();
        let cursor_visible = self.cursor_visible;
        let search_bar: Option<gpui_kit::AnyElement> = if self.search_open {
            self.search_input.as_ref().map(|input| {
                let count = self.search_matches.len();
                let current = self.search_current.map(|i| i + 1).unwrap_or(0);
                let count_label = if count == 0 {
                    "0/0".to_string()
                } else {
                    format!("{current}/{count}")
                };
                h_flex()
                    .absolute()
                    .top(px(8.0))
                    .right(px(12.0))
                    .gap_1()
                    .items_center()
                    .p_2()
                    .rounded(cx.theme().radius)
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().background)
                    .shadow_md()
                    .child(div().w(px(200.0)).child(Input::new(input).cleanable(true)))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(count_label),
                    )
                    .child(
                        Button::new("terminal-search-prev")
                            .ghost()
                            .xsmall()
                            .label("↑")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.search_prev();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("terminal-search-next")
                            .ghost()
                            .xsmall()
                            .label("↓")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.search_next();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("terminal-search-close")
                            .ghost()
                            .xsmall()
                            .label("✕")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_search(window, cx);
                            })),
                    )
                    .into_any_element()
            })
        } else {
            None
        };

        div()
            .size_full()
            .relative()
            .track_focus(&focus_handle)
            .key_context(TERMINAL_KEY_CONTEXT)
            .on_action(cx.listener(|this, _: &SendTab, _, cx| {
                this.send_input(b"\t");
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &SendBackTab, _, cx| {
                this.send_input(b"\x1b[Z");
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Find, window, cx| {
                this.open_search(window, cx);
            }))
            .on_action(cx.listener(|this, _: &FindNext, _, cx| {
                this.search_next();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &FindPrev, _, cx| {
                this.search_prev();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &CloseSearch, window, cx| {
                this.close_search(window, cx);
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                this.handle_key_down(event, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.handle_mouse_down(event, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.handle_mouse_down(event, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.handle_mouse_down(event, cx);
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                this.handle_mouse_move(event, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event: &MouseUpEvent, _, cx| {
                    this.handle_mouse_up(event, cx);
                }),
            )
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                this.handle_scroll(event, cx);
            }))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        // Prepaint: measure and compute cell metrics.
                        let text_system = window.text_system();
                        let font = font(config.font_family.clone());
                        let font_id = text_system.resolve_font(&font);
                        let font_size = px(config.font_size);

                        // Measure 'W' advance for cell width, and use font metrics for height.
                        let cell_width = text_system
                            .advance(font_id, font_size, 'W')
                            .map(|s| s.width)
                            .unwrap_or(px(8.4));
                        let ascent = text_system.ascent(font_id, font_size);
                        let descent = text_system.descent(font_id, font_size);
                        let cell_height =
                            px((ascent.as_f32() + descent.as_f32()) * config.line_height);

                        // Resize terminal to fit.
                        let cols = ((bounds.size.width.as_f32() - config.padding * 2.0)
                            / cell_width.as_f32())
                        .floor() as usize;
                        let rows = ((bounds.size.height.as_f32() - config.padding * 2.0)
                            / cell_height.as_f32())
                        .floor() as usize;

                        entity.update(cx, |this, _cx| {
                            this.cell_width = cell_width;
                            this.cell_height = cell_height;
                            this.view_origin = bounds.origin;
                            this.scroll_handle.update_viewport(bounds, cell_height);
                            if cols > 0 && rows > 0 {
                                let current = this.core.size();
                                if current.cols != cols || current.rows != rows {
                                    this.core.resize(cols, rows);
                                    if let Some(ref writer) = this.input_writer {
                                        writer.lock().unwrap().resize(cols as u16, rows as u16);
                                    }
                                }
                            }
                        });

                        // Take a snapshot for painting.
                        let (snapshot, selection, search_matches, search_current) = {
                            let view = entity.read(cx);
                            (
                                view.core.snapshot(),
                                view.core.selection().cloned(),
                                view.search_matches.clone(),
                                view.search_current,
                            )
                        };
                        (
                            bounds,
                            snapshot,
                            selection,
                            search_matches,
                            search_current,
                            cell_width,
                            cell_height,
                            config.clone(),
                            cursor_visible,
                        )
                    },
                    move |_bounds,
                          (
                        bounds,
                        snapshot,
                        selection,
                        search_matches,
                        search_current,
                        cell_width,
                        cell_height,
                        config,
                        cursor_visible,
                    ),
                          window,
                          cx| {
                        let cursor_shape = config.cursor_shape;
                        let palette = &snapshot.colors;
                        let bg = scheme_rgb_to_hsla(palette.background);
                        let fg = scheme_rgb_to_hsla(palette.foreground);
                        let cursor_color = scheme_rgb_to_hsla(palette.cursor);

                        // Draw background.
                        window.paint_quad(fill(bounds, bg));

                        let origin = point(
                            bounds.origin.x + px(config.padding),
                            bounds.origin.y + px(config.padding),
                        );

                        // Draw each cell.
                        for (row_idx, row) in snapshot.rows.iter().enumerate() {
                            for (col_idx, cell) in row.iter().enumerate() {
                                if cell.flags.wide_char_spacer {
                                    continue;
                                }
                                let x = origin.x + cell_width * col_idx as f32;
                                let y = origin.y + cell_height * row_idx as f32;
                                let cell_bounds =
                                    Bounds::new(point(x, y), size(cell_width, cell_height));

                                // Selection highlight.
                                let is_selected = selection
                                    .as_ref()
                                    .is_some_and(|sel| sel.contains(col_idx, row_idx));

                                // Background.
                                let cell_bg = if is_selected {
                                    hsla(0.6, 0.6, 0.4, 0.5)
                                } else {
                                    color_to_hsla(&cell.bg).unwrap_or(bg)
                                };
                                if cell_bg.a > 0.0 {
                                    window.paint_quad(fill(cell_bounds, cell_bg));
                                }

                                // Search match highlight.
                                let is_match = search_matches.iter().any(|m| {
                                    m.line == row_idx
                                        && col_idx >= m.start_col
                                        && col_idx < m.end_col
                                });
                                if is_match {
                                    let is_current = search_current
                                        .and_then(|index| search_matches.get(index))
                                        .is_some_and(|m| {
                                            m.line == row_idx
                                                && col_idx >= m.start_col
                                                && col_idx < m.end_col
                                        });
                                    let highlight = if is_current {
                                        hsla(0.12, 0.9, 0.55, 0.7)
                                    } else {
                                        hsla(0.14, 0.8, 0.6, 0.35)
                                    };
                                    window.paint_quad(fill(cell_bounds, highlight));
                                }

                                // Cursor.
                                let is_cursor = snapshot.cursor.line == row_idx
                                    && snapshot.cursor.column == col_idx
                                    && snapshot.cursor.visible
                                    && cursor_visible;
                                if is_cursor && cursor_shape != CursorShapeKind::Hidden {
                                    // Draw cursor as an inverted cell or outline.
                                    if cursor_shape == CursorShapeKind::Block {
                                        window.paint_quad(fill(cell_bounds, cursor_color));
                                    } else {
                                        // Underline/Beam: draw a thin rect.
                                        let cursor_rect = match cursor_shape {
                                            CursorShapeKind::Underline => Bounds::new(
                                                point(x, y + cell_height - px(2.0)),
                                                size(cell_width, px(2.0)),
                                            ),
                                            _ => {
                                                Bounds::new(point(x, y), size(px(2.0), cell_height))
                                            }
                                        };
                                        window.paint_quad(fill(cursor_rect, cursor_color));
                                    }
                                }

                                // Glyph.
                                if cell.ch != ' ' && !cell.flags.hidden {
                                    let glyph_color =
                                        if is_cursor && cursor_shape == CursorShapeKind::Block {
                                            // Invert: use background color as fg.
                                            bg
                                        } else {
                                            color_to_hsla(&cell.fg).unwrap_or(fg)
                                        };

                                    let mut text = String::new();
                                    text.push(cell.ch);
                                    let shared = SharedString::new(&text);

                                    let mut font = font(config.font_family.clone());
                                    if cell.flags.bold {
                                        font = font.bold();
                                    }
                                    if cell.flags.italic {
                                        font = font.italic();
                                    }

                                    let runs = [TextRun {
                                        len: shared.len(),
                                        font,
                                        color: glyph_color,
                                        background_color: None,
                                        underline: if cell.flags.underline {
                                            Some(UnderlineStyle {
                                                thickness: px(1.0),
                                                color: Some(glyph_color),
                                                wavy: false,
                                            })
                                        } else {
                                            None
                                        },
                                        strikethrough: None,
                                    }];

                                    let shaped = window.text_system().shape_line(
                                        shared,
                                        px(config.font_size),
                                        &runs,
                                        None,
                                    );
                                    let _ = shaped.paint(
                                        point(x, y),
                                        cell_height,
                                        TextAlign::Left,
                                        None,
                                        window,
                                        cx,
                                    );
                                }
                            }
                        }
                    },
                )
                .size_full(),
            )
            .child(
                div().absolute().inset_0().child(
                    Scrollbar::vertical(&self.scroll_handle)
                        .id("terminal-scrollbar")
                        .mode(ScrollbarMode::Always),
                ),
            )
            .children(search_bar)
    }
}

fn scheme_rgb_to_hsla(rgb: SchemeRgb) -> Hsla {
    Hsla::from(gpui_kit::Rgba {
        r: rgb.r as f32 / 255.0,
        g: rgb.g as f32 / 255.0,
        b: rgb.b as f32 / 255.0,
        a: 1.0,
    })
}

fn color_to_hsla(color: &ColorValue) -> Option<Hsla> {
    match color {
        ColorValue::Rgb(r, g, b) => Some(Hsla::from(gpui_kit::Rgba {
            r: *r as f32 / 255.0,
            g: *g as f32 / 255.0,
            b: *b as f32 / 255.0,
            a: 1.0,
        })),
        ColorValue::Default => None,
        _ => None,
    }
}

/// Encode a GPUI keystroke into VT/ANSI bytes for the terminal.
///
/// `app_cursor` reflects DECCKM (application cursor keys): vim and other
/// full-screen apps enable it via terminfo `smkx` (`\x1b[?1h`) and expect
/// arrows/home/end in SS3 form (`\x1bOA` ...) rather than CSI (`\x1b[A` ...).
fn encode_keystroke(keystroke: &gpui_kit::Keystroke, app_cursor: bool) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let modifiers = &keystroke.modifiers;
    let key = keystroke.key.as_str();

    match key {
        "enter" => bytes.push(b'\r'),
        "tab" => {
            if modifiers.shift {
                bytes.extend_from_slice(b"\x1b[Z");
            } else {
                bytes.push(b'\t');
            }
        }
        "backspace" => {
            if modifiers.alt {
                bytes.push(0x1b);
                bytes.push(0x7f);
            } else {
                bytes.push(0x7f);
            }
        }
        "escape" | "esc" => bytes.push(0x1b),
        "left" => {
            if modifiers.control {
                bytes.push(0x01);
            } else if modifiers.alt {
                bytes.extend_from_slice(b"\x1bD");
            } else if app_cursor {
                bytes.extend_from_slice(b"\x1bOD");
            } else {
                bytes.extend_from_slice(b"\x1b[D");
            }
        }
        "right" => {
            if modifiers.control {
                bytes.push(0x04);
            } else if modifiers.alt {
                bytes.extend_from_slice(b"\x1bC");
            } else if app_cursor {
                bytes.extend_from_slice(b"\x1bOC");
            } else {
                bytes.extend_from_slice(b"\x1b[C");
            }
        }
        "up" => {
            if modifiers.alt {
                bytes.extend_from_slice(b"\x1bA");
            } else if app_cursor {
                bytes.extend_from_slice(b"\x1bOA");
            } else {
                bytes.extend_from_slice(b"\x1b[A");
            }
        }
        "down" => {
            if modifiers.alt {
                bytes.extend_from_slice(b"\x1bB");
            } else if app_cursor {
                bytes.extend_from_slice(b"\x1bOB");
            } else {
                bytes.extend_from_slice(b"\x1b[B");
            }
        }
        "home" => {
            if app_cursor {
                bytes.extend_from_slice(b"\x1bOH");
            } else {
                bytes.extend_from_slice(b"\x1b[H");
            }
        }
        "end" => {
            if app_cursor {
                bytes.extend_from_slice(b"\x1bOF");
            } else {
                bytes.extend_from_slice(b"\x1b[F");
            }
        }
        "pageup" => bytes.extend_from_slice(b"\x1b[5~"),
        "pagedown" => bytes.extend_from_slice(b"\x1b[6~"),
        "delete" => bytes.extend_from_slice(b"\x1b[3~"),
        "f1" => bytes.extend_from_slice(b"\x1bOP"),
        "f2" => bytes.extend_from_slice(b"\x1bOQ"),
        "f3" => bytes.extend_from_slice(b"\x1bOR"),
        "f4" => bytes.extend_from_slice(b"\x1bOS"),
        "f5" => bytes.extend_from_slice(b"\x1b[15~"),
        "f6" => bytes.extend_from_slice(b"\x1b[17~"),
        "f7" => bytes.extend_from_slice(b"\x1b[18~"),
        "f8" => bytes.extend_from_slice(b"\x1b[19~"),
        "f9" => bytes.extend_from_slice(b"\x1b[20~"),
        "f10" => bytes.extend_from_slice(b"\x1b[21~"),
        "f11" => bytes.extend_from_slice(b"\x1b[23~"),
        "f12" => bytes.extend_from_slice(b"\x1b[24~"),
        "space" => {
            if modifiers.control {
                bytes.push(0x00);
            } else {
                bytes.push(b' ');
            }
        }
        _ => {
            // Regular character.
            if let Some(ch) = keystroke
                .key_char
                .as_ref()
                .or((key.len() == 1).then_some(&keystroke.key))
                .and_then(|s| s.chars().next())
            {
                if modifiers.control {
                    // Ctrl+letter -> control character.
                    let lower = ch.to_ascii_lowercase();
                    if lower.is_ascii_alphabetic() {
                        bytes.push((lower as u8) - b'a' + 1);
                    } else if lower.is_ascii_digit()
                        || lower == '['
                        || lower == '\\'
                        || lower == ']'
                    {
                        match lower {
                            '1' => bytes.push(0x1b),
                            '2' => bytes.push(0x00),
                            '3' => bytes.push(0x1d),
                            '4' => bytes.push(0x1c),
                            '5' => bytes.push(0x1f),
                            '6' => bytes.push(0x1e),
                            '7' => bytes.push(0x0a), // Ctrl+G is actually 0x07 but 7 maps to del
                            '8' => bytes.push(0x08), // Ctrl+H (backspace-like, but 8 is usually BS)
                            _ => bytes.push(0x00),
                        }
                    }
                } else if modifiers.alt {
                    bytes.push(0x1b);
                    if let Some(c) = keystroke
                        .key_char
                        .as_ref()
                        .map(|s| s.as_bytes())
                        .or(Some(key.as_bytes()))
                    {
                        bytes.extend_from_slice(c);
                    }
                } else {
                    let mut buf = [0u8; 4];
                    bytes.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                }
            }
        }
    }

    if bytes.is_empty() {
        None
    } else {
        Some(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_encode_paste_plain() {
        assert_eq!(encode_paste("hello", false), b"hello".to_vec());
    }

    #[test]
    fn test_encode_paste_bracketed() {
        assert_eq!(
            encode_paste("hello", true),
            b"\x1b[200~hello\x1b[201~".to_vec()
        );
    }

    #[test]
    fn test_encode_paste_strips_end_marker() {
        let encoded = encode_paste("a\x1b[201~b", true);
        assert_eq!(encoded, b"\x1b[200~ab\x1b[201~".to_vec());
    }

    #[test]
    fn test_encode_enter() {
        let keystroke = gpui_kit::Keystroke {
            modifiers: gpui_kit::Modifiers::default(),
            key: "enter".to_string(),
            key_char: None,
        };
        assert_eq!(encode_keystroke(&keystroke, false), Some(vec![b'\r']));
    }

    #[test]
    fn test_encode_char() {
        let keystroke = gpui_kit::Keystroke {
            modifiers: gpui_kit::Modifiers::default(),
            key: "a".to_string(),
            key_char: Some("a".to_string()),
        };
        assert_eq!(encode_keystroke(&keystroke, false), Some(vec![b'a']));
    }

    #[test]
    fn test_encode_ctrl_c() {
        let keystroke = gpui_kit::Keystroke {
            modifiers: gpui_kit::Modifiers {
                control: true,
                ..Default::default()
            },
            key: "c".to_string(),
            key_char: Some("c".to_string()),
        };
        assert_eq!(encode_keystroke(&keystroke, false), Some(vec![0x03]));
    }

    #[test]
    fn test_encode_arrow_up() {
        let keystroke = gpui_kit::Keystroke {
            modifiers: gpui_kit::Modifiers::default(),
            key: "up".to_string(),
            key_char: None,
        };
        assert_eq!(
            encode_keystroke(&keystroke, false),
            Some(b"\x1b[A".to_vec())
        );
    }

    #[test]
    fn test_encode_backspace() {
        let keystroke = gpui_kit::Keystroke {
            modifiers: gpui_kit::Modifiers::default(),
            key: "backspace".to_string(),
            key_char: None,
        };
        assert_eq!(encode_keystroke(&keystroke, false), Some(vec![0x7f]));
    }

    #[test]
    fn test_encode_tab() {
        let keystroke = gpui_kit::Keystroke {
            modifiers: gpui_kit::Modifiers::default(),
            key: "tab".to_string(),
            key_char: None,
        };
        assert_eq!(encode_keystroke(&keystroke, false), Some(vec![b'\t']));
    }

    #[test]
    fn test_encode_shift_tab() {
        let keystroke = gpui_kit::Keystroke {
            modifiers: gpui_kit::Modifiers {
                shift: true,
                ..Default::default()
            },
            key: "tab".to_string(),
            key_char: None,
        };
        assert_eq!(
            encode_keystroke(&keystroke, false),
            Some(b"\x1b[Z".to_vec())
        );
    }

    #[test]
    fn test_encode_arrow_keys_in_application_cursor_mode() {
        let cases = [
            ("up", b"\x1bOA".to_vec()),
            ("down", b"\x1bOB".to_vec()),
            ("right", b"\x1bOC".to_vec()),
            ("left", b"\x1bOD".to_vec()),
            ("home", b"\x1bOH".to_vec()),
            ("end", b"\x1bOF".to_vec()),
        ];
        for (key, expected) in cases {
            let keystroke = gpui_kit::Keystroke {
                modifiers: gpui_kit::Modifiers::default(),
                key: key.to_string(),
                key_char: None,
            };
            assert_eq!(encode_keystroke(&keystroke, true), Some(expected), "{key}");
        }
    }
}
