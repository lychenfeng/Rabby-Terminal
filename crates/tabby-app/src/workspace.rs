use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::Term;
use alacritty_terminal::tty;
use gpui_kit::{
    div, prelude::*, px, AnyElement, App, AppContext, ClickEvent, Context, Entity, FocusHandle,
    Focusable, InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Task, Window,
};
use std::sync::{Arc, Mutex};
use tabby_core::profile::{Profile, ProfileOptions};
use tabby_core::split::{SplitDirection, SplitTree};
use tabby_core::t;
use tabby_local::ShellDetector;
use tabby_terminal::color::ColorScheme;
use tabby_terminal::terminal::TerminalSize;
use tabby_terminal::view::{InputWriter, TerminalView, TerminalViewConfig};
use tabby_terminal::vterm::{ChannelListener, CursorShapeKind, TerminalCore};
use tokio::sync::mpsc::UnboundedSender;
use uuid::Uuid;

use crate::home::HomeView;
use crate::session::{self, SshCommand, SshLaunchConfig};
use crate::settings::{SettingsEvent, SettingsView};
use crate::sftp_session::{self, SftpCommand, SftpRefresh, SftpResponse};
use crate::sftp_view::SftpView;
use crate::theme::Palette;

/// A local PTY session backed by alacritty_terminal's EventLoop.
pub struct LocalPtySession {
    #[allow(dead_code)]
    join_handle: Option<
        std::thread::JoinHandle<(
            alacritty_terminal::event_loop::EventLoop<tty::Pty, ChannelListener>,
            alacritty_terminal::event_loop::State,
        )>,
    >,
    sender: EventLoopSender,
}

impl LocalPtySession {
    /// Spawn a local shell in a PTY, feeding a shared TerminalCore.
    ///
    /// Returns the session together with the event receiver of the event
    /// loop's proxy, so callers can be notified when the grid changes.
    pub fn spawn(
        shell: &str,
        args: Vec<String>,
        cols: u16,
        rows: u16,
        core: Arc<FairMutex<Term<ChannelListener>>>,
    ) -> anyhow::Result<(
        Self,
        crossbeam_channel::Receiver<alacritty_terminal::event::Event>,
    )> {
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
        let (event_tx, event_rx) = crossbeam_channel::unbounded();
        let event_loop = EventLoop::new(
            core.clone(),
            ChannelListener::new(event_tx),
            pty,
            false,
            false,
        )?;
        let sender = event_loop.channel();
        let join_handle = event_loop.spawn();

        Ok((
            Self {
                join_handle: Some(join_handle),
                sender,
            },
            event_rx,
        ))
    }

