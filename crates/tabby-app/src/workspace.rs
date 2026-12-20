use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::Term;
use alacritty_terminal::tty;
use gpui::{
    App, AppContext, Context, Entity, FocusHandle, Focusable, InteractiveElement, ParentElement,
    Render, StatefulInteractiveElement, Styled, Window, div, px, rgb,
};
use std::sync::{Arc, Mutex};
use tabby_core::split::{SplitDirection, SplitTree};
use tabby_terminal::color::ColorScheme;
use tabby_terminal::terminal::TerminalSize;
use tabby_terminal::vterm::{ChannelListener, TerminalCore};
use tabby_terminal::view::{InputWriter, TerminalView, TerminalViewConfig};

/// A local PTY session backed by alacritty_terminal's EventLoop.
pub struct LocalPtySession {
    #[allow(dead_code)]
    join_handle: Option<std::thread::JoinHandle<(alacritty_terminal::event_loop::EventLoop<tty::Pty, ChannelListener>, alacritty_terminal::event_loop::State)>>,
    sender: EventLoopSender,
}

impl LocalPtySession {
    /// Spawn a local shell in a PTY, feeding a shared TerminalCore.
    pub fn spawn(
        shell: &str,
        args: Vec<String>,
        cols: u16,
        rows: u16,
        core: Arc<FairMutex<Term<ChannelListener>>>,
    ) -> anyhow::Result<Self> {
        let mut options = tty::Options::default();
        options.shell = Some(tty::Shell::new(shell.to_string(), args));
        options.drain_on_exit = false;

        let window_size = alacritty_terminal::event::WindowSize {
            num_lines: rows,
            num_cols: cols,
            cell_width: 0,
            cell_height: 0,
        };

        let pty = tty::new(&options, window_size, 0)?;
        // The EventLoop needs an event proxy of the same type as the Term's
        // listener. We create a fresh ChannelListener with a throwaway channel;
        // TerminalCore drains its own event channel separately.
        let (event_tx, _event_rx) = crossbeam_channel::unbounded();
        let event_loop = EventLoop::new(
            core.clone(),
            ChannelListener::new(event_tx),
            pty,
            false,
            false,
        )?;
        let sender = event_loop.channel();
        let join_handle = event_loop.spawn();

        Ok(Self {
            join_handle: Some(join_handle),
            sender,
        })
    }

    pub fn send_input(&self, bytes: &[u8]) {
        let _ = self.sender.send(Msg::Input(bytes.to_vec().into()));
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let _ = self.sender.send(Msg::Resize(alacritty_terminal::event::WindowSize {
            num_lines: rows,
            num_cols: cols,
            cell_width: 0,
            cell_height: 0,
        }));
    }

    pub fn shutdown(&self) {
        let _ = self.sender.send(Msg::Shutdown);
    }
}

/// An InputWriter that forwards bytes to a LocalPtySession.
pub struct PtyInputWriter {
    session: Arc<Mutex<Option<LocalPtySession>>>,
}

impl PtyInputWriter {
    pub fn new(session: Arc<Mutex<Option<LocalPtySession>>>) -> Self {
        Self { session }
    }
}

impl InputWriter for PtyInputWriter {
    fn write(&self, bytes: &[u8]) {
        if let Some(ref session) = *self.session.lock().unwrap() {
            session.send_input(bytes);
        }
    }

    fn resize(&self, cols: u16, rows: u16) {
        if let Some(ref session) = *self.session.lock().unwrap() {
            session.resize(cols, rows);
        }
    }
}

/// The main workspace view: tab bar + terminal area.
pub struct WorkspaceView {
    focus_handle: FocusHandle,
    terminal: Entity<TerminalView>,
    #[allow(dead_code)]
    pty_session: Arc<Mutex<Option<LocalPtySession>>>,
    tab_title: String,
    /// Split tree managing nested panes (FR-B02).
    split_tree: SplitTree,
    /// The terminal id of the currently focused leaf.
    focused_leaf: Option<uuid::Uuid>,
}

