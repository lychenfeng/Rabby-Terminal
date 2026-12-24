use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::Term;
use alacritty_terminal::tty;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonVariants},
    dialog::DialogFooter,
    h_flex, h_resizable,
    input::{Input, InputContentType, InputState},
    label::Label,
    menu::{DropdownMenu, PopupMenuItem},
    resizable_panel,
    scroll::ScrollableElement,
    status_bar::StatusBar,
    v_flex, ActiveTheme, Icon, InteractiveElementExt, Sizable, WindowExt,
};
use gpui_kit::{
    div, point, prelude::*, px, AnyElement, App, AppContext, Context, Entity, FocusHandle,
    Focusable, InteractiveElement, IntoElement, ParentElement, Pixels, Render, ScrollDelta,
    ScrollEvent, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Subscription,
    Task, Window,
};
use rabby_core::profile::{Profile, ProfileOptions};
use rabby_core::split::{SplitDirection, SplitTree};
use rabby_core::t;
use rabby_local::ShellDetector;
use rabby_terminal::color::ColorScheme;
use rabby_terminal::terminal::TerminalSize;
use rabby_terminal::view::{InputWriter, TerminalView, TerminalViewConfig};
use rabby_terminal::vterm::{ChannelListener, CursorShapeKind, TerminalCore};
use rabby_terminal::zmodem::{ZmodemEvent, ZmodemMonitor};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;
use uuid::Uuid;

use crate::about::{self, AboutView};
use crate::home::HomeView;
use crate::session::{self, SessionCommand, SessionOutput, SharedSshConnection, SshLaunchConfig};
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
        let options = tty::Options {
            shell: Some(tty::Shell::new(shell.to_string(), args)),
            drain_on_exit: false,
            ..Default::default()
        };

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

/// An InputWriter that forwards bytes to a background session worker.
struct ChannelInputWriter {
    commands: UnboundedSender<SessionCommand>,
}

impl InputWriter for ChannelInputWriter {
    fn write(&self, bytes: &[u8]) {
        let _ = self.commands.send(SessionCommand::Input(bytes.to_vec()));
    }

    fn resize(&self, cols: u16, rows: u16) {
        let _ = self.commands.send(SessionCommand::Resize { cols, rows });
    }
}

/// The backing session of a terminal tab.
enum TabSession {
    Local {
        session: Arc<Mutex<Option<LocalPtySession>>>,
    },
    Ssh {
        commands: UnboundedSender<SessionCommand>,
        /// Connection shared with any tabs cloned from this one.
        shared: Arc<SharedSshConnection>,
    },
    Serial {
        commands: UnboundedSender<SessionCommand>,
    },
    Telnet {
        commands: UnboundedSender<SessionCommand>,
    },
    Sftp {
        commands: UnboundedSender<SftpCommand>,
    },
    /// A terminal showing a static message (e.g. errors or unsupported types).
    None,
}