    pub fn send_input(&self, bytes: &[u8]) {
        let _ = self.sender.send(Msg::Input(bytes.to_vec().into()));
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let _ = self
            .sender
            .send(Msg::Resize(alacritty_terminal::event::WindowSize {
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

/// An InputWriter that forwards bytes to a background SSH session.
struct SshInputWriter {
    commands: UnboundedSender<SshCommand>,
}

impl InputWriter for SshInputWriter {
    fn write(&self, bytes: &[u8]) {
        let _ = self.commands.send(SshCommand::Input(bytes.to_vec()));
    }

    fn resize(&self, cols: u16, rows: u16) {
        let _ = self.commands.send(SshCommand::Resize { cols, rows });
    }
}

/// The backing session of a terminal tab.
enum TabSession {
    Local {
        session: Arc<Mutex<Option<LocalPtySession>>>,
    },
    Ssh {
        commands: UnboundedSender<SshCommand>,
    },
    Sftp {
        commands: UnboundedSender<SftpCommand>,
    },
    /// A terminal showing a static message (e.g. errors or unsupported types).
    None,
}

impl TabSession {
    fn shutdown(&self) {
        match self {
            TabSession::Local { session } => {
                if let Some(session) = session.lock().unwrap().take() {
                    session.shutdown();
                }
            }
            TabSession::Ssh { commands } => {
                let _ = commands.send(SshCommand::Shutdown);
            }
            TabSession::Sftp { commands } => {
                let _ = commands.send(SftpCommand::Shutdown);
            }
            TabSession::None => {}
        }
    }
}

enum TabContent {
    Terminal(Entity<TerminalView>),
    Sftp(Entity<SftpView>),
}

struct TabEntry {
    id: Uuid,
    title: SharedString,
    content: TabContent,
    session: TabSession,
    /// Resolved SSH profile for SSH terminal tabs (used by the tab menu to open SFTP).
    ssh_profile: Option<Profile>,
    /// Keeps the output-forwarding task alive for as long as the tab exists.
    _output_task: Option<Task<()>>,
}

/// Open dropdown menu state for the tab bar "⋯" button.
struct TabMenuState {
    tab_id: Uuid,
    position: gpui_kit::Point<gpui_kit::Pixels>,
}

/// Which tab is currently shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveTab {
    Home,
    Tab(Uuid),
}

/// Map the generic "Monospace" option to a real platform font family.
fn resolve_monospace_font(family: &str) -> SharedString {
    if family.eq_ignore_ascii_case("monospace") {
        #[cfg(target_os = "macos")]
        {
            return SharedString::new_static("Menlo");
        }
        #[cfg(target_os = "windows")]
        {
            return SharedString::new_static("Consolas");
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            return SharedString::new_static("DejaVu Sans Mono");
        }
    }
    SharedString::new(family.to_string())
}

/// The main workspace view: a pinned Home tab, terminal tabs, and content area.
pub struct WorkspaceView {
    focus_handle: FocusHandle,
    home: Entity<HomeView>,
    settings: Entity<SettingsView>,
    show_settings: bool,
    tabs: Vec<TabEntry>,
    active: ActiveTab,
    /// Split tree managing nested panes (FR-B02).
    split_tree: SplitTree,
    /// The terminal id of the currently focused leaf.
    focused_leaf: Option<Uuid>,
    /// Tab bar "⋯" dropdown menu.
    tab_menu: Option<TabMenuState>,
    _subscriptions: Vec<Subscription>,
}

impl WorkspaceView {
    /// Create a workspace starting on the pinned Home tab.
    pub fn new(
        home: Entity<HomeView>,
        settings: Entity<SettingsView>,
        cx: &mut Context<Self>,
    ) -> Self {
        let settings_subscription =
            cx.subscribe(&settings, |this, _settings, event: &SettingsEvent, cx| {
                if matches!(event, SettingsEvent::Close) {
                    this.show_settings = false;
                    cx.notify();
                }
            });
        Self {
            focus_handle: cx.focus_handle(),
            home,
            settings,
            show_settings: false,
            tabs: Vec::new(),
            active: ActiveTab::Home,
            split_tree: SplitTree::new(),
            focused_leaf: None,
            tab_menu: None,
            _subscriptions: vec![settings_subscription],
        }
    }

    /// Show the settings view inside the Home tab.
    pub fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.active = ActiveTab::Home;
        self.show_settings = true;
        self.tab_menu = None;
        cx.notify();
    }

    pub fn tab_count(&self) -> usize {
        self.tabs.len()
    }

    /// Build the terminal view configuration from the current terminal settings.
    fn terminal_view_config(&self, cx: &App) -> TerminalViewConfig {
        let terminal = self.settings.read(cx).settings().terminal.clone();
        TerminalViewConfig {
            font_family: resolve_monospace_font(&terminal.font_family),
            font_size: terminal.font_size,
            line_height: terminal.line_height,
            padding: 4.0,
            cursor_shape: match terminal.cursor_shape.as_str() {
                "underline" => CursorShapeKind::Underline,
                "bar" => CursorShapeKind::Beam,
                _ => CursorShapeKind::Block,
            },
            cursor_blink: terminal.cursor_blink,
            scrollback_lines: terminal.scrollback_lines,
        }
    }

    fn terminal_color_scheme(&self, cx: &App) -> ColorScheme {
        let name = self
            .settings
            .read(cx)
            .settings()
            .terminal
            .color_scheme
            .clone();
        ColorScheme::from_preset(&name).unwrap_or_default()
    }

    /// Apply terminal settings (and theme/layout changes) to all open tabs.
    pub fn apply_settings(&mut self, cx: &mut Context<Self>) {
        let config = self.terminal_view_config(cx);
        let scheme = self.terminal_color_scheme(cx);
        let history = config.scrollback_lines;
        for tab in &self.tabs {
            match &tab.content {
                TabContent::Terminal(view) => {
                    view.update(cx, |view, cx| {
                        view.set_config(config.clone(), cx);
                        view.core_mut().set_color_scheme(scheme.clone());
                        view.core_mut().set_scrollback(history);
                        cx.notify();
                    });
                }
                TabContent::Sftp(view) => {
                    view.update(cx, |_, cx| cx.notify());
                }
            }
        }
        cx.notify();
    }

    /// Open a new tab for the given connection profile and make it active.
    pub fn open_profile(&mut self, profile: &Profile, cx: &mut Context<Self>) {
        let title = profile.name.clone();
        let tab = match &profile.options {
            ProfileOptions::Local { command } => self.build_local_tab(title, command.clone(), cx),
            ProfileOptions::Ssh(_) => self.build_ssh_tab(profile, title, cx),
            ProfileOptions::Serial(serial) => self.build_message_tab(
                title,
                t!(
                    "workspace.notice.serial_unsupported",
                    port = serial.port,
                    baud = serial.baud_rate
                ),
                cx,
            ),
            ProfileOptions::Telnet(telnet) => self.build_message_tab(
                title,
                t!(
                    "workspace.notice.telnet_unsupported",
                    host = telnet.host,
                    port = telnet.port.unwrap_or(23)
                ),
                cx,
            ),
        };
        self.push_tab(tab, cx);
    }

    /// Open a new SFTP browser tab for the given SSH profile.
    pub fn open_sftp_profile(&mut self, profile: &Profile, cx: &mut Context<Self>) {
        let tab = self.build_sftp_tab(profile, cx);
        self.push_tab(tab, cx);
    }

    /// Open a new local shell tab.
    pub fn new_tab(&mut self, cx: &mut Context<Self>) {
        let tab = self.build_local_tab(t!("workspace.tab.local_terminal").to_string(), None, cx);
        self.push_tab(tab, cx);
    }

    fn push_tab(&mut self, tab: TabEntry, cx: &mut Context<Self>) {
        let id = tab.id;
        self.tabs.push(tab);
        self.active = ActiveTab::Tab(id);
        self.show_settings = false;
        self.tab_menu = None;
        cx.notify();
    }

    fn build_local_tab(
        &mut self,
        title: String,
        command: Option<String>,
        cx: &mut Context<Self>,
    ) -> TabEntry {
        let view_config = self.terminal_view_config(cx);
        let scheme = self.terminal_color_scheme(cx);
        let size = TerminalSize { cols: 80, rows: 24 };
        let core = TerminalCore::with_history(size, &scheme, view_config.scrollback_lines);
        let term_handle = core.term_handle();

        let (shell, args) = if let Some(command) = command.filter(|c| !c.trim().is_empty()) {
            #[cfg(target_os = "windows")]
            {
                ("cmd.exe".to_string(), vec!["/C".to_string(), command])
            }
            #[cfg(not(target_os = "windows"))]
            {
                ("/bin/sh".to_string(), vec!["-lc".to_string(), command])
            }
        } else {
            let shell = std::env::var("SHELL")
                .ok()
                .filter(|shell| !shell.is_empty())
                .or_else(|| ShellDetector::detect_default().map(|info| info.path))
                .unwrap_or_else(|| "/bin/zsh".to_string());
            (shell, Vec::new())
        };

        match LocalPtySession::spawn(&shell, args, 80, 24, term_handle) {
            Ok((session, wake_rx)) => {
                let session = Arc::new(Mutex::new(Some(session)));
                let writer: Arc<Mutex<dyn InputWriter>> =
                    Arc::new(Mutex::new(PtyInputWriter::new(session.clone())));

                let terminal =
                    cx.new(|cx| TerminalView::new(core, view_config, cx).with_input_writer(writer));

                // Bridge alacritty's crossbeam wakeup events to a tokio channel
                // polled by a GPUI foreground task.
                let (notify_tx, mut notify_rx) = tokio::sync::mpsc::unbounded_channel::<()>();
                let _ = std::thread::Builder::new()
                    .name("pty-wakeup".into())
                    .spawn(move || {
                        while wake_rx.recv().is_ok() {
                            if notify_tx.send(()).is_err() {
                                break;
                            }
                        }
                    });

                let terminal_weak = terminal.downgrade();
                let output_task = cx.spawn(async move |_this, cx| {
                    while notify_rx.recv().await.is_some() {
                        let updated = terminal_weak.update(cx, |view, cx| {
                            let _ = view.core_mut().drain_events();
                            cx.notify();
                        });
                        if updated.is_err() {
                            break;
                        }
                    }
                });

                TabEntry {
                    id: Uuid::new_v4(),
                    title: SharedString::new(title),
                    content: TabContent::Terminal(terminal),
                    session: TabSession::Local { session },
                    ssh_profile: None,
                    _output_task: Some(output_task),
                }
            }
            Err(error) => self.build_message_tab(
                title,
                t!(
                    "workspace.error.local_shell_failed",
                    error = format!("{error:#}")
                ),
                cx,
            ),
        }
    }

    fn build_ssh_tab(
        &mut self,
        profile: &Profile,
        title: String,
        cx: &mut Context<Self>,
    ) -> TabEntry {
        let Some(launch) = SshLaunchConfig::from_profile(profile) else {
            return self.build_message_tab(
                title,
                t!("workspace.error.invalid_ssh_config").to_string(),
                cx,
            );
        };

        let view_config = self.terminal_view_config(cx);
        let scheme = self.terminal_color_scheme(cx);
        let size = TerminalSize { cols: 80, rows: 24 };
        let mut core = TerminalCore::with_history(size, &scheme, view_config.scrollback_lines);
        let status = format!(
            "\x1b[38;5;244m{}\x1b[0m\r\n",
            t!(
                "workspace.ssh.connecting",
                user = launch.user,
                host = launch.host,
                port = launch.port
            )
        );
        core.input(status.as_bytes());

        let (command_tx, command_rx) = tokio::sync::mpsc::unbounded_channel::<SshCommand>();
        let (output_tx, mut output_rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
        let writer: Arc<Mutex<dyn InputWriter>> = Arc::new(Mutex::new(SshInputWriter {
            commands: command_tx.clone(),
        }));

        let terminal =
            cx.new(|cx| TerminalView::new(core, view_config, cx).with_input_writer(writer));

        let worker_output = output_tx.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("tabby-ssh".into())
            .spawn(move || session::run_ssh_session(launch, command_rx, output_tx))
        {
            let _ = worker_output.send(
                format!(
                    "\r\n\x1b[31m{}\x1b[0m\r\n",
                    t!("workspace.error.ssh_thread_failed", error = error)
                )
                .into_bytes(),
            );
        }

        let terminal_weak = terminal.downgrade();
        let output_task = cx.spawn(async move |_this, cx| {
            while let Some(bytes) = output_rx.recv().await {
                let updated = terminal_weak.update(cx, |view, cx| {
                    view.feed_input(&bytes, cx);
                });
                if updated.is_err() {
                    break;
                }
            }
        });

        TabEntry {
            id: Uuid::new_v4(),
            title: SharedString::new(title),
            content: TabContent::Terminal(terminal),
            session: TabSession::Ssh {
                commands: command_tx,
            },
            ssh_profile: Some(profile.clone()),
            _output_task: Some(output_task),
        }
    }

    fn build_sftp_tab(&mut self, profile: &Profile, cx: &mut Context<Self>) -> TabEntry {
        let Some(launch) = SshLaunchConfig::from_profile(profile) else {
            return self.build_message_tab(
                profile.name.clone(),
                t!("workspace.error.sftp_needs_ssh").to_string(),
                cx,
            );
        };
        let title = profile.name.clone();
        let host_label = format!("{}@{}:{}", launch.user, launch.host, launch.port);
        let (command_tx, command_rx) = tokio::sync::mpsc::unbounded_channel::<SftpCommand>();
        let (output_tx, mut output_rx) = tokio::sync::mpsc::unbounded_channel::<SftpResponse>();

        let sftp_view =
            cx.new(|cx| SftpView::new(title.clone(), host_label, command_tx.clone(), cx));
        sftp_view.update(cx, |view, cx| view.start(cx));

        let worker_output = output_tx.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("tabby-sftp".into())
            .spawn(move || sftp_session::run_sftp_session(launch, command_rx, output_tx))
        {
            let _ = worker_output.send(SftpResponse::Error {
                context: t!("workspace.error.sftp_thread_failed").to_string(),
                message: error.to_string(),
                refresh: SftpRefresh::None,
            });
        }

        let view_weak = sftp_view.downgrade();
        let output_task = cx.spawn(async move |_this, cx| {
            while let Some(response) = output_rx.recv().await {
                let updated = view_weak.update(cx, |view, cx| {
                    view.handle_response(response, cx);
                });
                if updated.is_err() {
                    break;
                }
            }
        });

        TabEntry {
            id: Uuid::new_v4(),
            title: SharedString::new(format!("SFTP · {title}")),
            content: TabContent::Sftp(sftp_view),
            session: TabSession::Sftp {
                commands: command_tx,
            },
            ssh_profile: None,
            _output_task: Some(output_task),
        }
    }

    fn build_message_tab(
        &mut self,
        title: String,
        message: String,
        cx: &mut Context<Self>,
    ) -> TabEntry {
        let view_config = self.terminal_view_config(cx);
        let scheme = self.terminal_color_scheme(cx);
        let size = TerminalSize { cols: 80, rows: 24 };
        let mut core = TerminalCore::with_history(size, &scheme, view_config.scrollback_lines);
        let text = format!("\x1b[33m{message}\x1b[0m\r\n");
        core.input(text.as_bytes());
        let terminal = cx.new(|cx| TerminalView::new(core, view_config, cx));
        TabEntry {
            id: Uuid::new_v4(),
            title: SharedString::new(title),
            content: TabContent::Terminal(terminal),
            session: TabSession::None,
            ssh_profile: None,
            _output_task: None,
        }
    }

    pub fn switch_to_home(&mut self, cx: &mut Context<Self>) {
        self.active = ActiveTab::Home;
        self.show_settings = false;
        self.tab_menu = None;
        cx.notify();
    }

    pub fn switch_tab(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if self.tabs.iter().any(|tab| tab.id == id) {
            self.active = ActiveTab::Tab(id);
            self.tab_menu = None;
            cx.notify();
        }
    }

    pub fn close_tab(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        let tab = self.tabs.remove(index);
        tab.session.shutdown();
        self.tab_menu = None;

        if self.active == ActiveTab::Tab(id) {
            self.active = if self.tabs.is_empty() {
                ActiveTab::Home
            } else {
                let neighbor = index.min(self.tabs.len() - 1);
                ActiveTab::Tab(self.tabs[neighbor].id)
            };
        }

        cx.notify();
    }

    /// Split the current view horizontally (side by side) (FR-B02).
    #[allow(dead_code)]
    pub fn split_horizontal(&mut self, cx: &mut Context<Self>) {
        self.do_split(SplitDirection::Horizontal, cx);
    }

    /// Split the current view vertically (top/bottom) (FR-B02).
    #[allow(dead_code)]
    pub fn split_vertical(&mut self, cx: &mut Context<Self>) {
        self.do_split(SplitDirection::Vertical, cx);
    }

    fn do_split(&mut self, direction: SplitDirection, cx: &mut Context<Self>) {
        if self.split_tree.root().is_none() {
            let terminal_id = uuid::Uuid::new_v4();
            self.split_tree = SplitTree::with_terminal(terminal_id);
            self.focused_leaf = Some(terminal_id);
        }

        let node_to_split = self.focused_leaf.unwrap_or_else(|| {
            self.split_tree
                .get_leaves()
                .first()
                .copied()
                .unwrap_or_default()
        });

        if let Some(new_branch_id) = self.split_tree.split_node(node_to_split, direction) {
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
    #[allow(dead_code)]
    pub fn close_pane(&mut self, cx: &mut Context<Self>) {
        if let Some(leaf) = self.focused_leaf {
            if self.split_tree.close_node(leaf) {
                let leaves = self.split_tree.get_leaves();
                self.focused_leaf = leaves.first().copied();
                cx.notify();
            }
        }
    }

    /// Get the number of panes in the split tree.
    #[allow(dead_code)]
    pub fn pane_count(&self) -> usize {
        if self.split_tree.root().is_none() {
            1
        } else {
            self.split_tree.get_leaves().len()
        }
    }

    fn render_tab_bar(&self, vertical: bool, bottom: bool, cx: &mut Context<Self>) -> AnyElement {
        let palette = Palette::current(cx);
        let home_active = self.active == ActiveTab::Home;
        let tabs: Vec<(Uuid, SharedString, bool, bool)> = self
            .tabs
            .iter()
            .map(|tab| {
                (
                    tab.id,
                    tab.title.clone(),
                    self.active == ActiveTab::Tab(tab.id),
                    tab.ssh_profile.is_some(),
                )
            })
            .collect();

        let tab_list = div()
            .id("workspace-tab-list")
            .when(vertical, |el| {
                el.w_full()
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
            })
            .when(!vertical, |el| {
                el.flex()
                    .flex_row()
                    .items_center()
                    .gap(px(2.0))
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
            })
            .child(
                div()
                    .id("home-tab")
                    .when(vertical, |el| el.w_full())
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(10.0))
                    .py(px(5.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .bg(if home_active {
                        palette.background
                    } else {
                        palette.tab_inactive
                    })
                    .text_color(if home_active {
                        palette.text_strong
                    } else {
                        palette.text_inactive_tab
                    })
                    .text_sm()
                    .hover(|style| style.bg(palette.hover))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.switch_to_home(cx);
                    }))
                    .child(t!("workspace.tab.home")),
            )
            .children(tabs.into_iter().map(|(id, title, is_active, can_sftp)| {
                div()
                    .id(SharedString::new(format!("tab-{id}")))
                    .when(vertical, |el| el.w_full().justify_between())
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(10.0))
                    .py(px(5.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .bg(if is_active {
                        palette.background
                    } else {
                        palette.tab_inactive
                    })
                    .text_color(if is_active {
                        palette.text_strong
                    } else {
                        palette.text_inactive_tab
                    })
                    .text_sm()
                    .hover(|style| style.bg(palette.hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.switch_tab(id, cx);
                    }))
                    .child(
                        div()
                            .when(vertical, |el| el.flex_1())
                            .overflow_hidden()
                            .child(title),
                    )
                    .when(can_sftp, |el| {
                        el.child(
                            div()
                                .id(SharedString::new(format!("tab-menu-{id}")))
                                .px(px(4.0))
                                .rounded(px(3.0))
                                .cursor_pointer()
                                .text_color(palette.text_muted)
                                .hover(|style| {
                                    style.bg(palette.hover).text_color(palette.text_strong)
                                })
                                .child("⋯")
                                .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.toggle_tab_menu(id, event.position(), cx);
                                })),
                        )
                    })
                    .child(
                        div()
                            .id(SharedString::new(format!("tab-close-{id}")))
                            .px(px(4.0))
                            .rounded(px(3.0))
                            .cursor_pointer()
                            .text_color(palette.text_muted)
                            .hover(|style| {
                                style.bg(palette.danger_bg).text_color(palette.text_strong)
                            })
                            .child("×")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.close_tab(id, cx);
                            })),
                    )
            }));

        div()
            .when(vertical, |el| {
                el.w(px(190.0))
                    .h_full()
                    .flex_none()
                    .flex_col()
                    .p(px(6.0))
                    .gap(px(4.0))
                    .border_r_1()
            })
            .when(!vertical, |el| {
                el.h(px(36.0))
                    .flex_none()
                    .flex_row()
                    .items_center()
                    .px(px(8.0))
                    .gap(px(4.0))
            })
            .when(!vertical && !bottom, |el| el.border_b_1())
            .when(!vertical && bottom, |el| el.border_t_1())
            .bg(palette.panel)
            .border_color(palette.border)
            .flex()
            .child(
                div()
                    .text_color(palette.accent)
                    .text_sm()
                    .font_weight(gpui_kit::FontWeight::BOLD)
                    .mx(px(4.0))
                    .when(vertical, |el| el.mb(px(4.0)))
                    .child("⚡ Tabby-Rust"),
            )
            .child(tab_list)
            .child(
                div()
                    .id("new-tab-button")
                    .when(vertical, |el| el.w_full())
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .text_color(palette.text_secondary)
                    .text_sm()
                    .hover(|style| style.bg(palette.hover))
                    .child(t!("workspace.tab.new"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.new_tab(cx);
                    })),
            )
            .child(
                div()
                    .text_color(palette.text_dim)
                    .text_xs()
                    .ml(px(4.0))
                    .child(format!("v{}", env!("CARGO_PKG_VERSION"))),
            )
            .into_any_element()
    }

    fn toggle_tab_menu(
        &mut self,
        tab_id: Uuid,
        position: gpui_kit::Point<gpui_kit::Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self
            .tab_menu
            .as_ref()
            .is_some_and(|menu| menu.tab_id == tab_id)
        {
            self.tab_menu = None;
        } else {
            self.tab_menu = Some(TabMenuState { tab_id, position });
        }
        cx.notify();
    }

    fn render_tab_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = Palette::current(cx);
        let Some(menu) = self.tab_menu.as_ref() else {
            return div().into_any_element();
        };
        let Some(profile) = self
            .tabs
            .iter()
            .find(|tab| tab.id == menu.tab_id)
            .and_then(|tab| tab.ssh_profile.clone())
        else {
            return div().into_any_element();
        };
        let left = {
            let x = menu.position.x - px(140.0);
            if x < px(8.0) {
                px(8.0)
            } else {
                x
            }
        };
        div()
            .absolute()
            .left(left)
            .top(menu.position.y + px(4.0))
            .w(px(150.0))
            .bg(palette.panel)
            .rounded(px(6.0))
            .border_1()
            .border_color(palette.border)
            .flex()
            .flex_col()
            .py(px(4.0))
            .shadow_lg()
            .child(
                div()
                    .id("tab-menu-sftp")
                    .px(px(12.0))
                    .py(px(6.0))
                    .cursor_pointer()
                    .text_color(palette.text_secondary)
                    .text_sm()
                    .hover(|style| style.bg(palette.accent).text_color(palette.on_accent))
                    .child("SFTP")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.tab_menu = None;
                        this.open_sftp_profile(&profile, cx);
                    })),
            )
            .into_any_element()
    }
}