impl WorkspaceView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();

        // Create the terminal core.
        let scheme = ColorScheme::default();
        let size = TerminalSize { cols: 80, rows: 24 };
        let mut core = TerminalCore::with_history(size, &scheme, 10_000);

        // Spawn a local PTY session.
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".to_string());
        let term_handle = core.term_handle();

        let pty_session = LocalPtySession::spawn(&shell, vec![], 80, 24, term_handle)
            .ok()
            .map(|s| Arc::new(Mutex::new(Some(s))));

        // Create the input writer.
        let input_writer: Option<Arc<Mutex<dyn InputWriter>>> = pty_session.as_ref().map(|session| {
            let writer = PtyInputWriter::new(session.clone());
            Arc::new(Mutex::new(writer)) as Arc<Mutex<dyn InputWriter>>
        });

        let config = TerminalViewConfig::default();
        let terminal = cx.new(|cx| {
            let mut view = TerminalView::new(core, config, cx);
            if let Some(writer) = input_writer {
                view = view.with_input_writer(writer);
            }
            view
        });

        Self {
            focus_handle,
            terminal,
            pty_session: pty_session.unwrap_or_else(|| Arc::new(Mutex::new(None))),
            tab_title: "Terminal".to_string(),
            split_tree: SplitTree::new(),
            focused_leaf: None,
        }
    }

    pub fn new_tab(&mut self, cx: &mut Context<Self>) {
        // For now, just recreate the terminal (single-tab MVP).
        // Multi-tab support will be added in a future iteration.
        let scheme = ColorScheme::default();
        let size = TerminalSize { cols: 80, rows: 24 };
        let mut core = TerminalCore::with_history(size, &scheme, 10_000);
        let term_handle = core.term_handle();
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".to_string());

        let pty_session = LocalPtySession::spawn(&shell, vec![], 80, 24, term_handle)
            .ok()
            .map(|s| Arc::new(Mutex::new(Some(s))));

        let input_writer: Option<Arc<Mutex<dyn InputWriter>>> = pty_session.as_ref().map(|session| {
            let writer = PtyInputWriter::new(session.clone());
            Arc::new(Mutex::new(writer)) as Arc<Mutex<dyn InputWriter>>
        });

        let config = TerminalViewConfig::default();
        self.terminal = cx.new(|cx| {
            let mut view = TerminalView::new(core, config, cx);
            if let Some(writer) = input_writer {
                view = view.with_input_writer(writer);
            }
            view
        });
        self.pty_session = pty_session.unwrap_or_else(|| Arc::new(Mutex::new(None)));
        cx.notify();
    }

    /// Split the current view horizontally (side by side) (FR-B02).
    pub fn split_horizontal(&mut self, cx: &mut Context<Self>) {
        self.do_split(SplitDirection::Horizontal, cx);
    }

    /// Split the current view vertically (top/bottom) (FR-B02).
    pub fn split_vertical(&mut self, cx: &mut Context<Self>) {
        self.do_split(SplitDirection::Vertical, cx);
    }

    fn do_split(&mut self, direction: SplitDirection, cx: &mut Context<Self>) {
        // Initialize the split tree with the current terminal if empty.
        if self.split_tree.root().is_none() {
            let terminal_id = uuid::Uuid::new_v4();
            self.split_tree = SplitTree::with_terminal(terminal_id);
            self.focused_leaf = Some(terminal_id);
        }

        // Split the focused node (or root).
        let node_to_split = self.focused_leaf.unwrap_or_else(|| {
            self.split_tree
                .get_leaves()
                .first()
                .copied()
                .unwrap_or_default()
        });

        if let Some(new_branch_id) = self.split_tree.split_node(node_to_split, direction) {
            // The new branch contains a new leaf; focus it.
            let leaves = self.split_tree.get_leaves();
            if let Some(&last_leaf) = leaves.last() {
                self.focused_leaf = Some(last_leaf);
            }
            tracing::info!(
                "Split {:?}: new branch {}, focused leaf {:?}",
                direction,
                new_branch_id,
                self.focused_leaf
            );
            cx.notify();
        }
    }

    /// Close the currently focused split pane.
    pub fn close_pane(&mut self, cx: &mut Context<Self>) {
        if let Some(leaf) = self.focused_leaf {
            if self.split_tree.close_node(leaf) {
                // Focus another leaf.
                let leaves = self.split_tree.get_leaves();
                self.focused_leaf = leaves.first().copied();
                cx.notify();
            }
        }
    }

    /// Get the number of panes in the split tree.
    pub fn pane_count(&self) -> usize {
        if self.split_tree.root().is_none() {
            1
        } else {
            self.split_tree.get_leaves().len()
        }
    }
}

impl Focusable for WorkspaceView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for WorkspaceView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let focus_handle = self.focus_handle.clone();

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x1e1e1e))
            .track_focus(&focus_handle)
            // Tab bar
            .child(
                div()
                    .h(px(36.0))
                    .bg(rgb(0x2d2d30))
                    .flex()
                    .flex_row()
                    .items_center()
                    .px(px(8.0))
                    .border_b_1()
                    .border_color(rgb(0x3e3e42))
                    .child(
                        div()
                            .text_color(rgb(0x007acc))
                            .text_sm()
                            .font_weight(gpui::FontWeight::BOLD)
                            .child("⚡ Tabby-Rust")
                    )
                    .child(
                        div()
                            .flex_1()
                            .child(
                                div()
                                    .mx(px(8.0))
                                    .px(px(12.0))
                                    .py(px(4.0))
                                    .bg(rgb(0x1e1e1e))
                                    .rounded(px(4.0))
                                    .text_color(rgb(0xcccccc))
                                    .text_sm()
                                    .child(self.tab_title.clone())
                            )
                    )
                    .child(
                        div()
                            .id("new-tab-button")
                            .px(px(8.0))
                            .py(px(2.0))
                            .mx(px(4.0))
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .text_color(rgb(0xcccccc))
                            .text_sm()
                            .child("+ 新建标签")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.new_tab(cx);
                            }))
                    )
                    .child(
                        div()
                            .id("split-h-button")
                            .px(px(8.0))
                            .py(px(2.0))
                            .mx(px(2.0))
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .text_color(rgb(0xcccccc))
                            .text_sm()
                            .child("▢| 水平分屏")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.split_horizontal(cx);
                            }))
                    )
                    .child(
                        div()
                            .id("split-v-button")
                            .px(px(8.0))
                            .py(px(2.0))
                            .mx(px(2.0))
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .text_color(rgb(0xcccccc))
                            .text_sm()
                            .child("▢ 垂直分屏")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.split_vertical(cx);
                            }))
                    )
                    .child(
                        div()
                            .text_color(rgb(0x858585))
                            .text_xs()
                            .child(format!("v{}", env!("CARGO_PKG_VERSION")))
                    ),
            )
            // Terminal area
            .child(
                div()
                    .flex_1()
                    .child(self.terminal.clone())
            )
    }
}