impl TabSession {
    fn kind(&self) -> &'static str {
        match self {
            TabSession::Local { .. } => "local",
            TabSession::Ssh { .. } => "ssh",
            TabSession::Serial { .. } => "serial",
            TabSession::Telnet { .. } => "telnet",
            TabSession::Sftp { .. } => "sftp",
            TabSession::None => "terminal",
        }
    }

    fn ssh_shared(&self) -> Option<&Arc<SharedSshConnection>> {
        match self {
            TabSession::Ssh { shared, .. } => Some(shared),
            _ => None,
        }
    }

    fn shutdown(&self) {
        match self {
            TabSession::Local { session } => {
                if let Some(session) = session.lock().unwrap().take() {
                    session.shutdown();
                }
            }
            TabSession::Ssh { commands, .. }
            | TabSession::Serial { commands }
            | TabSession::Telnet { commands } => {
                let _ = commands.send(SessionCommand::Shutdown);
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
    /// Profile this tab was opened from, if any; used to clone the tab.
    profile: Option<Profile>,
    /// Resolved SSH profile for SSH terminal tabs (used by the tab menu to open SFTP).
    ssh_profile: Option<Profile>,
    /// Launch config for SSH terminal tabs, used by MCP `run_command` to open
    /// exec channels against the same target.
    ssh_launch: Option<SshLaunchConfig>,
    /// Keeps the output-forwarding task alive for as long as the tab exists.
    _output_task: Option<Task<()>>,
}

/// Which tab is currently shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveTab {
    Home,
    Tab(Uuid),
}

fn parse_tab_id(id: &str) -> anyhow::Result<Uuid> {
    Uuid::parse_str(id.trim()).map_err(|_| anyhow::anyhow!("invalid tab id `{id}`"))
}

/// Quote a value for a POSIX shell single-quoted string.
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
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
    SharedString::new(family)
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
    /// Horizontal scroll position of the top/bottom tab strip.
    tab_scroll_horizontal: ScrollHandle,
    about: Entity<AboutView>,
    /// Current process memory usage in bytes, shown in the status bar.
    memory_usage_bytes: Option<u64>,
    /// Periodic task refreshing `memory_usage_bytes`.
    _memory_task: Option<Task<()>>,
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
        let home_subscription = cx.observe(&home, |_, _, cx| cx.notify());
        let memory_usage_bytes = crate::process_memory::current_process_memory();
        let memory_task = Self::spawn_memory_task(cx);
        Self {
            focus_handle: cx.focus_handle(),
            home,
            settings,
            show_settings: false,
            tabs: Vec::new(),
            active: ActiveTab::Home,
            split_tree: SplitTree::new(),
            focused_leaf: None,
            tab_scroll_horizontal: ScrollHandle::default(),
            about: cx.new(|_| AboutView::new()),
            memory_usage_bytes,
            _memory_task: Some(memory_task),
            _subscriptions: vec![settings_subscription, home_subscription],
        }
    }

    fn spawn_memory_task(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let bytes = cx
                .background_executor()
                .spawn(async { crate::process_memory::current_process_memory() })
                .await;
            let updated = this.update(cx, |view, cx| {
                if view.memory_usage_bytes != bytes {
                    view.memory_usage_bytes = bytes;
                    cx.notify();
                }
            });
            if updated.is_err() {
                break;
            }
        })
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> StatusBar {
        let mut bar = StatusBar::new();

        if let Some(status) = self.home.read(cx).sync_status().cloned() {
            let color = if status.is_error {
                cx.theme().danger
            } else if status.enabled {
                cx.theme().success
            } else {
                cx.theme().muted_foreground
            };

            let label = if status.enabled {
                t!("home.sync.enabled", message = status.message)
            } else {
                t!("home.sync.disabled", message = status.message)
            };

            bar = bar.left(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .relative()
                            .size(px(8.0))
                            .child(gpui_kit::component::badge::Badge::new().dot().color(color)),
                    )
                    .child(Label::new(label).text_xs().text_color(color)),
            );
        }

        if let Some(bytes) = self.memory_usage_bytes {
            bar = bar.right(
                Label::new(t!("home.status.memory", size = format_memory_size(bytes))).text_xs(),
            );
        }

        bar
    }

    /// Open the About dialog with app info, repository link, and update checks.
    pub fn open_about_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        about::open_about_dialog(self.about.clone(), window, cx);
    }

    /// Show the settings view inside the Home tab.
    pub fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.active = ActiveTab::Home;
        self.show_settings = true;
        cx.notify();
    }

    #[allow(dead_code)]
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

    /// Build an SSH launch config applying the current SSH settings.
    fn ssh_launch_config(&self, profile: &Profile, cx: &App) -> Option<SshLaunchConfig> {
        let ssh = self.settings.read(cx).settings().ssh.clone();
        SshLaunchConfig::from_profile_with_settings(profile, Some(&ssh))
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
    /// Returns the id of the newly opened tab.
    pub fn open_profile(&mut self, profile: &Profile, cx: &mut Context<Self>) -> Uuid {
        let title = profile.name.clone();
        let mut tab = match &profile.options {
            ProfileOptions::Local { command } => self.build_local_tab(title, command.clone(), cx),
            ProfileOptions::Ssh(_) => self.build_ssh_tab(profile, title, cx),
            ProfileOptions::Serial(_) => self.build_serial_tab(profile, title, cx),
            ProfileOptions::Telnet(_) => self.build_telnet_tab(profile, title, cx),
        };
        tab.profile = Some(profile.clone());
        self.push_tab(tab, cx)
    }

    /// Open a new SFTP browser tab for the given SSH profile.
    pub fn open_sftp_profile(&mut self, profile: &Profile, cx: &mut Context<Self>) {
        let mut tab = self.build_sftp_tab(profile, None, cx);
        tab.profile = Some(profile.clone());
        self.push_tab(tab, cx);
    }

    /// Open an SFTP tab from an existing SSH terminal tab, sharing its
    /// authenticated connection when available.
    pub(crate) fn open_sftp_from_tab(&mut self, tab_id: Uuid, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == tab_id) else {
            return;
        };
        let Some(profile) = tab.ssh_profile.clone() else {
            return;
        };
        let shared = tab.session.ssh_shared().cloned();
        let mut sftp_tab = self.build_sftp_tab(&profile, shared, cx);
        sftp_tab.profile = Some(profile);
        self.push_tab(sftp_tab, cx);
    }

    /// Open a new local shell tab. Returns the id of the newly opened tab.
    pub fn new_tab(&mut self, cx: &mut Context<Self>) -> Uuid {
        let tab = self.build_local_tab(t!("workspace.tab.local_terminal").to_string(), None, cx);
        self.push_tab(tab, cx)
    }

    /// Open a local terminal tab already positioned in `path`.
    pub(crate) fn open_local_terminal_at(
        &mut self,
        path: &std::path::Path,
        cx: &mut Context<Self>,
    ) {
        let quoted = shell_quote(&path.display().to_string());
        #[cfg(target_os = "windows")]
        let command = format!("cd /d {quoted} && cmd");
        #[cfg(not(target_os = "windows"))]
        let command = format!("cd {quoted} && exec \"${{SHELL:-/bin/sh}}\"");
        let title = t!("workspace.tab.local_terminal").to_string();
        let tab = self.build_local_tab(title, Some(command), cx);
        self.push_tab(tab, cx);
    }

    /// Open an SSH terminal tab for `profile` and change into `dir` once the
    /// remote shell is ready.
    pub(crate) fn open_ssh_terminal_at(
        &mut self,
        profile: &Profile,
        dir: &str,
        cx: &mut Context<Self>,
    ) {
        let title = profile.name.clone();
        let mut tab = self.build_ssh_tab(profile, title, cx);
        tab.profile = Some(profile.clone());
        if let TabSession::Ssh { commands, .. } = &tab.session {
            let command = format!("cd {}\n", shell_quote(dir));
            let _ = commands.send(SessionCommand::Input(command.into_bytes()));
        }
        self.push_tab(tab, cx);
    }

    /// Duplicate a tab. SSH tabs reuse the source tab's authenticated
    /// connection and only open a new shell channel; other tabs reopen from
    /// the same profile. Returns the new tab's id.
    pub fn clone_tab(&mut self, id: Uuid, cx: &mut Context<Self>) -> Option<Uuid> {
        let tab = self.tabs.iter().find(|tab| tab.id == id)?;
        let is_sftp = matches!(tab.content, TabContent::Sftp(_));
        let profile = tab.profile.clone();
        let title = tab.title.to_string();
        let shared = tab.session.ssh_shared().cloned();
        let cloned_profile = profile.clone();

        let mut cloned = match (profile, shared, is_sftp) {
            (Some(profile), Some(shared), false) => {
                self.build_ssh_tab_reusing(&profile, title, shared, cx)
            }
            (Some(profile), _, true) => self.build_sftp_tab(&profile, None, cx),
            (Some(profile), _, false) => {
                let name = profile.name.clone();
                match &profile.options {
                    ProfileOptions::Local { command } => {
                        self.build_local_tab(name, command.clone(), cx)
                    }
                    ProfileOptions::Ssh(_) => self.build_ssh_tab(&profile, name, cx),
                    ProfileOptions::Serial(_) => self.build_serial_tab(&profile, name, cx),
                    ProfileOptions::Telnet(_) => self.build_telnet_tab(&profile, name, cx),
                }
            }
            (None, _, false) => self.build_local_tab(title, None, cx),
            (None, _, true) => return None,
        };
        cloned.profile = cloned_profile;
        Some(self.push_tab(cloned, cx))
    }

    fn push_tab(&mut self, tab: TabEntry, cx: &mut Context<Self>) -> Uuid {
        let id = tab.id;
        self.tabs.push(tab);
        self.active = ActiveTab::Tab(id);
        self.show_settings = false;
        let tab_position = self
            .settings
            .read(cx)
            .settings()
            .appearance
            .tab_position
            .clone();
        if tab_position == "top" || tab_position == "bottom" {
            self.tab_scroll_horizontal
                .scroll_to_item(self.tabs.len().saturating_sub(1));
        }
        self.focus_tab_content(id, cx);
        cx.notify();
        id
    }

    /// Focus the content view of `tab_id` when it is the active tab, so
    /// keyboard input reaches the session without an extra click.
    fn focus_tab_content(&self, tab_id: Uuid, cx: &mut Context<Self>) {
        if self.active != ActiveTab::Tab(tab_id) {
            return;
        }
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == tab_id) else {
            return;
        };
        match &tab.content {
            TabContent::Terminal(terminal) => {
                let terminal = terminal.clone();
                cx.with_window(cx.entity_id(), move |window, cx| {
                    terminal.update(cx, |view, cx| view.focus(window, cx));
                });
            }
            TabContent::Sftp(sftp) => {
                let sftp = sftp.clone();
                cx.with_window(cx.entity_id(), move |window, cx| {
                    sftp.update(cx, |view, cx| view.focus(window, cx));
                });
            }
        }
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

        let tab_id = Uuid::new_v4();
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
                let output_task = cx.spawn(async move |this, cx| {
                    while notify_rx.recv().await.is_some() {
                        let updated = terminal_weak.update(cx, |view, cx| {
                            let _ = view.core_mut().drain_events();
                            let title = view.core().title().map(str::to_string);
                            cx.notify();
                            title
                        });
                        match updated {
                            Ok(Some(title)) => {
                                let _ = this
                                    .update(cx, |this, cx| this.set_tab_title(tab_id, title, cx));
                            }
                            Ok(None) => {}
                            Err(_) => break,
                        }
                    }
                });

                TabEntry {
                    id: tab_id,
                    title: SharedString::new(title),
                    content: TabContent::Terminal(terminal),
                    session: TabSession::Local { session },
                    profile: None,
                    ssh_profile: None,
                    ssh_launch: None,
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
        self.build_ssh_tab_with_connection(profile, title, None, cx)
    }

    /// Clone an SSH tab on the same authenticated connection, opening only a
    /// new shell channel instead of reconnecting.
    fn build_ssh_tab_reusing(
        &mut self,
        profile: &Profile,
        title: String,
        shared: Arc<SharedSshConnection>,
        cx: &mut Context<Self>,
    ) -> TabEntry {
        self.build_ssh_tab_with_connection(profile, title, Some(shared), cx)
    }

    fn build_ssh_tab_with_connection(
        &mut self,
        profile: &Profile,
        title: String,
        shared: Option<Arc<SharedSshConnection>>,
        cx: &mut Context<Self>,
    ) -> TabEntry {
        let Some(launch) = self.ssh_launch_config(profile, cx) else {
            return self.build_message_tab(
                title,
                t!("workspace.error.invalid_ssh_config").to_string(),
                cx,
            );
        };
        let reuse_only = shared.is_some();
        let shared = shared.unwrap_or_else(|| Arc::new(SharedSshConnection::new()));

        let view_config = self.terminal_view_config(cx);
        let scheme = self.terminal_color_scheme(cx);
        let size = TerminalSize { cols: 80, rows: 24 };
        let mut core = TerminalCore::with_history(size, &scheme, view_config.scrollback_lines);
        let status = format!(
            "\x1b[38;5;244m{}\x1b[0m\r\n",
            if reuse_only {
                t!(
                    "workspace.ssh.reusing",
                    user = launch.user,
                    host = launch.host,
                    port = launch.port
                )
            } else {
                t!(
                    "workspace.ssh.connecting",
                    user = launch.user,
                    host = launch.host,
                    port = launch.port
                )
            }
        );
        core.input(status.as_bytes());

        let tab_id = Uuid::new_v4();
        let (command_tx, command_rx) = tokio::sync::mpsc::unbounded_channel::<SessionCommand>();
        let (output_tx, output_rx) = tokio::sync::mpsc::unbounded_channel::<SessionOutput>();
        let writer: Arc<Mutex<dyn InputWriter>> = Arc::new(Mutex::new(ChannelInputWriter {
            commands: command_tx.clone(),
        }));

        let terminal =
            cx.new(|cx| TerminalView::new(core, view_config, cx).with_input_writer(writer));

        let worker_output = output_tx.clone();
        let worker_launch = launch.clone();
        let worker_shared = shared.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("rabby-ssh".into())
            .spawn(move || {
                session::run_ssh_session(
                    worker_launch,
                    worker_shared,
                    reuse_only,
                    command_rx,
                    output_tx,
                )
            })
        {
            let message = t!("workspace.error.ssh_thread_failed", error = error);
            if !reuse_only {
                shared.fail(message.to_string());
            }
            let _ = worker_output.send(SessionOutput::Data(
                format!("\r\n\x1b[31m{message}\x1b[0m\r\n").into_bytes(),
            ));
        }

        let output_task = Self::spawn_ssh_output_task(
            &terminal,
            output_rx,
            command_tx.clone(),
            launch.clone(),
            tab_id,
            cx,
        );

        TabEntry {
            id: tab_id,
            title: SharedString::new(title),
            content: TabContent::Terminal(terminal),
            session: TabSession::Ssh {
                commands: command_tx,
                shared,
            },
            profile: Some(profile.clone()),
            ssh_profile: Some(profile.clone()),
            ssh_launch: Some(launch.clone()),
            _output_task: Some(output_task),
        }
    }

    fn build_serial_tab(
        &mut self,
        profile: &Profile,
        title: String,
        cx: &mut Context<Self>,
    ) -> TabEntry {
        let Some(config) = session::serial_config_from_profile(profile) else {
            return self.build_message_tab(
                title,
                t!("workspace.error.invalid_serial_config").to_string(),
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
                "workspace.serial.connecting",
                port = config.port_name,
                baud = config.baud_rate
            )
        );
        core.input(status.as_bytes());

        let tab_id = Uuid::new_v4();
        let (command_tx, command_rx) = tokio::sync::mpsc::unbounded_channel::<SessionCommand>();
        let (output_tx, output_rx) = tokio::sync::mpsc::unbounded_channel::<SessionOutput>();
        let writer: Arc<Mutex<dyn InputWriter>> = Arc::new(Mutex::new(ChannelInputWriter {
            commands: command_tx.clone(),
        }));
        let terminal =
            cx.new(|cx| TerminalView::new(core, view_config, cx).with_input_writer(writer));

        let worker_output = output_tx.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("rabby-serial".into())
            .spawn(move || session::run_serial_session(config, command_rx, output_tx))
        {
            let _ = worker_output.send(SessionOutput::Data(
                format!(
                    "\r\n\x1b[31m{}\x1b[0m\r\n",
                    t!("workspace.error.serial_thread_failed", error = error)
                )
                .into_bytes(),
            ));
        }

        let output_task = Self::spawn_output_task(&terminal, output_rx, tab_id, cx);

        TabEntry {
            id: tab_id,
            title: SharedString::new(title),
            content: TabContent::Terminal(terminal),
            session: TabSession::Serial {
                commands: command_tx,
            },
            profile: None,
            ssh_profile: None,
            ssh_launch: None,
            _output_task: Some(output_task),
        }
    }

    fn build_telnet_tab(
        &mut self,
        profile: &Profile,
        title: String,
        cx: &mut Context<Self>,
    ) -> TabEntry {
        let Some(config) = session::telnet_config_from_profile(profile) else {
            return self.build_message_tab(
                title,
                t!("workspace.error.invalid_telnet_config").to_string(),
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
                "workspace.telnet.connecting",
                host = config.host,
                port = config.port
            )
        );
        core.input(status.as_bytes());

        let tab_id = Uuid::new_v4();
        let (command_tx, command_rx) = tokio::sync::mpsc::unbounded_channel::<SessionCommand>();
        let (output_tx, output_rx) = tokio::sync::mpsc::unbounded_channel::<SessionOutput>();
        let writer: Arc<Mutex<dyn InputWriter>> = Arc::new(Mutex::new(ChannelInputWriter {
            commands: command_tx.clone(),
        }));
        let terminal =
            cx.new(|cx| TerminalView::new(core, view_config, cx).with_input_writer(writer));

        let worker_output = output_tx.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("rabby-telnet".into())
            .spawn(move || session::run_telnet_session(config, command_rx, output_tx))
        {
            let _ = worker_output.send(SessionOutput::Data(
                format!(
                    "\r\n\x1b[31m{}\x1b[0m\r\n",
                    t!("workspace.error.telnet_thread_failed", error = error)
                )
                .into_bytes(),
            ));
        }

        let output_task = Self::spawn_output_task(&terminal, output_rx, tab_id, cx);

        TabEntry {
            id: tab_id,
            title: SharedString::new(title),
            content: TabContent::Terminal(terminal),
            session: TabSession::Telnet {
                commands: command_tx,
            },
            profile: None,
            ssh_profile: None,
            ssh_launch: None,
            _output_task: Some(output_task),
        }
    }

    fn build_sftp_tab(
        &mut self,
        profile: &Profile,
        shared_connection: Option<Arc<SharedSshConnection>>,
        cx: &mut Context<Self>,
    ) -> TabEntry {
        let Some(mut launch) = self.ssh_launch_config(profile, cx) else {
            return self.build_message_tab(
                profile.name.clone(),
                t!("workspace.error.sftp_needs_ssh").to_string(),
                cx,
            );
        };
        // SFTP sessions do not own the profile's port forwards.
        launch.local_forwards.clear();
        let title = profile.name.clone();
        let host_label = format!("{}@{}:{}", launch.user, launch.host, launch.port);
        let (command_tx, command_rx) = tokio::sync::mpsc::unbounded_channel::<SftpCommand>();
        let (output_tx, mut output_rx) = tokio::sync::mpsc::unbounded_channel::<SftpResponse>();

        let workspace = cx.entity().downgrade();
        let sftp_view = cx.new(|cx| {
            SftpView::new(
                title.clone(),
                host_label,
                Some(profile.clone()),
                Some(workspace),
                command_tx.clone(),
                cx,
            )
        });
        sftp_view.update(cx, |view, cx| view.start(cx));

        let worker_output = output_tx.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("tabby-sftp".into())
            .spawn(move || {
                sftp_session::run_sftp_session(launch, shared_connection, command_rx, output_tx)
            })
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
            profile: None,
            ssh_profile: None,
            ssh_launch: None,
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
            profile: None,
            ssh_profile: None,
            ssh_launch: None,
            _output_task: None,
        }
    }

    /// Forward a background session's output channel into a terminal view and
    /// keep the tab title in sync with OSC title updates.
    fn spawn_output_task(
        terminal: &Entity<TerminalView>,
        mut output_rx: tokio::sync::mpsc::UnboundedReceiver<SessionOutput>,
        tab_id: Uuid,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let terminal_weak = terminal.downgrade();
        cx.spawn(async move |this, cx| {
            let mut zmodem = ZmodemMonitor::new();
            let mut zmodem_notified = false;
            while let Some(output) = output_rx.recv().await {
                let bytes = match output {
                    SessionOutput::Data(bytes) => bytes,
                    // Only SSH sessions emit password/host-key requests; those
                    // are handled by `spawn_ssh_output_task`.
                    SessionOutput::PasswordRequest { .. }
                    | SessionOutput::HostKeyChanged { .. } => continue,
                };
                if !zmodem_notified {
                    let events = zmodem.feed(&bytes);
                    let message = if events.contains(&ZmodemEvent::ReceiveDetected) {
                        Some(t!("workspace.zmodem.receive_detected"))
                    } else if events.contains(&ZmodemEvent::SendDetected) {
                        Some(t!("workspace.zmodem.send_detected"))
                    } else {
                        None
                    };
                    if let Some(message) = message {
                        zmodem_notified = true;
                        let notice = format!("\r\n\x1b[33m{message}\x1b[0m\r\n");
                        let _ = terminal_weak.update(cx, |view, cx| {
                            view.feed_input(notice.as_bytes(), cx);
                        });
                        std::thread::spawn(move || {
                            let _ = crate::notifications::Notifier::notify_info(
                                t!("workspace.zmodem.title"),
                                message,
                            );
                        });
                    }
                }
                let updated = terminal_weak.update(cx, |view, cx| {
                    view.feed_input(&bytes, cx);
                    view.core().title().map(str::to_string)
                });
                match updated {
                    Ok(Some(title)) => {
                        let _ = this.update(cx, |this, cx| this.set_tab_title(tab_id, title, cx));
                    }
                    Ok(None) => {}
                    Err(_) => break,
                }
            }
        })
    }

    /// Forward SSH session output into the terminal and, when the password is
    /// rejected, ask the user for another one (reusing the open connection).
    fn spawn_ssh_output_task(
        terminal: &Entity<TerminalView>,
        mut output_rx: tokio::sync::mpsc::UnboundedReceiver<SessionOutput>,
        commands: UnboundedSender<SessionCommand>,
        launch: SshLaunchConfig,
        tab_id: Uuid,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let terminal_weak = terminal.downgrade();
        cx.spawn(async move |this, cx| {
            let mut zmodem = ZmodemMonitor::new();
            let mut zmodem_notified = false;
            let mut focused_on_connect = false;
            while let Some(output) = output_rx.recv().await {
                let bytes = match output {
                    SessionOutput::Data(bytes) => bytes,
                    SessionOutput::PasswordRequest {
                        user,
                        host,
                        port,
                        tried_password,
                    } => {
                        let _ = this.update(cx, |this, cx| {
                            this.ask_ssh_password(
                                tab_id,
                                &commands,
                                &launch,
                                &user,
                                &host,
                                port,
                                tried_password,
                                cx,
                            );
                        });
                        continue;
                    }
                    SessionOutput::HostKeyChanged {
                        host,
                        port,
                        mismatch,
                    } => {
                        let _ = this.update(cx, |this, cx| {
                            this.ask_replace_host_key(&commands, &host, port, &mismatch, cx);
                        });
                        continue;
                    }
                };
                if !focused_on_connect {
                    focused_on_connect = true;
                    let _ = this.update(cx, |this, cx| this.focus_tab_content(tab_id, cx));
                }
                if !zmodem_notified {
                    let events = zmodem.feed(&bytes);
                    let message = if events.contains(&ZmodemEvent::ReceiveDetected) {
                        Some(t!("workspace.zmodem.receive_detected"))
                    } else if events.contains(&ZmodemEvent::SendDetected) {
                        Some(t!("workspace.zmodem.send_detected"))
                    } else {
                        None
                    };
                    if let Some(message) = message {
                        zmodem_notified = true;
                        let notice = format!("\r\n\x1b[33m{message}\x1b[0m\r\n");
                        let _ = terminal_weak.update(cx, |view, cx| {
                            view.feed_input(notice.as_bytes(), cx);
                        });
                        std::thread::spawn(move || {
                            let _ = crate::notifications::Notifier::notify_info(
                                t!("workspace.zmodem.title"),
                                message,
                            );
                        });
                    }
                }
                let updated = terminal_weak.update(cx, |view, cx| {
                    view.feed_input(&bytes, cx);
                    view.core().title().map(str::to_string)
                });
                match updated {
                    Ok(Some(title)) => {
                        let _ = this.update(cx, |this, cx| this.set_tab_title(tab_id, title, cx));
                    }
                    Ok(None) => {}
                    Err(_) => break,
                }
            }
        })
    }

    /// Ask whether to replace the recorded host key after the server presented
    /// a different one (OpenSSH "REMOTE HOST IDENTIFICATION HAS CHANGED").
    fn ask_replace_host_key(
        &mut self,
        commands: &UnboundedSender<SessionCommand>,
        host: &str,
        port: u16,
        mismatch: &rabby_ssh::HostKeyMismatch,
        cx: &mut Context<Self>,
    ) {
        let host = host.to_string();
        let mismatch = mismatch.clone();
        let commands_accept = commands.clone();
        let commands_reject = commands.clone();
        let title = t!("workspace.ssh.host_key_title").to_string();
        let prompt = t!("workspace.ssh.host_key_prompt", host = host, port = port).to_string();
        let recorded_label = t!("workspace.ssh.host_key_recorded").to_string();
        let presented_label = t!("workspace.ssh.host_key_presented").to_string();
        let recorded = if mismatch.recorded_keys.is_empty() {
            t!("workspace.ssh.host_key_recorded_unknown").to_string()
        } else {
            mismatch.recorded_keys.join("\n")
        };
        let presented = format!(
            "{}\n{}",
            mismatch.presented_fingerprint, mismatch.presented_key
        );
        let warning = t!("workspace.ssh.host_key_warning").to_string();
        let accept_label = t!("workspace.ssh.host_key_replace").to_string();
        let cancel_label = t!("home.common.cancel").to_string();

        cx.with_window(cx.entity_id(), |window, cx| {
            window.open_dialog(cx, move |dialog, _window, cx| {
                dialog
                    .title(title.clone())
                    .w(px(460.0))
                    .child(
                        v_flex()
                            .gap_2()
                            .child(Label::new(prompt.clone()))
                            .child(
                                Label::new(recorded_label.clone())
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_family("monospace")
                                    .child(recorded.clone()),
                            )
                            .child(
                                Label::new(presented_label.clone())
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_family("monospace")
                                    .child(presented.clone()),
                            )
                            .child(Alert::warning("host-key-warning", warning.clone())),
                    )
                    .footer(
                        DialogFooter::new()
                            .child(
                                Button::new("host-key-cancel")
                                    .w(crate::dialog_ui::button_width(&[
                                        cancel_label.as_str(),
                                        accept_label.as_str(),
                                    ]))
                                    .label(cancel_label.clone())
                                    .outline()
                                    .on_click({
                                        let commands = commands_reject.clone();
                                        move |_, window, cx| {
                                            let _ = commands
                                                .send(SessionCommand::HostKeyDecision(false));
                                            window.close_dialog(cx);
                                        }
                                    }),
                            )
                            .child(
                                Button::new("host-key-replace")
                                    .w(crate::dialog_ui::button_width(&[
                                        cancel_label.as_str(),
                                        accept_label.as_str(),
                                    ]))
                                    .label(accept_label.clone())
                                    .primary()
                                    .on_click({
                                        let commands = commands_accept.clone();
                                        move |_, window, cx| {
                                            let _ = commands
                                                .send(SessionCommand::HostKeyDecision(true));
                                            window.close_dialog(cx);
                                        }
                                    }),
                            ),
                    )
                    .on_close({
                        let commands = commands_reject.clone();
                        move |_, _, _| {
                            let _ = commands.send(SessionCommand::HostKeyDecision(false));
                        }
                    })
            });
        });
    }

    /// Ask for a new SSH password after the server rejected the previous one,
    /// then continue authentication on the same transport.
    #[allow(clippy::too_many_arguments)]
    fn ask_ssh_password(
        &mut self,
        tab_id: Uuid,
        commands: &UnboundedSender<SessionCommand>,
        launch: &SshLaunchConfig,
        user: &str,
        host: &str,
        port: u16,
        tried_password: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let _ = (tab_id, launch);
        let user = user.to_string();
        let host = host.to_string();
        let prompt = t!(
            "workspace.ssh.password_prompt",
            user = user,
            host = host,
            port = port
        )
        .to_string();
        let hint = t!("workspace.ssh.password_hint").to_string();
        let required = t!("workspace.ssh.password_required").to_string();
        let title = t!("workspace.ssh.password_title").to_string();
        let placeholder = t!("workspace.ssh.password_placeholder").to_string();
        let submit_label = t!("workspace.ssh.password_submit").to_string();
        let commands = commands.clone();

        cx.with_window(cx.entity_id(), |window, cx| {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder.clone())
                    .masked(true)
            });
            if let Some(password) = tried_password {
                input.update(cx, |state, cx| state.set_value(password, window, cx));
            }
            let ime_binding = crate::password_ime::PasswordImeBinding::bind(&input, window, cx);
            let initial_focus = std::cell::Cell::new(true);
            let error: std::rc::Rc<std::cell::RefCell<Option<String>>> = Default::default();
            let error_for_click = error.clone();
            let error_for_ok = error.clone();
            let input_for_click = input.clone();
            let input_for_ok = input.clone();
            let commands_for_click = commands.clone();
            let commands_for_ok = commands.clone();
            let required_for_click = required.clone();
            let required_for_ok = required.clone();

            window.open_dialog(cx, move |dialog, window, cx| {
                let _ime_binding = &ime_binding;
                if initial_focus.replace(false) {
                    let handle = input.focus_handle(cx);
                    handle.focus(window, cx);
                }
                let message = error.borrow().clone();
                dialog
                    .title(title.clone())
                    .w(px(360.0))
                    .child(
                        v_flex()
                            .gap_3()
                            .child(Label::new(prompt.clone()))
                            .child(
                                Input::new(&input)
                                    .mask_toggle()
                                    .content_type(InputContentType::Password),
                            )
                            .child(
                                Label::new(hint.clone())
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground),
                            )
                            .when_some(message, |el, error| {
                                el.child(Alert::error("ssh-password-error", error))
                            }),
                    )
                    .footer(
                        DialogFooter::new()
                            .child(crate::dialog_ui::close_button(
                                t!("home.common.cancel"),
                                crate::dialog_ui::button_width(&[
                                    t!("home.common.cancel"),
                                    submit_label.as_str(),
                                ]),
                            ))
                            .child(
                                Button::new("ssh-password-submit")
                                    .w(crate::dialog_ui::button_width(&[
                                        t!("home.common.cancel"),
                                        submit_label.as_str(),
                                    ]))
                                    .label(submit_label.clone())
                                    .primary()
                                    .on_click({
                                        let input = input_for_click.clone();
                                        let commands = commands_for_click.clone();
                                        let error = error_for_click.clone();
                                        let required = required_for_click.clone();
                                        move |_, window, cx| {
                                            let password = input.read(cx).value().to_string();
                                            if password.is_empty() {
                                                *error.borrow_mut() = Some(required.clone());
                                                window.refresh();
                                                return;
                                            }
                                            let _ =
                                                commands.send(SessionCommand::Password(password));
                                            window.close_dialog(cx);
                                        }
                                    }),
                            ),
                    )
                    .on_ok({
                        let input = input_for_ok.clone();
                        let commands = commands_for_ok.clone();
                        let error = error_for_ok.clone();
                        let required = required_for_ok.clone();
                        move |_, window, cx| {
                            let password = input.read(cx).value().to_string();
                            if password.is_empty() {
                                *error.borrow_mut() = Some(required.clone());
                                window.refresh();
                                return false;
                            }
                            let _ = commands.send(SessionCommand::Password(password));
                            window.close_dialog(cx);
                            true
                        }
                    })
            });
        });
    }

    fn set_tab_title(&mut self, tab_id: Uuid, title: String, cx: &mut Context<Self>) {
        let title = title.trim();
        if title.is_empty() {
            return;
        }
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == tab_id) {
            if tab.title.as_ref() != title {
                tab.title = SharedString::new(title);
                cx.notify();
            }
        }
    }

    pub fn switch_to_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.active = ActiveTab::Home;
        self.show_settings = false;
        self.home.update(cx, |home, cx| home.focus(window, cx));
        cx.notify();
    }

    pub fn switch_tab(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if let Some(index) = self.tabs.iter().position(|tab| tab.id == id) {
            self.active = ActiveTab::Tab(id);
            let tab_position = self
                .settings
                .read(cx)
                .settings()
                .appearance
                .tab_position
                .clone();
            if tab_position == "top" || tab_position == "bottom" {
                self.tab_scroll_horizontal.scroll_to_item(index);
            }
            self.focus_tab_content(id, cx);
            cx.notify();
        }
    }

    /// Switch to a tab by its string id (used by the MCP backend).
    pub fn switch_tab_by_str(&mut self, id: &str, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let id = parse_tab_id(id)?;
        if let Some(index) = self.tabs.iter().position(|tab| tab.id == id) {
            self.active = ActiveTab::Tab(id);
            self.show_settings = false;
            let tab_position = self
                .settings
                .read(cx)
                .settings()
                .appearance
                .tab_position
                .clone();
            if tab_position == "top" || tab_position == "bottom" {
                self.tab_scroll_horizontal.scroll_to_item(index);
            }
            self.focus_tab_content(id, cx);
            cx.notify();
            Ok(())
        } else {
            anyhow::bail!("unknown tab id `{id}`")
        }
    }

    /// Close a tab by its string id (used by the MCP backend).
    pub fn close_tab_by_str(&mut self, id: &str, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let id = parse_tab_id(id)?;
        if self.tabs.iter().any(|tab| tab.id == id) {
            self.close_tab(id, cx);
            Ok(())
        } else {
            anyhow::bail!("unknown tab id `{id}`")
        }
    }

    /// Describe all terminal tabs for the MCP `list_tabs` tool.
    pub fn mcp_tabs(&self, cx: &App) -> Vec<rabby_mcp::TabInfo> {
        self.tabs
            .iter()
            .map(|tab| {
                let (cols, rows) = match &tab.content {
                    TabContent::Terminal(view) => {
                        let size = view.read(cx).core().size();
                        (size.cols, size.rows)
                    }
                    TabContent::Sftp(_) => (0, 0),
                };
                rabby_mcp::TabInfo {
                    id: tab.id.to_string(),
                    title: tab.title.to_string(),
                    kind: tab.session.kind().to_string(),
                    active: self.active == ActiveTab::Tab(tab.id),
                    cols,
                    rows,
                }
            })
            .collect()
    }

    /// Find a terminal tab and return its id string, defaulting to the active
    /// tab. Returns an error when the requested id does not exist or is an
    /// SFTP tab.
    fn resolve_terminal_tab(&self, tab_id: Option<&str>) -> anyhow::Result<Uuid> {
        let id = match tab_id {
            Some(id) => parse_tab_id(id)?,
            None => match self.active {
                ActiveTab::Tab(id) => id,
                ActiveTab::Home => {
                    anyhow::bail!("no active terminal tab; pass tab_id or open a tab first")
                }
            },
        };
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else {
            anyhow::bail!("unknown tab id `{id}`");
        };
        if !matches!(tab.content, TabContent::Terminal(_)) {
            anyhow::bail!("tab `{id}` is not a terminal tab");
        }
        Ok(id)
    }

    /// Read terminal screen text for the MCP `get_screen` tool.
    pub fn mcp_screen_text(
        &self,
        tab_id: Option<&str>,
        max_lines: Option<usize>,
        include_scrollback: bool,
        cx: &App,
    ) -> anyhow::Result<String> {
        let id = self.resolve_terminal_tab(tab_id)?;
        let tab = self
            .tabs
            .iter()
            .find(|tab| tab.id == id)
            .expect("resolved tab exists");
        let TabContent::Terminal(view) = &tab.content else {
            anyhow::bail!("tab `{id}` is not a terminal tab");
        };
        let lines = view
            .read(cx)
            .core()
            .text_lines(include_scrollback, max_lines);
        Ok(lines.join("\n"))
    }

    /// Describe a tab after opening it.
    pub fn mcp_tab_info(&self, id: Uuid, cx: &App) -> Option<rabby_mcp::TabInfo> {
        self.mcp_tabs(cx)
            .into_iter()
            .find(|tab| tab.id == id.to_string())
    }

    /// SSH launch config for a tab, if it is an SSH terminal tab.
    pub fn mcp_ssh_launch(&self, id: Uuid) -> Option<SshLaunchConfig> {
        self.tabs
            .iter()
            .find(|tab| tab.id == id)
            .and_then(|tab| tab.ssh_launch.clone())
    }

    pub fn close_tab(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        let tab = self.tabs.remove(index);
        tab.session.shutdown();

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

    fn render_tab_bar(
        &self,
        vertical: bool,
        right: bool,
        bottom: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let home_active = self.active == ActiveTab::Home;
        let tabs: Vec<(Uuid, SharedString, bool, Option<Profile>)> = self
            .tabs
            .iter()
            .map(|tab| {
                (
                    tab.id,
                    tab.title.clone(),
                    self.active == ActiveTab::Tab(tab.id),
                    tab.ssh_profile.clone(),
                )
            })
            .collect();

        if vertical {
            let home_row = h_flex()
                .id("tab-home")
                .w_full()
                .h(px(32.0))
                .flex_none()
                .items_center()
                .px(px(8.0))
                .rounded(px(6.0))
                .when(home_active, |el| {
                    el.bg(cx.theme().background)
                        .border_1()
                        .border_color(cx.theme().border)
                })
                .when(!home_active, |el| {
                    el.hover(|style| style.bg(cx.theme().muted))
                })
                .child(
                    h_flex()
                        .id("tab-home-select")
                        .flex_1()
                        .min_w(px(0.0))
                        .gap_2()
                        .items_center()
                        .cursor_pointer()
                        .child(Icon::new(IconName::House).size(px(14.0)).text_color(
                            if home_active {
                                cx.theme().primary
                            } else {
                                cx.theme().muted_foreground
                            },
                        ))
                        .child(
                            div().flex_1().min_w(px(0.0)).overflow_hidden().child(
                                Label::new(t!("workspace.tab.home"))
                                    .truncate()
                                    .text_sm()
                                    .text_color(if home_active {
                                        cx.theme().foreground
                                    } else {
                                        cx.theme().muted_foreground
                                    }),
                            ),
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.switch_to_home(window, cx);
                        })),
                );

            let mut session_rows: Vec<AnyElement> = Vec::new();
            for (id, title, is_active, ssh_profile) in tabs {
                let selected = is_active;
                let view_menu = view.clone();
                let suffix = h_flex()
                    .gap(px(1.0))
                    .items_center()
                    .child(
                        Button::new(SharedString::new(format!("tab-menu-{id}")))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Ellipsis)
                            .dropdown_menu(move |menu, _, _| {
                                let view_menu = view_menu.clone();
                                let view_clone = view_menu.clone();
                                let mut menu = menu.item(
                                    PopupMenuItem::new(t!("workspace.tab.clone")).on_click(
                                        move |_, _, cx| {
                                            view_clone.update(cx, |this, cx| {
                                                this.clone_tab(id, cx);
                                            });
                                        },
                                    ),
                                );
                                if ssh_profile.is_some() {
                                    let view_menu = view_menu.clone();
                                    menu = menu.item(PopupMenuItem::new("SFTP").on_click(
                                        move |_, _, cx| {
                                            view_menu.update(cx, |this, cx| {
                                                this.open_sftp_from_tab(id, cx);
                                            });
                                        },
                                    ));
                                }
                                menu
                            }),
                    )
                    .child(
                        Button::new(SharedString::new(format!("tab-close-{id}")))
                            .ghost()
                            .xsmall()
                            .icon(IconName::X)
                            .on_click(cx.listener(move |this, _, _, cx| this.close_tab(id, cx))),
                    );
                session_rows.push(
                    h_flex()
                        .id(SharedString::new(format!("tab-{id}")))
                        .w_full()
                        .h(px(32.0))
                        .flex_none()
                        .gap(px(2.0))
                        .items_center()
                        .pl(px(8.0))
                        .pr(px(4.0))
                        .rounded(px(6.0))
                        .when(selected, |el| {
                            el.bg(cx.theme().background)
                                .border_1()
                                .border_color(cx.theme().border)
                        })
                        .when(!selected, |el| el.hover(|style| style.bg(cx.theme().muted)))
                        .child(
                            h_flex()
                                .id(SharedString::new(format!("tab-select-{id}")))
                                .flex_1()
                                .min_w(px(0.0))
                                .gap_2()
                                .items_center()
                                .cursor_pointer()
                                .child(Icon::new(IconName::Terminal).size(px(14.0)).text_color(
                                    if selected {
                                        cx.theme().primary
                                    } else {
                                        cx.theme().muted_foreground
                                    },
                                ))
                                .child(div().flex_1().min_w(px(0.0)).overflow_hidden().child(
                                    Label::new(title).truncate().text_sm().text_color(
                                        if selected {
                                            cx.theme().foreground
                                        } else {
                                            cx.theme().muted_foreground
                                        },
                                    ),
                                ))
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.switch_tab(id, cx)),
                                ),
                        )
                        .child(suffix)
                        .into_any_element(),
                );
            }

            let about_view = view.clone();
            let new_tab_view = view.clone();
            return v_flex()
                .id("workspace-tab-sidebar")
                .w_full()
                .h_full()
                .flex_shrink_0()
                .bg(cx.theme().sidebar)
                .text_color(cx.theme().sidebar_foreground)
                .when(right, |el| el.border_l_1())
                .when(!right, |el| el.border_r_1())
                .border_color(cx.theme().sidebar_border)
                .child(
                    h_flex()
                        .flex_none()
                        .h(px(48.0))
                        .px(px(12.0))
                        .gap_2()
                        .items_center()
                        .child(crate::icons::app_logo(18.0))
                        .child(
                            div()
                                .text_color(cx.theme().foreground)
                                .text_sm()
                                .font_weight(gpui_kit::FontWeight::BOLD)
                                .child("Rabby Terminal"),
                        ),
                )
                .child(div().flex_none().px(px(8.0)).pb(px(4.0)).child(home_row))
                .child(
                    v_flex()
                        .id("workspace-tab-list-vertical")
                        .flex_1()
                        .min_h(px(0.0))
                        .overflow_y_scrollbar()
                        .px(px(8.0))
                        .pb(px(4.0))
                        .gap(px(4.0))
                        .children(session_rows),
                )
                .child(
                    h_flex()
                        .flex_none()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .px(px(12.0))
                        .py(px(8.0))
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .child(
                            Button::new("new-tab-button")
                                .ghost()
                                .small()
                                .icon(IconName::Plus)
                                .label(t!("workspace.tab.new"))
                                .on_click(move |_, _, cx| {
                                    new_tab_view.update(cx, |this, cx| this.new_tab(cx));
                                }),
                        )
                        .child(
                            Button::new("about-button")
                                .ghost()
                                .xsmall()
                                .icon(IconName::Github)
                                .label(format!("v{}", env!("RABBY_VERSION")))
                                .on_click(move |_, window, cx| {
                                    about_view.update(cx, |this, cx| {
                                        this.open_about_dialog(window, cx);
                                    });
                                }),
                        ),
                )
                .into_any_element();
        }

        // Horizontal strip: the Home tab and controls stay fixed; session tabs scroll.
        let home_tab =
            h_flex()
                .id("tab-home")
                .h(px(30.0))
                .flex_none()
                .items_center()
                .px(px(8.0))
                .rounded(px(6.0))
                .when(home_active, |el| {
                    el.bg(cx.theme().background)
                        .border_1()
                        .border_color(cx.theme().border)
                })
                .when(!home_active, |el| {
                    el.hover(|style| style.bg(cx.theme().muted))
                })
                .child(
                    h_flex()
                        .id("tab-home-select")
                        .gap(px(8.0))
                        .items_center()
                        .cursor_pointer()
                        .child(Icon::new(IconName::House).size(px(14.0)).text_color(
                            if home_active {
                                cx.theme().primary
                            } else {
                                cx.theme().muted_foreground
                            },
                        ))
                        .child(Label::new(t!("workspace.tab.home")).text_sm().text_color(
                            if home_active {
                                cx.theme().foreground
                            } else {
                                cx.theme().muted_foreground
                            },
                        ))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.switch_to_home(window, cx);
                        })),
                );

        let mut tab_items: Vec<AnyElement> = Vec::new();
        for (id, title, is_active, ssh_profile) in tabs {
            let selected = is_active;
            let view_menu = view.clone();
            let mut suffix = h_flex().gap(px(2.0)).items_center();
            suffix = suffix.child(
                Button::new(SharedString::new(format!("tab-menu-{id}")))
                    .ghost()
                    .xsmall()
                    .icon(IconName::Ellipsis)
                    .dropdown_menu(move |menu, _, _| {
                        let view_menu = view_menu.clone();
                        let view_clone = view_menu.clone();
                        let mut menu =
                            menu.item(PopupMenuItem::new(t!("workspace.tab.clone")).on_click(
                                move |_, _, cx| {
                                    view_clone.update(cx, |this, cx| {
                                        this.clone_tab(id, cx);
                                    });
                                },
                            ));
                        if ssh_profile.is_some() {
                            let view_menu = view_menu.clone();
                            menu =
                                menu.item(PopupMenuItem::new("SFTP").on_click(move |_, _, cx| {
                                    view_menu.update(cx, |this, cx| {
                                        this.open_sftp_from_tab(id, cx);
                                    });
                                }));
                        }
                        menu
                    }),
            );
            suffix = suffix.child(
                Button::new(SharedString::new(format!("tab-close-{id}")))
                    .ghost()
                    .xsmall()
                    .icon(IconName::X)
                    .on_click(cx.listener(move |this, _, _, cx| this.close_tab(id, cx))),
            );
            tab_items.push(
                h_flex()
                    .id(SharedString::new(format!("tab-{id}")))
                    .h(px(30.0))
                    .flex_none()
                    .gap(px(4.0))
                    .items_center()
                    .pl(px(8.0))
                    .pr(px(4.0))
                    .rounded(px(6.0))
                    .when(selected, |el| {
                        el.bg(cx.theme().background)
                            .border_1()
                            .border_color(cx.theme().border)
                    })
                    .when(!selected, |el| el.hover(|style| style.bg(cx.theme().muted)))
                    .child(
                        h_flex()
                            .id(SharedString::new(format!("tab-select-{id}")))
                            .gap(px(8.0))
                            .items_center()
                            .cursor_pointer()
                            .child(Icon::new(IconName::Terminal).size(px(14.0)).text_color(
                                if selected {
                                    cx.theme().primary
                                } else {
                                    cx.theme().muted_foreground
                                },
                            ))
                            .child(
                                div().max_w(px(200.0)).overflow_hidden().child(
                                    Label::new(title).truncate().text_sm().text_color(
                                        if selected {
                                            cx.theme().foreground
                                        } else {
                                            cx.theme().muted_foreground
                                        },
                                    ),
                                ),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| this.switch_tab(id, cx))),
                    )
                    .child(suffix)
                    .into_any_element(),
            );
        }

        let scroll_handle = self.tab_scroll_horizontal.clone();
        let wheel_handle = scroll_handle.clone();
        let tabs_scroll = h_flex()
            .id("workspace-tab-list")
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .items_center()
            .relative()
            .on_scroll(cx.listener(move |_this, event: &ScrollEvent, window, cx| {
                let delta = match event.delta {
                    ScrollDelta::Lines(lines) => {
                        let steps = if lines.x.abs() > lines.y.abs() {
                            lines.x
                        } else {
                            lines.y
                        };
                        window.line_height() * steps
                    }
                    ScrollDelta::Pixels(point) => {
                        if point.x.abs() > point.y.abs() {
                            point.x
                        } else {
                            point.y
                        }
                    }
                };
                if delta == px(0.0) {
                    return;
                }
                let offset = wheel_handle.offset();
                let max = wheel_handle.max_offset().x.abs();
                let next_x = (offset.x + delta).clamp(-max, px(0.0));
                if next_x != offset.x {
                    wheel_handle.set_offset(point(next_x, offset.y));
                    cx.notify();
                    cx.stop_propagation();
                }
            }))
            .child(
                h_flex()
                    .id("workspace-tab-list-inner")
                    .flex_1()
                    .min_w(px(0.0))
                    .h_full()
                    .items_center()
                    .gap(px(4.0))
                    .overflow_x_scroll()
                    .lock_scroll_axis()
                    .track_scroll(&scroll_handle)
                    .children(tab_items),
            );

        let about_view = view.clone();
        let new_tab_view = view.clone();
        div()
            .h(px(40.0))
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .px(px(10.0))
            .when(!bottom, |el| el.border_b_1())
            .when(bottom, |el| el.border_t_1())
            .bg(cx.theme().tab_bar)
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .flex_none()
                    .gap_2()
                    .items_center()
                    .child(crate::icons::app_logo(18.0))
                    .child(
                        div()
                            .text_color(cx.theme().foreground)
                            .text_sm()
                            .font_weight(gpui_kit::FontWeight::BOLD)
                            .child("Rabby Terminal"),
                    ),
            )
            .child(
                div()
                    .w(px(1.0))
                    .h(px(18.0))
                    .flex_none()
                    .bg(cx.theme().border),
            )
            .child(home_tab)
            .child(tabs_scroll)
            .child(
                h_flex().flex_none().items_center().gap(px(4.0)).child(
                    Button::new("new-tab-button")
                        .ghost()
                        .xsmall()
                        .icon(IconName::Plus)
                        .label(t!("workspace.tab.new"))
                        .on_click(move |_, _, cx| {
                            new_tab_view.update(cx, |this, cx| this.new_tab(cx));
                        }),
                ),
            )
            .child(
                Button::new("about-button")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Github)
                    .label(format!("v{}", env!("RABBY_VERSION")))
                    .on_click(move |_, window, cx| {
                        about_view.update(cx, |this, cx| {
                            this.open_about_dialog(window, cx);
                        });
                    }),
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
        let appearance = self.settings.read(cx).settings().appearance.clone();
        let show_tab_bar = appearance.show_tab_bar;
        let tab_position = appearance.tab_position.clone();
        let vertical = tab_position == "left" || tab_position == "right";
        let right = tab_position == "right";
        let bottom = tab_position == "bottom";
        let window_padding = appearance.window_padding as f32;

        let mut is_sftp = false;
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
                    TabContent::Sftp(sftp) => {
                        is_sftp = true;
                        sftp.clone().into_any_element()
                    }
                })
                .unwrap_or_else(|| self.home.clone().into_any_element()),
        };

        let content = div().flex_1().min_w(px(0.0)).min_h(px(0.0)).child(content);

        let mut root = div()
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .relative()
            .p(px(window_padding))
            .bg(cx.theme().background);
        if show_tab_bar {
            let tab_bar = self.render_tab_bar(vertical, right, bottom, cx);
            // Vertical tab bars keep a user-chosen width, bounded so neither
            // the sidebar nor the content pane can be crushed.
            const SIDEBAR_DEFAULT_WIDTH: Pixels = px(190.0);
            const SIDEBAR_MIN_WIDTH: Pixels = px(140.0);
            const SIDEBAR_MAX_WIDTH: Pixels = px(360.0);
            let sidebar_panel = |tab_bar: AnyElement| {
                resizable_panel()
                    .size(SIDEBAR_DEFAULT_WIDTH)
                    .size_range(SIDEBAR_MIN_WIDTH..SIDEBAR_MAX_WIDTH)
                    .fixed()
                    .child(tab_bar)
            };
            match tab_position.as_str() {
                "left" => {
                    root = root.flex().flex_row().child(
                        h_resizable("workspace-tab-split")
                            .child(sidebar_panel(tab_bar))
                            .child(resizable_panel().child(content)),
                    );
                }
                "right" => {
                    root = root.flex().flex_row().child(
                        h_resizable("workspace-tab-split")
                            .child(resizable_panel().child(content))
                            .child(sidebar_panel(tab_bar)),
                    );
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

        let mut outer = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().background)
            .track_focus(&focus_handle)
            .child(root);
        // SftpView renders its own bottom status bar.
        if !is_sftp {
            outer = outer.child(self.render_status_bar(cx));
        }
        outer
    }
}

fn format_memory_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let size = bytes as f64;
    if size >= GB {
        format!("{:.2} GB", size / GB)
    } else if size >= MB {
        format!("{:.1} MB", size / MB)
    } else {
        format!("{:.0} KB", size / KB)
    }
}

#[cfg(test)]
mod tests {
    use super::format_memory_size;

    #[test]
    fn test_format_memory_size() {
        assert_eq!(format_memory_size(512 * 1024), "512 KB");
        assert_eq!(format_memory_size(128 * 1024 * 1024), "128.0 MB");
        assert_eq!(format_memory_size(2 * 1024 * 1024 * 1024), "2.00 GB");
    }
}
