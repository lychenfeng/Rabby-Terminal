use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::Term;
use alacritty_terminal::tty;
use gpui::{
    prelude::*, div, px, rgb, AnyElement, App, AppContext, ClickEvent, Context, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Task, Window,
};
use std::sync::{Arc, Mutex};
use tabby_core::profile::{Profile, ProfileOptions};
use tabby_core::split::{SplitDirection, SplitTree};
use tabby_local::ShellDetector;
use tabby_terminal::color::ColorScheme;
use tabby_terminal::terminal::TerminalSize;
use tabby_terminal::view::{InputWriter, TerminalView, TerminalViewConfig};
use tabby_terminal::vterm::{ChannelListener, TerminalCore};
use tokio::sync::mpsc::UnboundedSender;
use uuid::Uuid;

use crate::home::HomeView;
use crate::session::{self, SshCommand, SshLaunchConfig};
use crate::settings::{SettingsEvent, SettingsView};
use crate::sftp_session::{self, SftpCommand, SftpRefresh, SftpResponse};
use crate::sftp_view::SftpView;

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
    x: gpui::Pixels,
}

/// Which tab is currently shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveTab {
    Home,
    Tab(Uuid),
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

    /// Open a new tab for the given connection profile and make it active.
    pub fn open_profile(&mut self, profile: &Profile, cx: &mut Context<Self>) {
        let title = profile.name.clone();
        let tab = match &profile.options {
            ProfileOptions::Local { command } => self.build_local_tab(title, command.clone(), cx),
            ProfileOptions::Ssh(_) => self.build_ssh_tab(profile, title, cx),
            ProfileOptions::Serial(serial) => self.build_message_tab(
                title,
                format!(
                    "[提示] 暂不支持在应用中直接打开串口连接 {}（{} baud）。",
                    serial.port, serial.baud_rate
                ),
                cx,
            ),
            ProfileOptions::Telnet(telnet) => self.build_message_tab(
                title,
                format!(
                    "[提示] 暂不支持在应用中直接打开 Telnet 连接 {}:{}。",
                    telnet.host,
                    telnet.port.unwrap_or(23)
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
        let tab = self.build_local_tab("本地终端".to_string(), None, cx);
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
        let scheme = ColorScheme::default();
        let size = TerminalSize { cols: 80, rows: 24 };
        let core = TerminalCore::with_history(size, &scheme, 10_000);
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

                let terminal = cx.new(|cx| {
                    TerminalView::new(core, TerminalViewConfig::default(), cx)
                        .with_input_writer(writer)
                });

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
            Err(error) => {
                self.build_message_tab(title, format!("启动本地 shell 失败: {error:#}"), cx)
            }
        }
    }

    fn build_ssh_tab(
        &mut self,
        profile: &Profile,
        title: String,
        cx: &mut Context<Self>,
    ) -> TabEntry {
        let Some(launch) = SshLaunchConfig::from_profile(profile) else {
            return self.build_message_tab(title, "无效的 SSH 配置".to_string(), cx);
        };

        let scheme = ColorScheme::default();
        let size = TerminalSize { cols: 80, rows: 24 };
        let mut core = TerminalCore::with_history(size, &scheme, 10_000);
        let status = format!(
            "\x1b[38;5;244m正在连接 {}@{}:{} ...\x1b[0m\r\n",
            launch.user, launch.host, launch.port
        );
        core.input(status.as_bytes());

        let (command_tx, command_rx) = tokio::sync::mpsc::unbounded_channel::<SshCommand>();
        let (output_tx, mut output_rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
        let writer: Arc<Mutex<dyn InputWriter>> = Arc::new(Mutex::new(SshInputWriter {
            commands: command_tx.clone(),
        }));

        let terminal = cx.new(|cx| {
            TerminalView::new(core, TerminalViewConfig::default(), cx).with_input_writer(writer)
        });

        let worker_output = output_tx.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("tabby-ssh".into())
            .spawn(move || session::run_ssh_session(launch, command_rx, output_tx))
        {
            let _ = worker_output.send(
                format!("\r\n\x1b[31m[SSH] 无法启动 SSH 线程: {error}\x1b[0m\r\n").into_bytes(),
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
                "只有 SSH 连接支持 SFTP".to_string(),
                cx,
            );
        };
        let title = profile.name.clone();
        let host_label = format!("{}@{}:{}", launch.user, launch.host, launch.port);
        let (command_tx, command_rx) = tokio::sync::mpsc::unbounded_channel::<SftpCommand>();
        let (output_tx, mut output_rx) =
            tokio::sync::mpsc::unbounded_channel::<SftpResponse>();

        let sftp_view = cx.new(|cx| {
            SftpView::new(title.clone(), host_label, command_tx.clone(), cx)
        });
        sftp_view.update(cx, |view, cx| view.start(cx));

        let worker_output = output_tx.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("tabby-sftp".into())
            .spawn(move || sftp_session::run_sftp_session(launch, command_rx, output_tx))
        {
            let _ = worker_output.send(SftpResponse::Error {
                context: "无法启动 SFTP 线程".to_string(),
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
        let scheme = ColorScheme::default();
        let size = TerminalSize { cols: 80, rows: 24 };
        let mut core = TerminalCore::with_history(size, &scheme, 10_000);
        let text = format!("\x1b[33m{message}\x1b[0m\r\n");
        core.input(text.as_bytes());
        let terminal = cx.new(|cx| TerminalView::new(core, TerminalViewConfig::default(), cx));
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

    fn render_tab_bar(&self, cx: &mut Context<Self>) -> AnyElement {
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

        div()
            .h(px(36.0))
            .flex_none()
            .bg(rgb(0x2d2d30))
            .flex()
            .flex_row()
            .items_center()
            .px(px(8.0))
            .gap(px(4.0))
            .border_b_1()
            .border_color(rgb(0x3e3e42))
            .child(
                div()
                    .text_color(rgb(0x007acc))
                    .text_sm()
                    .font_weight(gpui::FontWeight::BOLD)
                    .mx(px(4.0))
                    .child("⚡ Tabby-Rust"),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(2.0))
                    .flex_1()
                    .overflow_hidden()
                    .child(
                        div()
                            .id("home-tab")
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .bg(if home_active {
                                rgb(0x1e1e1e)
                            } else {
                                rgb(0x333337)
                            })
                            .text_color(if home_active {
                                rgb(0xffffff)
                            } else {
                                rgb(0xb0b0b0)
                            })
                            .text_sm()
                            .hover(|style| style.bg(rgb(0x3e3e42)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.switch_to_home(cx);
                            }))
                            .child("⌂ 首页"),
                    )
                    .children(tabs.into_iter().map(|(id, title, is_active, can_sftp)| {
                        div()
                            .id(SharedString::new(format!("tab-{id}")))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .bg(if is_active {
                                rgb(0x1e1e1e)
                            } else {
                                rgb(0x333337)
                            })
                            .text_color(if is_active {
                                rgb(0xffffff)
                            } else {
                                rgb(0xb0b0b0)
                            })
                            .text_sm()
                            .hover(|style| style.bg(rgb(0x3e3e42)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.switch_tab(id, cx);
                            }))
                            .child(title)
                            .when(can_sftp, |el| {
                                el.child(
                                    div()
                                        .id(SharedString::new(format!("tab-menu-{id}")))
                                        .px(px(4.0))
                                        .rounded(px(3.0))
                                        .cursor_pointer()
                                        .text_color(rgb(0x999999))
                                        .hover(|style| {
                                            style.bg(rgb(0x4a4a4e)).text_color(rgb(0xffffff))
                                        })
                                        .child("⋯")
                                        .on_click(cx.listener(
                                            move |this, event: &ClickEvent, _, cx| {
                                                cx.stop_propagation();
                                                this.toggle_tab_menu(id, event.position().x, cx);
                                            },
                                        )),
                                )
                            })
                            .child(
                                div()
                                    .id(SharedString::new(format!("tab-close-{id}")))
                                    .px(px(4.0))
                                    .rounded(px(3.0))
                                    .cursor_pointer()
                                    .text_color(rgb(0x999999))
                                    .hover(|style| {
                                        style.bg(rgb(0x5a1d1d)).text_color(rgb(0xffffff))
                                    })
                                    .child("×")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.close_tab(id, cx);
                                    })),
                            )
                    })),
            )
            .child(
                div()
                    .id("new-tab-button")
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .text_color(rgb(0xcccccc))
                    .text_sm()
                    .hover(|style| style.bg(rgb(0x3e3e42)))
                    .child("+ 新建标签")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.new_tab(cx);
                    })),
            )
            .child(
                div()
                    .text_color(rgb(0x858585))
                    .text_xs()
                    .ml(px(4.0))
                    .child(format!("v{}", env!("CARGO_PKG_VERSION"))),
            )
            .into_any_element()
    }

    fn toggle_tab_menu(&mut self, tab_id: Uuid, click_x: gpui::Pixels, cx: &mut Context<Self>) {
        if self
            .tab_menu
            .as_ref()
            .is_some_and(|menu| menu.tab_id == tab_id)
        {
            self.tab_menu = None;
        } else {
            let x = click_x - px(140.0);
            let x = if x < px(8.0) { px(8.0) } else { x };
            self.tab_menu = Some(TabMenuState { tab_id, x });
        }
        cx.notify();
    }

    fn render_tab_menu(&self, cx: &mut Context<Self>) -> AnyElement {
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
        div()
            .absolute()
            .left(menu.x)
            .top(px(38.0))
            .w(px(150.0))
            .bg(rgb(0x2d2d30))
            .rounded(px(6.0))
            .border_1()
            .border_color(rgb(0x3e3e42))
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
                    .text_color(rgb(0xcccccc))
                    .text_sm()
                    .hover(|style| style.bg(rgb(0x007acc)))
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
        let focus_handle = self.focus_handle.clone();
        let tab_bar = self.render_tab_bar(cx);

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

        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(rgb(0x1e1e1e))
            .track_focus(&focus_handle)
            // Tab bar
            .child(tab_bar)
            // Content area
            .child(div().flex_1().min_h(px(0.0)).child(content))
            // Tab dropdown menu
            .child(self.render_tab_menu(cx))
    }
}