impl Focusable for WorkspaceView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for WorkspaceView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::current(cx);
        let focus_handle = self.focus_handle.clone();
        let appearance = self.settings.read(cx).settings().appearance.clone();
        let show_tab_bar = appearance.show_tab_bar;
        let tab_position = appearance.tab_position.clone();
        let vertical = tab_position == "left" || tab_position == "right";
        let bottom = tab_position == "bottom";

        let content: AnyElement = match self.active {
            ActiveTab::Home => {
                if self.show_settings {
                    self.settings.clone().into_any_element()
                } else {
                    self.home.clone().into_any_element()
                }
            }
            ActiveTab::Tab(active_id) => self
                .tabs
                .iter()
                .find(|tab| tab.id == active_id)
                .map(|tab| match &tab.content {
                    TabContent::Terminal(terminal) => terminal.clone().into_any_element(),
                    TabContent::Sftp(sftp) => sftp.clone().into_any_element(),
                })
                .unwrap_or_else(|| self.home.clone().into_any_element()),
        };

        let content = div().flex_1().min_w(px(0.0)).min_h(px(0.0)).child(content);

        let mut root = div()
            .size_full()
            .relative()
            .bg(palette.background)
            .track_focus(&focus_handle);
        if show_tab_bar {
            let tab_bar = self.render_tab_bar(vertical, bottom, cx);
            match tab_position.as_str() {
                "left" => {
                    root = root.flex().flex_row().child(tab_bar).child(content);
                }
                "right" => {
                    root = root.flex().flex_row().child(content).child(tab_bar);
                }
                "bottom" => {
                    root = root.flex().flex_col().child(content).child(tab_bar);
                }
                _ => {
                    root = root.flex().flex_col().child(tab_bar).child(content);
                }
            }
        } else {
            root = root.flex().flex_col().child(content);
        }
        root.child(self.render_tab_menu(cx))
    }
}
