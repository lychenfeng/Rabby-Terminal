use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Instant, UNIX_EPOCH};

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonVariants},
    dialog::DialogFooter,
    h_flex, h_resizable,
    input::{Input, InputContentType, InputEvent, InputState, Textarea, TextareaState},
    label::Label,
    menu::{ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem},
    progress::Progress,
    resizable_panel,
    scroll::ScrollableElement,
    status_bar::StatusBar,
    v_flex, ActiveTheme, Disableable, Icon, Sizable, WindowExt,
};
use gpui_kit::{
    div, img, prelude::*, px, uniform_list, AnyElement, App, AppContext, ClipboardItem, Context,
    Entity, ExternalPaths, FocusHandle, Focusable, Image, ImageFormat, ImageSource,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ObjectFit, ParentElement, Pixels,
    Render, ScrollStrategy, SharedString, Styled, Subscription, UniformListScrollHandle,
    WeakEntity, Window,
};
use rabby_core::profile::Profile;
use rabby_core::t;
use rabby_ssh::{SftpEntry, TransferOptions};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::UnboundedSender;

use crate::session;
use crate::sftp_session::{
    ConflictChoice, ConflictResolution, ConnectionState, RemoteTarget, SftpCommand, SftpRefresh,
    SftpResponse, TransferDirection, TransferFinishedOutcome, TransferId, TransferRequest,
};
use crate::workspace::WorkspaceView;

const ROW_HEIGHT: Pixels = px(26.0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActivePane {
    Local,
    Remote,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SortKey {
    Name,
    Size,
    Modified,
    Permissions,
}

#[derive(Debug, Clone, Copy)]
struct SortState {
    key: SortKey,
    ascending: bool,
}

impl Default for SortState {
    fn default() -> Self {
        Self {
            key: SortKey::Name,
            ascending: true,
        }
    }
}

/// Payload dragged between the local and remote panes to start a transfer.
#[derive(Clone)]
struct DraggedFile {
    pane: ActivePane,
    names: Vec<String>,
}

/// Preview shown while dragging a file between panes.
struct SftpDragGhost {
    label: String,
}

impl Render for SftpDragGhost {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded(px(4.0))
            .bg(cx.theme().primary)
            .text_color(cx.theme().primary_foreground)
            .text_xs()
            .child(self.label.clone())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SftpDialogKind {
    NewFolder,
    Rename,
    Move,
    Delete,
}

impl SftpDialogKind {
    fn title(self, pane: ActivePane) -> &'static str {
        match (self, pane) {
            (Self::NewFolder, ActivePane::Local) => t!("sftp.dialog.title_new_folder_local"),
            (Self::NewFolder, ActivePane::Remote) => t!("sftp.dialog.title_new_folder"),
            (Self::Rename, ActivePane::Local) => t!("sftp.dialog.title_rename_local"),
            (Self::Rename, ActivePane::Remote) => t!("sftp.dialog.title_rename"),
            (Self::Move, _) => t!("sftp.dialog.title_move"),
            (Self::Delete, ActivePane::Local) => t!("sftp.dialog.title_delete_local"),
            (Self::Delete, ActivePane::Remote) => t!("sftp.dialog.title_delete"),
        }
    }

    fn placeholder(self) -> &'static str {
        match self {
            Self::NewFolder => t!("sftp.dialog.placeholder_folder"),
            Self::Rename => t!("sftp.dialog.placeholder_rename"),
            Self::Move => t!("sftp.dialog.placeholder_move"),
            Self::Delete => "",
        }
    }

    fn confirm_label(self) -> &'static str {
        match self {
            Self::NewFolder | Self::Rename => t!("sftp.dialog.confirm"),
            Self::Move => t!("sftp.dialog.confirm_move"),
            Self::Delete => t!("sftp.common.delete"),
        }
    }
}

struct SftpDialog {
    kind: SftpDialogKind,
    pane: ActivePane,
    error: Option<String>,
}

struct ChmodDialog {
    pane: ActivePane,
    path: String,
    error: Option<String>,
}

struct PreviewState {
    request_id: u64,
    path: String,
    name: String,
    content: Option<String>,
    hex: Option<String>,
    image: Option<std::sync::Arc<Image>>,
    size: u64,
    modified: Option<u32>,
    truncated: bool,
    binary: bool,
    loading: bool,
    error: Option<String>,
}

struct ConflictState {
    id: TransferId,
    name: String,
    source_size: u64,
    dest_size: u64,
    source_modified: Option<u32>,
    dest_modified: Option<u32>,
    apply_to_all: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QueueStatus {
    Queued,
    Running,
    Paused,
    Completed,
    Cancelled,
    Failed,
}

struct TransferItem {
    id: TransferId,
    direction: TransferDirection,
    name: String,
    local: String,
    remote: String,
    is_dir: bool,
    options: TransferOptions,
    status: QueueStatus,
    transferred: u64,
    total: u64,
    files_done: u64,
    files_total: u64,
    current_file: String,
    message: Option<String>,
    speed_bps: f64,
    last_sample: Option<(Instant, u64)>,
}

impl TransferItem {
    fn is_active(&self) -> bool {
        matches!(
            self.status,
            QueueStatus::Queued | QueueStatus::Running | QueueStatus::Paused
        )
    }

    fn retry_request(&self) -> TransferRequest {
        TransferRequest {
            id: self.id,
            direction: self.direction,
            local: self.local.clone(),
            remote: self.remote.clone(),
            is_dir: self.is_dir,
            options: self.options,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct SftpPersistedState {
    #[serde(default)]
    local_bookmarks: Vec<String>,
    #[serde(default)]
    remote_bookmarks: HashMap<String, Vec<String>>,
    #[serde(default)]
    last_remote: HashMap<String, String>,
}

impl SftpPersistedState {
    fn load() -> Self {
        let path = crate::portable::data_dir().join("sftp-state.json");
        std::fs::read_to_string(path)
            .ok()
            .and_then(|content| serde_json::from_str(&content).ok())
            .unwrap_or_default()
    }

    fn save(&self) {
        let path = crate::portable::data_dir().join("sftp-state.json");
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(content) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, content);
        }
    }
}

/// A GPUI view for browsing local and remote files side by side over SFTP.
pub struct SftpView {
    focus_handle: FocusHandle,
    title: String,
    host_label: String,
    profile: Option<Profile>,
    workspace: Option<WeakEntity<WorkspaceView>>,
    commands: UnboundedSender<SftpCommand>,
    connection: ConnectionState,
    connection_error: Option<String>,
    persist: SftpPersistedState,

    // Local pane
    local_path: PathBuf,
    local_entries: Vec<SftpEntry>,
    local_visible: Vec<SftpEntry>,
    local_selected: BTreeSet<String>,
    local_anchor: Option<String>,
    local_loading: bool,
    local_sort: SortState,
    local_show_hidden: bool,
    local_filter: String,
    local_filter_visible: bool,
    local_filter_input: Option<Entity<InputState>>,
    local_path_editing: bool,
    local_path_input: Option<Entity<InputState>>,
    local_back: Vec<PathBuf>,
    local_forward: Vec<PathBuf>,
    local_bookmarks: Vec<PathBuf>,
    local_scroll: UniformListScrollHandle,

    // Remote pane
    remote_path: String,
    remote_home: String,
    remote_entries: Vec<SftpEntry>,
    remote_visible: Vec<SftpEntry>,
    remote_selected: BTreeSet<String>,
    remote_anchor: Option<String>,
    remote_loading: bool,
    remote_connected: bool,
    remote_sort: SortState,
    remote_show_hidden: bool,
    remote_filter: String,
    remote_filter_visible: bool,
    remote_filter_input: Option<Entity<InputState>>,
    remote_path_editing: bool,
    remote_path_input: Option<Entity<InputState>>,
    remote_back: Vec<String>,
    remote_forward: Vec<String>,
    remote_bookmarks: Vec<String>,
    remote_scroll: UniformListScrollHandle,
    remote_free_space: Option<(u64, u64)>,
    restored_last_remote: bool,

    // Shared UI state
    active_pane: ActivePane,
    status: Option<(String, bool)>,
    transfers: Vec<TransferItem>,
    next_transfer_id: TransferId,
    queue_open: bool,
    transfer_options: TransferOptions,
    conflicts: Vec<ConflictState>,
    preview: Option<PreviewState>,
    chmod_dialog: Option<ChmodDialog>,
    open_after_transfer: Option<(TransferId, PathBuf)>,
    next_request_id: u64,
    dialog: Option<SftpDialog>,
    dialog_input: Option<Entity<InputState>>,
    chmod_input: Option<Entity<InputState>>,
    _subscriptions: Vec<Subscription>,
}

impl SftpView {
    pub fn new(
        title: String,
        host_label: String,
        profile: Option<Profile>,
        workspace: Option<WeakEntity<WorkspaceView>>,
        commands: UnboundedSender<SftpCommand>,
        cx: &mut Context<Self>,
    ) -> Self {
        let persist = SftpPersistedState::load();
        let host_key = host_label.clone();
        let local_bookmarks = persist.local_bookmarks.iter().map(PathBuf::from).collect();
        let remote_bookmarks = persist
            .remote_bookmarks
            .get(&host_key)
            .cloned()
            .unwrap_or_default();
        let local_path = session::home_dir().unwrap_or_else(|| PathBuf::from("/"));
        Self {
            focus_handle: cx.focus_handle(),
            title,
            host_label,
            profile,
            workspace,
            commands,
            connection: ConnectionState::Connecting,
            connection_error: None,
            persist,

            local_path,
            local_entries: Vec::new(),
            local_visible: Vec::new(),
            local_selected: BTreeSet::new(),
            local_anchor: None,
            local_loading: true,
            local_sort: SortState::default(),
            local_show_hidden: false,
            local_filter: String::new(),
            local_filter_visible: false,
            local_filter_input: None,
            local_path_editing: false,
            local_path_input: None,
            local_back: Vec::new(),
            local_forward: Vec::new(),
            local_scroll: UniformListScrollHandle::new(),
            local_bookmarks,

            remote_path: String::new(),
            remote_home: String::new(),
            remote_entries: Vec::new(),
            remote_visible: Vec::new(),
            remote_selected: BTreeSet::new(),
            remote_anchor: None,
            remote_loading: true,
            remote_connected: false,
            remote_sort: SortState::default(),
            remote_show_hidden: false,
            remote_filter: String::new(),
            remote_filter_visible: false,
            remote_filter_input: None,
            remote_path_editing: false,
            remote_path_input: None,
            remote_back: Vec::new(),
            remote_forward: Vec::new(),
            remote_scroll: UniformListScrollHandle::new(),
            remote_free_space: None,
            restored_last_remote: false,
            remote_bookmarks,

            active_pane: ActivePane::Remote,
            status: None,
            transfers: Vec::new(),
            next_transfer_id: 1,
            queue_open: false,
            transfer_options: TransferOptions {
                rate_limit_bps: None,
                preserve_mtime: true,
            },
            conflicts: Vec::new(),
            preview: None,
            chmod_dialog: None,
            open_after_transfer: None,
            next_request_id: 1,
            dialog: None,
            dialog_input: None,
            chmod_input: None,
            _subscriptions: Vec::new(),
        }
    }

    /// Kick off the initial local directory listing.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        self.refresh_local(cx);
    }

    /// Grab keyboard focus so shortcuts and selection work immediately.
    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle.focus(window, cx);
    }

    // ---------------------------------------------------------------------
    // Responses from the background session
    // ---------------------------------------------------------------------

    fn ask_ssh_password(
        &mut self,
        user: String,
        host: String,
        port: u16,
        tried_password: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let commands = self.commands.clone();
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
        let entity_id = cx.entity_id();
        let opened = cx.with_window(entity_id, move |window, cx| {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder.clone())
                    .masked(true)
            });
            if let Some(password) = tried_password {
                input.update(cx, |state, cx| state.set_value(password, window, cx));
            }
            let ime_binding = crate::password_ime::PasswordImeBinding::bind(&input, window, cx);
            let initial_focus = Cell::new(true);
            let error: std::rc::Rc<std::cell::RefCell<Option<String>>> = Default::default();
            let error_for_click = error.clone();
            let error_for_ok = error.clone();
            let input_for_click = input.clone();
            let input_for_ok = input.clone();
            let commands_for_click = commands.clone();
            let commands_for_ok = commands.clone();
            let commands_for_cancel = commands.clone();
            let commands_for_close = commands.clone();
            let required_for_click = required.clone();
            let required_for_ok = required.clone();
            window.open_dialog(cx, move |dialog, window, cx| {
                let _ime_binding = &ime_binding;
                if initial_focus.replace(false) {
                    input.focus_handle(cx).focus(window, cx);
                }
                let message = error.borrow().clone();
                let commands_for_cancel = commands_for_cancel.clone();
                let commands_for_close = commands_for_close.clone();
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
                                el.child(Alert::error("sftp-password-error", error))
                            }),
                    )
                    .footer(
                        DialogFooter::new()
                            .child(
                                Button::new("sftp-password-cancel")
                                    .w(crate::dialog_ui::button_width(&[
                                        t!("home.common.cancel"),
                                        submit_label.as_str(),
                                    ]))
                                    .label(t!("home.common.cancel"))
                                    .outline()
                                    .on_click(move |_, window, cx| {
                                        let _ = commands_for_cancel.send(SftpCommand::CancelAuth);
                                        window.close_dialog(cx);
                                    }),
                            )
                            .child(
                                Button::new("sftp-password-submit")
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
                                            let _ = commands.send(SftpCommand::Password(password));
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
                            let _ = commands.send(SftpCommand::Password(password));
                            window.close_dialog(cx);
                            true
                        }
                    })
                    .on_close(move |_, _, _| {
                        let _ = commands_for_close.send(SftpCommand::CancelAuth);
                    })
            });
        });
        if opened.is_none() {
            let _ = self.commands.send(SftpCommand::CancelAuth);
        }
    }

    fn ask_replace_host_key(
        &mut self,
        host: String,
        port: u16,
        mismatch: rabby_ssh::HostKeyMismatch,
        cx: &mut Context<Self>,
    ) {
        let commands_accept = self.commands.clone();
        let commands_reject = self.commands.clone();
        let commands_close = self.commands.clone();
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
        let entity_id = cx.entity_id();
        let opened = cx.with_window(entity_id, move |window, cx| {
            window.open_dialog(cx, move |dialog, _window, cx| {
                let commands_reject = commands_reject.clone();
                let commands_accept = commands_accept.clone();
                let commands_close = commands_close.clone();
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
                            .child(Alert::warning("sftp-host-key-warning", warning.clone())),
                    )
                    .footer(
                        DialogFooter::new()
                            .child(
                                Button::new("sftp-host-key-cancel")
                                    .w(crate::dialog_ui::button_width(&[
                                        cancel_label.as_str(),
                                        accept_label.as_str(),
                                    ]))
                                    .label(cancel_label.clone())
                                    .outline()
                                    .on_click(move |_, window, cx| {
                                        let _ = commands_reject
                                            .send(SftpCommand::HostKeyDecision(false));
                                        window.close_dialog(cx);
                                    }),
                            )
                            .child(
                                Button::new("sftp-host-key-replace")
                                    .w(crate::dialog_ui::button_width(&[
                                        cancel_label.as_str(),
                                        accept_label.as_str(),
                                    ]))
                                    .label(accept_label.clone())
                                    .primary()
                                    .on_click(move |_, window, cx| {
                                        let _ = commands_accept
                                            .send(SftpCommand::HostKeyDecision(true));
                                        window.close_dialog(cx);
                                    }),
                            ),
                    )
                    .on_close(move |_, _, _| {
                        let _ = commands_close.send(SftpCommand::HostKeyDecision(false));
                    })
            });
        });
        if opened.is_none() {
            let _ = self.commands.send(SftpCommand::HostKeyDecision(false));
        }
    }

    pub fn handle_response(&mut self, response: SftpResponse, cx: &mut Context<Self>) {
        match response {
            SftpResponse::PasswordRequest {
                user,
                host,
                port,
                tried_password,
            } => {
                self.ask_ssh_password(user, host, port, tried_password, cx);
            }
            SftpResponse::HostKeyChanged {
                host,
                port,
                mismatch,
            } => {
                self.ask_replace_host_key(host, port, mismatch, cx);
            }
            SftpResponse::Connection { state, message } => match state {
                ConnectionState::Connecting => {
                    self.connection = ConnectionState::Connecting;
                    self.remote_connected = false;
                    self.remote_loading = true;
                    self.connection_error = None;
                    self.status = Some((t!("sftp.remote.connecting").to_string(), false));
                }
                ConnectionState::Connected => {
                    self.connection = ConnectionState::Connected;
                    self.remote_connected = true;
                    self.connection_error = None;
                    self.status = Some((t!("sftp.ready").to_string(), false));
                }
                ConnectionState::Disconnected => {
                    self.connection = ConnectionState::Disconnected;
                    self.remote_connected = false;
                    self.remote_loading = false;
                    self.connection_error = message.clone();
                    if let Some(message) = message {
                        self.status = Some((message, true));
                    } else {
                        self.status = Some((t!("sftp.status.disconnected").to_string(), true));
                    }
                }
            },
            SftpResponse::Listed {
                path,
                entries,
                free_space,
            } => {
                self.remote_connected = true;
                self.remote_loading = false;
                self.remote_free_space = free_space;
                if self.remote_home.is_empty() {
                    self.remote_home = path.clone();
                    if !self.restored_last_remote {
                        self.restored_last_remote = true;
                        if let Some(saved) = self.persist.last_remote.get(&self.host_label).cloned()
                        {
                            if !saved.is_empty() && saved != path {
                                self.request_remote_list(saved);
                            }
                        }
                    }
                }
                if self.remote_path != path {
                    self.remote_selected.clear();
                    self.remote_anchor = None;
                }
                self.remote_path = path.clone();
                self.remote_entries = entries;
                self.remote_selected
                    .retain(|name| self.remote_entries.iter().any(|entry| &entry.name == name));
                self.rebuild_remote_visible();
                if !path.is_empty() {
                    self.persist
                        .last_remote
                        .insert(self.host_label.clone(), path);
                    self.persist.save();
                }
            }
            SftpResponse::OperationDone { message, refresh } => {
                self.status = Some((message, false));
                self.apply_refresh(refresh, cx);
            }
            SftpResponse::Error {
                context,
                message,
                refresh,
            } => {
                self.remote_loading = false;
                self.status = Some((format!("{context}: {message}"), true));
                self.apply_refresh(refresh, cx);
            }
            SftpResponse::TransferStarted {
                id,
                name,
                total_bytes,
                total_files,
            } => {
                if let Some(item) = self.transfer_mut(id) {
                    if item.status == QueueStatus::Queued || item.status == QueueStatus::Running {
                        item.status = QueueStatus::Running;
                    }
                    if item.name.is_empty() {
                        item.name = name;
                    }
                    item.total = total_bytes.max(item.total);
                    item.total = total_bytes;
                    item.files_total = total_files;
                    item.current_file = item.name.clone();
                }
            }
            SftpResponse::Progress {
                id,
                name,
                transferred,
                total_bytes,
                files_done,
                files_total,
            } => {
                if let Some(item) = self.transfer_mut(id) {
                    if item.status == QueueStatus::Queued {
                        item.status = QueueStatus::Running;
                    }
                    item.transferred = transferred;
                    item.total = total_bytes;
                    item.files_done = files_done;
                    item.files_total = files_total;
                    item.current_file = name;
                    let now = Instant::now();
                    if let Some((last_time, last_bytes)) = item.last_sample {
                        let elapsed = now.duration_since(last_time).as_secs_f64();
                        if elapsed >= 0.15 {
                            let delta = transferred.saturating_sub(last_bytes) as f64;
                            let instant_speed = delta / elapsed;
                            item.speed_bps = if item.speed_bps <= 0.0 {
                                instant_speed
                            } else {
                                item.speed_bps * 0.6 + instant_speed * 0.4
                            };
                            item.last_sample = Some((now, transferred));
                        }
                    } else {
                        item.last_sample = Some((now, transferred));
                        item.speed_bps = 0.0;
                    }
                }
            }
            SftpResponse::Conflict {
                id,
                name,
                source_size,
                dest_size,
                source_modified,
                dest_modified,
            } => {
                self.conflicts.push(ConflictState {
                    id,
                    name,
                    source_size,
                    dest_size,
                    source_modified,
                    dest_modified,
                    apply_to_all: false,
                });
            }
            SftpResponse::TransferFinished {
                id,
                outcome,
                message,
                refresh,
            } => {
                let mut open_path = None;
                if let Some(item) = self.transfer_mut(id) {
                    item.status = match outcome {
                        TransferFinishedOutcome::Completed => QueueStatus::Completed,
                        TransferFinishedOutcome::Cancelled => QueueStatus::Cancelled,
                        TransferFinishedOutcome::Failed => QueueStatus::Failed,
                    };
                    item.message = Some(message.clone());
                    item.speed_bps = 0.0;
                    item.last_sample = None;
                    if matches!(outcome, TransferFinishedOutcome::Completed) {
                        item.transferred = item.total;
                    }
                    item.current_file.clear();
                }
                if let Some((target_id, path)) = &self.open_after_transfer {
                    if *target_id == id {
                        if matches!(outcome, TransferFinishedOutcome::Completed) {
                            open_path = Some(path.clone());
                        }
                        self.open_after_transfer = None;
                    }
                }
                if let Some(path) = open_path {
                    open_with_default_app(&path);
                }
                match outcome {
                    TransferFinishedOutcome::Completed => {
                        self.status = Some((message, false));
                    }
                    TransferFinishedOutcome::Cancelled => {
                        self.status = Some((message, false));
                    }
                    TransferFinishedOutcome::Failed => {
                        self.status = Some((message, true));
                    }
                }
                self.apply_refresh(refresh, cx);
            }
            SftpResponse::FileContent {
                request_id,
                path,
                content,
                hex,
                image_bytes,
                size,
                modified,
                truncated,
                binary,
                error,
            } => {
                let image = image_bytes.and_then(|bytes| {
                    image_format_for_path(&path)
                        .map(|format| std::sync::Arc::new(Image::from_bytes(format, bytes)))
                });
                if let Some(preview) = &mut self.preview {
                    if preview.request_id == request_id && preview.path == path {
                        preview.loading = false;
                        preview.content = content;
                        preview.hex = hex;
                        preview.image = image;
                        preview.size = size;
                        preview.modified = modified;
                        preview.truncated = truncated;
                        preview.binary = binary;
                        preview.error = error;
                    }
                }
            }
            SftpResponse::FileSaved {
                request_id,
                path,
                error,
            } => {
                let _ = request_id;
                if let Some(error) = error {
                    self.status = Some((
                        format!("{}: {error}", t!("sftp.session.error.write_file")),
                        true,
                    ));
                } else {
                    self.status = Some((t!("sftp.session.status.file_saved", path = path), false));
                    self.apply_refresh(SftpRefresh::Remote, cx);
                }
            }
        }
        cx.notify();
    }

    fn transfer_mut(&mut self, id: TransferId) -> Option<&mut TransferItem> {
        self.transfers.iter_mut().find(|item| item.id == id)
    }

    fn apply_refresh(&mut self, refresh: SftpRefresh, cx: &mut Context<Self>) {
        if matches!(refresh, SftpRefresh::Remote) {
            let path = self.remote_path.clone();
            if !path.is_empty() {
                self.request_remote_list(path);
            }
        }
        if matches!(refresh, SftpRefresh::Local) {
            self.refresh_local(cx);
        }
    }

    // ---------------------------------------------------------------------
    // Local pane
    // ---------------------------------------------------------------------

    fn refresh_local(&mut self, cx: &mut Context<Self>) {
        self.local_loading = true;
        let path = self.local_path.clone();
        let requested = path.clone();
        let task = cx.background_spawn(async move { list_local_directory(&requested) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.local_path != path {
                    return;
                }
                this.local_loading = false;
                match result {
                    Ok(entries) => {
                        this.local_entries = entries;
                        this.local_selected.retain(|name| {
                            this.local_entries.iter().any(|entry| &entry.name == name)
                        });
                        this.rebuild_local_visible();
                    }
                    Err(message) => {
                        this.local_entries.clear();
                        this.local_visible.clear();
                        this.local_selected.clear();
                        this.local_anchor = None;
                        this.status = Some((message, true));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn set_local_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.local_path != path {
            self.local_selected.clear();
            self.local_anchor = None;
        }
        self.local_path_editing = false;
        self.local_path = path;
        self.status = None;
        self.refresh_local(cx);
    }

    fn navigate_local(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if path != self.local_path {
            self.local_back.push(self.local_path.clone());
            self.local_forward.clear();
        }
        self.set_local_path(path, cx);
    }

    fn local_back(&mut self, cx: &mut Context<Self>) {
        if let Some(previous) = self.local_back.pop() {
            self.local_forward.push(self.local_path.clone());
            self.set_local_path(previous, cx);
        }
    }

    fn local_forward(&mut self, cx: &mut Context<Self>) {
        if let Some(next) = self.local_forward.pop() {
            self.local_back.push(self.local_path.clone());
            self.set_local_path(next, cx);
        }
    }

    fn rebuild_local_visible(&mut self) {
        let mut entries = self.local_entries.clone();
        sort_and_filter(
            &mut entries,
            self.local_sort,
            &self.local_filter,
            self.local_show_hidden,
        );
        self.local_visible = entries;
    }

    // ---------------------------------------------------------------------
    // Remote pane
    // ---------------------------------------------------------------------

    fn request_remote_list(&mut self, path: String) {
        self.remote_loading = true;
        if self.commands.send(SftpCommand::List(path)).is_err() {
            self.remote_loading = false;
            self.remote_connected = false;
            self.connection = ConnectionState::Disconnected;
            self.status = Some((t!("sftp.status.disconnected").to_string(), true));
        }
    }

    fn set_remote_path(&mut self, path: String, cx: &mut Context<Self>) {
        if self.remote_path != path {
            self.remote_selected.clear();
            self.remote_anchor = None;
        }
        self.remote_path_editing = false;
        self.remote_path = path;
        self.status = None;
        self.request_remote_list(self.remote_path.clone());
        cx.notify();
    }

    fn navigate_remote(&mut self, path: String, cx: &mut Context<Self>) {
        if path != self.remote_path {
            self.remote_back.push(self.remote_path.clone());
            self.remote_forward.clear();
        }
        self.set_remote_path(path, cx);
    }

    fn remote_back(&mut self, cx: &mut Context<Self>) {
        if let Some(previous) = self.remote_back.pop() {
            self.remote_forward.push(self.remote_path.clone());
            self.set_remote_path(previous, cx);
        }
    }

    fn remote_forward(&mut self, cx: &mut Context<Self>) {
        if let Some(next) = self.remote_forward.pop() {
            self.remote_back.push(self.remote_path.clone());
            self.set_remote_path(next, cx);
        }
    }

    fn rebuild_remote_visible(&mut self) {
        let mut entries = self.remote_entries.clone();
        sort_and_filter(
            &mut entries,
            self.remote_sort,
            &self.remote_filter,
            self.remote_show_hidden,
        );
        self.remote_visible = entries;
    }

    // ---------------------------------------------------------------------
    // Pane accessors
    // ---------------------------------------------------------------------

    fn pane_path_string(&self, pane: ActivePane) -> String {
        match pane {
            ActivePane::Local => self.local_path.display().to_string(),
            ActivePane::Remote => {
                if self.remote_path.is_empty() {
                    "/".to_string()
                } else {
                    self.remote_path.clone()
                }
            }
        }
    }

    fn pane_visible(&self, pane: ActivePane) -> &Vec<SftpEntry> {
        match pane {
            ActivePane::Local => &self.local_visible,
            ActivePane::Remote => &self.remote_visible,
        }
    }

    fn pane_selected(&self, pane: ActivePane) -> &BTreeSet<String> {
        match pane {
            ActivePane::Local => &self.local_selected,
            ActivePane::Remote => &self.remote_selected,
        }
    }

    fn pane_selected_mut(&mut self, pane: ActivePane) -> &mut BTreeSet<String> {
        match pane {
            ActivePane::Local => &mut self.local_selected,
            ActivePane::Remote => &mut self.remote_selected,
        }
    }

    fn pane_connected(&self, pane: ActivePane) -> bool {
        match pane {
            ActivePane::Local => true,
            ActivePane::Remote => self.remote_connected,
        }
    }

    fn pane_loading(&self, pane: ActivePane) -> bool {
        match pane {
            ActivePane::Local => self.local_loading,
            ActivePane::Remote => self.remote_loading,
        }
    }

    fn pane_sort(&self, pane: ActivePane) -> SortState {
        match pane {
            ActivePane::Local => self.local_sort,
            ActivePane::Remote => self.remote_sort,
        }
    }

    fn pane_show_hidden(&self, pane: ActivePane) -> bool {
        match pane {
            ActivePane::Local => self.local_show_hidden,
            ActivePane::Remote => self.remote_show_hidden,
        }
    }

    fn pane_filter_visible(&self, pane: ActivePane) -> bool {
        match pane {
            ActivePane::Local => self.local_filter_visible,
            ActivePane::Remote => self.remote_filter_visible,
        }
    }

    fn pane_filter_input(&self, pane: ActivePane) -> Option<Entity<InputState>> {
        match pane {
            ActivePane::Local => self.local_filter_input.clone(),
            ActivePane::Remote => self.remote_filter_input.clone(),
        }
    }

    fn pane_path_editing(&self, pane: ActivePane) -> bool {
        match pane {
            ActivePane::Local => self.local_path_editing,
            ActivePane::Remote => self.remote_path_editing,
        }
    }

    fn pane_path_input(&self, pane: ActivePane) -> Option<Entity<InputState>> {
        match pane {
            ActivePane::Local => self.local_path_input.clone(),
            ActivePane::Remote => self.remote_path_input.clone(),
        }
    }

    fn pane_can_go_up(&self, pane: ActivePane) -> bool {
        match pane {
            ActivePane::Local => self.local_path.parent().is_some(),
            ActivePane::Remote => {
                self.remote_connected && self.remote_path != "/" && !self.remote_path.is_empty()
            }
        }
    }

    fn pane_can_go_back(&self, pane: ActivePane) -> bool {
        match pane {
            ActivePane::Local => !self.local_back.is_empty(),
            ActivePane::Remote => !self.remote_back.is_empty(),
        }
    }

    fn pane_can_go_forward(&self, pane: ActivePane) -> bool {
        match pane {
            ActivePane::Local => !self.local_forward.is_empty(),
            ActivePane::Remote => !self.remote_forward.is_empty(),
        }
    }

    fn pane_selected_entries(&self, pane: ActivePane) -> Vec<SftpEntry> {
        let selected = self.pane_selected(pane);
        self.pane_visible(pane)
            .iter()
            .filter(|entry| selected.contains(&entry.name))
            .cloned()
            .collect()
    }

    fn pane_quick_paths(&self, pane: ActivePane) -> Vec<(String, String)> {
        match pane {
            ActivePane::Local => {
                let home = session::home_dir().unwrap_or_else(|| PathBuf::from("/"));
                let mut paths = vec![
                    (t!("sftp.quick.home").to_string(), home.clone()),
                    (t!("sftp.quick.desktop").to_string(), home.join("Desktop")),
                    (
                        t!("sftp.quick.documents").to_string(),
                        home.join("Documents"),
                    ),
                    (
                        t!("sftp.quick.downloads").to_string(),
                        home.join("Downloads"),
                    ),
                    (t!("sftp.quick.root").to_string(), PathBuf::from("/")),
                ];
                paths.retain(|(_, path)| path.exists());
                paths
                    .into_iter()
                    .map(|(label, path)| (label, path.display().to_string()))
                    .collect()
            }
            ActivePane::Remote => {
                let mut paths = Vec::new();
                if !self.remote_home.is_empty() {
                    paths.push((t!("sftp.quick.home").to_string(), self.remote_home.clone()));
                }
                for (label, path) in [
                    ("/", "/"),
                    ("/etc", "/etc"),
                    ("/var/www", "/var/www"),
                    ("/tmp", "/tmp"),
                    ("/usr/local", "/usr/local"),
                    ("/opt", "/opt"),
                ] {
                    paths.push((label.to_string(), path.to_string()));
                }
                paths
            }
        }
    }

    fn pane_bookmarks(&self, pane: ActivePane) -> Vec<String> {
        match pane {
            ActivePane::Local => self
                .local_bookmarks
                .iter()
                .map(|path| path.display().to_string())
                .collect(),
            ActivePane::Remote => self.remote_bookmarks.clone(),
        }
    }

    fn bookmark_display_name(path: &str) -> String {
        if path == "/" {
            return "/".to_string();
        }
        Path::new(path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| path.to_string())
    }

    // ---------------------------------------------------------------------
    // Selection and opening
    // ---------------------------------------------------------------------

    fn handle_entry_click(
        &mut self,
        pane: ActivePane,
        name: &str,
        event: &gpui_kit::ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        self.active_pane = pane;
        let modifiers = event.modifiers();
        let visible_names: Vec<String> = self
            .pane_visible(pane)
            .iter()
            .map(|entry| entry.name.clone())
            .collect();
        let index = visible_names.iter().position(|entry| entry == name);

        if event.click_count() >= 2 && !modifiers.platform && !modifiers.control && !modifiers.shift
        {
            self.select_single(pane, name);
            self.open_entry(pane, name, window, cx);
            cx.notify();
            return;
        }

        if modifiers.shift {
            let anchor_index = self
                .pane_anchor(pane)
                .and_then(|anchor| visible_names.iter().position(|entry| entry == &anchor))
                .or(index);
            if let (Some(start), Some(end)) = (anchor_index, index) {
                let (low, high) = if start <= end {
                    (start, end)
                } else {
                    (end, start)
                };
                self.pane_selected_mut(pane).clear();
                for entry_name in &visible_names[low..=high] {
                    self.pane_selected_mut(pane).insert(entry_name.clone());
                }
            }
        } else if modifiers.platform || modifiers.control {
            if self.pane_selected_mut(pane).contains(name) {
                self.pane_selected_mut(pane).remove(name);
            } else {
                self.pane_selected_mut(pane).insert(name.to_string());
            }
            self.set_pane_anchor(pane, Some(name.to_string()));
        } else {
            self.select_single(pane, name);
        }
        cx.notify();
    }

    fn select_single(&mut self, pane: ActivePane, name: &str) {
        self.pane_selected_mut(pane).clear();
        self.pane_selected_mut(pane).insert(name.to_string());
        self.set_pane_anchor(pane, Some(name.to_string()));
    }

    fn pane_anchor(&self, pane: ActivePane) -> Option<String> {
        match pane {
            ActivePane::Local => self.local_anchor.clone(),
            ActivePane::Remote => self.remote_anchor.clone(),
        }
    }

    fn set_pane_anchor(&mut self, pane: ActivePane, anchor: Option<String>) {
        match pane {
            ActivePane::Local => self.local_anchor = anchor,
            ActivePane::Remote => self.remote_anchor = anchor,
        }
    }

    fn handle_entry_right_click(&mut self, pane: ActivePane, name: &str, cx: &mut Context<Self>) {
        self.active_pane = pane;
        if !self.pane_selected(pane).contains(name) {
            self.select_single(pane, name);
            cx.notify();
        }
    }

    fn open_entry(
        &mut self,
        pane: ActivePane,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self
            .pane_visible(pane)
            .iter()
            .find(|entry| entry.name == name)
            .cloned()
        else {
            return;
        };
        match pane {
            ActivePane::Local => {
                let path = self.local_path.join(&entry.name);
                if entry.is_dir {
                    self.navigate_local(path, cx);
                } else {
                    open_with_default_app(&path);
                }
            }
            ActivePane::Remote => {
                if !self.remote_connected {
                    self.status = Some((t!("sftp.error.not_connected").to_string(), true));
                    cx.notify();
                    return;
                }
                let remote = join_remote_path(&self.remote_path, &entry.name);
                if entry.is_dir {
                    self.navigate_remote(remote, cx);
                } else {
                    let _ = window;
                    self.preview_remote(remote, entry.name.clone(), cx);
                }
            }
        }
    }

    fn open_selected_with_default(&mut self, pane: ActivePane, cx: &mut Context<Self>) {
        if pane != ActivePane::Local {
            return;
        }
        for entry in self.pane_selected_entries(pane) {
            let path = self.local_path.join(&entry.name);
            open_with_default_app(&path);
        }
        cx.notify();
    }

    fn preview_selection(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.remote_selected_entries_single() else {
            self.status = Some((t!("sftp.error.select_remote").to_string(), true));
            cx.notify();
            return;
        };
        if entry.is_dir {
            self.status = Some((t!("sftp.error.preview_directory").to_string(), true));
            cx.notify();
            return;
        }
        let remote = join_remote_path(&self.remote_path, &entry.name);
        self.preview_remote(remote, entry.name.clone(), cx);
    }

    fn remote_selected_entries_single(&self) -> Option<SftpEntry> {
        let entries = self.pane_selected_entries(ActivePane::Remote);
        if entries.len() == 1 {
            entries.into_iter().next()
        } else {
            None
        }
    }

    fn preview_remote(&mut self, remote_path: String, name: String, cx: &mut Context<Self>) {
        if !self.remote_connected {
            self.status = Some((t!("sftp.error.not_connected").to_string(), true));
            cx.notify();
            return;
        }
        let request_id = self.next_request_id;
        self.next_request_id += 1;
        self.preview = Some(PreviewState {
            request_id,
            path: remote_path.clone(),
            name,
            content: None,
            hex: None,
            image: None,
            size: 0,
            modified: None,
            truncated: false,
            binary: false,
            loading: true,
            error: None,
        });
        if self
            .commands
            .send(SftpCommand::ReadFile {
                path: remote_path,
                request_id,
            })
            .is_err()
        {
            if let Some(preview) = &mut self.preview {
                preview.loading = false;
                preview.error = Some(t!("sftp.status.disconnected").to_string());
            }
        }
        cx.notify();
    }

    fn download_remote_and_open(
        &mut self,
        remote_path: String,
        name: String,
        cx: &mut Context<Self>,
    ) {
        let temp_dir = std::env::temp_dir().join("rabby-terminal-sftp");
        let _ = std::fs::create_dir_all(&temp_dir);
        let local_path = temp_dir.join(&name);
        let id = self.enqueue_transfer(
            TransferDirection::Download,
            local_path.to_string_lossy().into_owned(),
            remote_path,
            false,
            name,
            cx,
        );
        self.open_after_transfer = Some((id, local_path));
        self.preview = None;
        cx.notify();
    }

    fn save_remote_file(
        &mut self,
        path: String,
        content: String,
        expected_size: u64,
        expected_modified: Option<u32>,
        cx: &mut Context<Self>,
    ) {
        let request_id = self.next_request_id;
        self.next_request_id += 1;
        if self
            .commands
            .send(SftpCommand::WriteFile {
                path,
                content: content.into_bytes(),
                expected_size,
                expected_modified,
                request_id,
            })
            .is_err()
        {
            self.status = Some((t!("sftp.status.disconnected").to_string(), true));
        } else {
            self.status = Some((t!("sftp.status.saving").to_string(), false));
        }
        cx.notify();
    }

    // ---------------------------------------------------------------------
    // Transfers
    // ---------------------------------------------------------------------

    fn enqueue_transfer(
        &mut self,
        direction: TransferDirection,
        local: String,
        remote: String,
        is_dir: bool,
        name: String,
        cx: &mut Context<Self>,
    ) -> TransferId {
        let id = self.next_transfer_id;
        self.next_transfer_id += 1;
        let options = self.transfer_options;
        self.transfers.push(TransferItem {
            id,
            direction,
            name: name.clone(),
            local: local.clone(),
            remote: remote.clone(),
            is_dir,
            options,
            status: QueueStatus::Queued,
            transferred: 0,
            total: 0,
            files_done: 0,
            files_total: 0,
            current_file: name.clone(),
            message: None,
            speed_bps: 0.0,
            last_sample: None,
        });
        self.queue_open = true;
        if self
            .commands
            .send(SftpCommand::Transfer(TransferRequest {
                id,
                direction,
                local,
                remote,
                is_dir,
                options,
            }))
            .is_err()
        {
            if let Some(item) = self.transfer_mut(id) {
                item.status = QueueStatus::Failed;
                item.message = Some(t!("sftp.status.disconnected").to_string());
            }
            self.status = Some((t!("sftp.status.disconnected").to_string(), true));
        } else {
            self.status = Some((
                match direction {
                    TransferDirection::Upload => t!("sftp.status.uploading", name = name),
                    TransferDirection::Download => t!("sftp.status.downloading", name = name),
                },
                false,
            ));
        }
        cx.notify();
        id
    }

    fn upload_selected(&mut self, cx: &mut Context<Self>) {
        let entries = self.pane_selected_entries(ActivePane::Local);
        if entries.is_empty() {
            self.status = Some((t!("sftp.error.select_upload").to_string(), true));
            cx.notify();
            return;
        }
        if !self.remote_connected {
            self.status = Some((t!("sftp.error.not_connected").to_string(), true));
            cx.notify();
            return;
        }
        for entry in entries {
            let local = self.local_path.join(&entry.name);
            let remote = join_remote_path(&self.remote_path, &entry.name);
            self.enqueue_transfer(
                TransferDirection::Upload,
                local.to_string_lossy().into_owned(),
                remote,
                entry.is_dir,
                entry.name,
                cx,
            );
        }
    }

    fn download_selected(&mut self, cx: &mut Context<Self>) {
        let entries = self.pane_selected_entries(ActivePane::Remote);
        if entries.is_empty() {
            self.status = Some((t!("sftp.error.select_download").to_string(), true));
            cx.notify();
            return;
        }
        if !self.remote_connected {
            self.status = Some((t!("sftp.error.not_connected").to_string(), true));
            cx.notify();
            return;
        }
        for entry in entries {
            let remote = join_remote_path(&self.remote_path, &entry.name);
            let local = self.local_path.join(&entry.name);
            self.enqueue_transfer(
                TransferDirection::Download,
                local.to_string_lossy().into_owned(),
                remote,
                entry.is_dir,
                entry.name,
                cx,
            );
        }
    }

    fn upload_external_paths(&mut self, paths: &ExternalPaths, cx: &mut Context<Self>) {
        if !self.remote_connected {
            self.status = Some((t!("sftp.error.not_connected").to_string(), true));
            cx.notify();
            return;
        }
        for path in paths.paths() {
            let metadata = match std::fs::metadata(path) {
                Ok(metadata) => metadata,
                Err(error) => {
                    self.status = Some((format!("{error}"), true));
                    continue;
                }
            };
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string_lossy().into_owned());
            let remote = join_remote_path(&self.remote_path, &name);
            self.enqueue_transfer(
                TransferDirection::Upload,
                path.to_string_lossy().into_owned(),
                remote,
                metadata.is_dir(),
                name,
                cx,
            );
        }
    }

    /// Copy files/folders dropped from the OS file manager into the local pane.
    fn copy_external_paths_to_local(&mut self, paths: &ExternalPaths, cx: &mut Context<Self>) {
        let sources: Vec<PathBuf> = paths.paths().iter().map(PathBuf::from).collect();
        if sources.is_empty() {
            return;
        }
        let dest_root = self.local_path.clone();
        self.status = Some((t!("sftp.status.copying_local").to_string(), false));
        cx.notify();
        let task = cx.background_spawn(async move {
            let mut copied = 0usize;
            let mut errors = Vec::new();
            for source in sources {
                match copy_local_path(&source, &dest_root) {
                    Ok(()) => copied += 1,
                    Err(error) => errors.push(format!("{}: {error}", source.display())),
                }
            }
            (copied, errors)
        });
        cx.spawn(async move |this, cx| {
            let (copied, errors) = task.await;
            let _ = this.update(cx, |this, cx| {
                if errors.is_empty() {
                    this.status = Some((
                        t!("sftp.status.copied_local", count = copied).to_string(),
                        false,
                    ));
                } else {
                    this.status = Some((
                        format!("{}: {}", t!("sftp.error.copy_local"), errors.join("; ")),
                        true,
                    ));
                }
                this.refresh_local(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn retry_transfer(&mut self, id: TransferId, cx: &mut Context<Self>) {
        if self
            .transfers
            .iter()
            .find(|item| item.id == id)
            .map(|item| item.is_active())
            .unwrap_or(true)
        {
            return;
        }
        let new_id = self.next_transfer_id;
        self.next_transfer_id += 1;
        let Some(item) = self.transfer_mut(id) else {
            return;
        };
        let mut request = item.retry_request();
        request.id = new_id;
        item.id = new_id;
        item.status = QueueStatus::Queued;
        item.transferred = 0;
        item.speed_bps = 0.0;
        item.last_sample = None;
        item.message = None;
        item.current_file = item.name.clone();
        if self.commands.send(SftpCommand::Transfer(request)).is_err() {
            if let Some(item) = self.transfer_mut(new_id) {
                item.status = QueueStatus::Failed;
                item.message = Some(t!("sftp.status.disconnected").to_string());
            }
        }
        cx.notify();
    }

    fn resolve_conflict(&mut self, choice: ConflictChoice, cx: &mut Context<Self>) {
        let Some(conflict) = self.conflicts.first() else {
            return;
        };
        let resolution = ConflictResolution {
            choice,
            apply_to_all: conflict.apply_to_all,
        };
        let id = conflict.id;
        let _ = self
            .commands
            .send(SftpCommand::ResolveConflict { id, resolution });
        self.conflicts.remove(0);
        cx.notify();
    }

    // ---------------------------------------------------------------------
    // Directory management
    // ---------------------------------------------------------------------

    fn open_dialog(
        &mut self,
        kind: SftpDialogKind,
        pane: ActivePane,
        prefill: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if pane == ActivePane::Remote && !self.remote_connected {
            return;
        }
        let selected: Vec<String> = self.pane_selected(pane).iter().cloned().collect();
        if matches!(kind, SftpDialogKind::Rename | SftpDialogKind::Move) && selected.len() != 1 {
            self.status = Some((
                match pane {
                    ActivePane::Local => t!("sftp.error.select_local").to_string(),
                    ActivePane::Remote => t!("sftp.error.select_remote").to_string(),
                },
                true,
            ));
            cx.notify();
            return;
        }
        if kind == SftpDialogKind::Delete && selected.is_empty() {
            self.status = Some((
                match pane {
                    ActivePane::Local => t!("sftp.error.select_local").to_string(),
                    ActivePane::Remote => t!("sftp.error.select_remote").to_string(),
                },
                true,
            ));
            cx.notify();
            return;
        }
        self.active_pane = pane;
        self.dialog = Some(SftpDialog {
            kind,
            pane,
            error: None,
        });

        let input = match &self.dialog_input {
            Some(input) => input.clone(),
            None => {
                let input = cx.new(|cx| InputState::new(window, cx));
                self.dialog_input = Some(input.clone());
                input
            }
        };
        input.update(cx, |state, cx| {
            state.set_placeholder(kind.placeholder(), window, cx);
            state.set_value(prefill, window, cx);
        });

        let view = cx.entity();
        if kind == SftpDialogKind::Delete {
            window.open_alert_dialog(cx, move |alert, _, _| {
                let confirm_view = view.clone();
                let close_view = view.clone();
                let close_view2 = view.clone();
                let description = if selected.len() > 1 {
                    t!("sftp.confirm_delete_many", count = selected.len())
                } else {
                    let name = selected.first().cloned().unwrap_or_default();
                    t!("sftp.confirm_delete", name = name)
                };
                alert
                    .title(kind.title(pane))
                    .description(description)
                    .confirm()
                    .ok_text(kind.confirm_label())
                    .ok_variant(gpui_kit::component::button::ButtonVariant::Danger)
                    .on_ok(move |_, _, cx| {
                        confirm_view.update(cx, |this, cx| {
                            this.submit_dialog(cx);
                        });
                        true
                    })
                    .on_cancel(move |_, _, cx| {
                        close_view.update(cx, |this, cx| {
                            this.dialog = None;
                            cx.notify();
                        });
                        true
                    })
                    .on_close(move |_, _, cx| {
                        close_view2.update(cx, |this, cx| {
                            this.dialog = None;
                            cx.notify();
                        });
                    })
            });
        } else {
            let initial_focus = Cell::new(true);
            window.open_dialog(cx, move |dialog, window, cx| {
                let confirm_view = view.clone();
                let close_view = view.clone();
                if initial_focus.replace(false) {
                    input.focus_handle(cx).focus(window, cx);
                }
                let error = confirm_view
                    .read(cx)
                    .dialog
                    .as_ref()
                    .and_then(|dialog| dialog.error.clone());
                dialog
                    .title(kind.title(pane))
                    .w(px(460.0))
                    .child(
                        v_flex()
                            .gap_3()
                            .child(Input::new(&input))
                            .when_some(error, |el, error| {
                                el.child(Alert::error("sftp-dialog-error", error))
                            })
                            .child(
                                Label::new(t!("sftp.dialog.hint"))
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground),
                            ),
                    )
                    .footer(
                        DialogFooter::new()
                            .child(crate::dialog_ui::close_button(
                                t!("sftp.common.cancel"),
                                crate::dialog_ui::button_width(&[
                                    t!("sftp.common.cancel"),
                                    kind.confirm_label(),
                                ]),
                            ))
                            .child(crate::dialog_ui::action_button(
                                Button::new("sftp-dialog-confirm")
                                    .label(kind.confirm_label())
                                    .primary(),
                                crate::dialog_ui::button_width(&[
                                    t!("sftp.common.cancel"),
                                    kind.confirm_label(),
                                ]),
                            )),
                    )
                    .on_ok(move |_, _, cx| {
                        confirm_view.update(cx, |this, cx| this.submit_dialog(cx))
                    })
                    .on_close(move |_, _, cx| {
                        close_view.update(cx, |this, cx| {
                            this.dialog = None;
                            cx.notify();
                        });
                    })
            });
        }
        cx.notify();
    }

    fn submit_dialog(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(dialog) = self.dialog.take() else {
            return true;
        };
        let input = self
            .dialog_input
            .as_ref()
            .map(|input| input.read(cx).value().trim().to_string())
            .unwrap_or_default();

        if dialog.pane == ActivePane::Local {
            return self.submit_local_dialog(dialog, &input, cx);
        }

        let validation_error = match dialog.kind {
            SftpDialogKind::NewFolder => match validate_entry_name(&input) {
                Err(message) => Some(message.to_string()),
                Ok(()) => {
                    let path = join_remote_path(&self.remote_path, &input);
                    if self.commands.send(SftpCommand::CreateDir(path)).is_err() {
                        Some(t!("sftp.status.disconnected").to_string())
                    } else {
                        self.status = Some((t!("sftp.status.creating_folder").to_string(), false));
                        None
                    }
                }
            },
            SftpDialogKind::Rename => {
                let selected = self.remote_selected_entries_single();
                match (selected, validate_entry_name(&input)) {
                    (None, _) => Some(t!("sftp.error.select_remote").to_string()),
                    (Some(_), Err(message)) => Some(message.to_string()),
                    (Some(entry), Ok(())) => {
                        if entry.name == input {
                            None
                        } else {
                            let old = join_remote_path(&self.remote_path, &entry.name);
                            let new = join_remote_path(&self.remote_path, &input);
                            if self
                                .commands
                                .send(SftpCommand::Rename { old, new })
                                .is_err()
                            {
                                Some(t!("sftp.status.disconnected").to_string())
                            } else {
                                self.status = Some((t!("sftp.status.renaming").to_string(), false));
                                None
                            }
                        }
                    }
                }
            }
            SftpDialogKind::Move => {
                let selected = self.remote_selected_entries_single();
                match selected {
                    None => Some(t!("sftp.error.select_remote").to_string()),
                    Some(entry) => {
                        if input.is_empty() {
                            Some(t!("sftp.dialog.error_target_required").to_string())
                        } else {
                            let target_dir = self.expand_remote_input(&input);
                            let old = join_remote_path(&self.remote_path, &entry.name);
                            let new = join_remote_path(&target_dir, &entry.name);
                            if new == old {
                                None
                            } else if self
                                .commands
                                .send(SftpCommand::Rename { old, new })
                                .is_err()
                            {
                                Some(t!("sftp.status.disconnected").to_string())
                            } else {
                                self.status = Some((t!("sftp.status.moving").to_string(), false));
                                None
                            }
                        }
                    }
                }
            }
            SftpDialogKind::Delete => {
                let entries = self.pane_selected_entries(ActivePane::Remote);
                if entries.is_empty() {
                    Some(t!("sftp.error.select_remote").to_string())
                } else {
                    let targets: Vec<RemoteTarget> = entries
                        .into_iter()
                        .map(|entry| RemoteTarget {
                            path: join_remote_path(&self.remote_path, &entry.name),
                            is_dir: entry.is_dir,
                        })
                        .collect();
                    if self.commands.send(SftpCommand::Delete { targets }).is_err() {
                        Some(t!("sftp.status.disconnected").to_string())
                    } else {
                        self.status = Some((t!("sftp.status.deleting").to_string(), false));
                        None
                    }
                }
            }
        };

        if let Some(message) = validation_error {
            if dialog.kind == SftpDialogKind::Delete {
                self.status = Some((message, true));
                cx.notify();
                return true;
            }
            self.dialog = Some(SftpDialog {
                kind: dialog.kind,
                pane: dialog.pane,
                error: Some(message),
            });
            cx.notify();
            return false;
        }
        cx.notify();
        true
    }

    fn submit_local_dialog(
        &mut self,
        dialog: SftpDialog,
        input: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let error = match dialog.kind {
            SftpDialogKind::NewFolder => match validate_entry_name(input) {
                Err(message) => Some(message.to_string()),
                Ok(()) => {
                    let path = self.local_path.join(input);
                    match std::fs::create_dir(&path) {
                        Ok(()) => {
                            self.status = Some((
                                t!("sftp.session.status.folder_created", path = path.display()),
                                false,
                            ));
                            self.refresh_local(cx);
                            None
                        }
                        Err(err) => Some(format!("{err}")),
                    }
                }
            },
            SftpDialogKind::Rename => {
                let selected = self.pane_selected_entries(ActivePane::Local);
                match (selected.into_iter().next(), validate_entry_name(input)) {
                    (None, _) => Some(t!("sftp.error.select_local").to_string()),
                    (Some(_), Err(message)) => Some(message.to_string()),
                    (Some(entry), Ok(())) => {
                        if entry.name == input {
                            None
                        } else {
                            let old = self.local_path.join(&entry.name);
                            let new = self.local_path.join(input);
                            match std::fs::rename(&old, &new) {
                                Ok(()) => {
                                    self.status = Some((
                                        t!("sftp.session.status.renamed", new = input),
                                        false,
                                    ));
                                    self.pane_selected_mut(ActivePane::Local).clear();
                                    self.pane_selected_mut(ActivePane::Local)
                                        .insert(input.to_string());
                                    self.refresh_local(cx);
                                    None
                                }
                                Err(err) => Some(format!("{err}")),
                            }
                        }
                    }
                }
            }
            SftpDialogKind::Move => Some(t!("sftp.error.move_remote_only").to_string()),
            SftpDialogKind::Delete => {
                let entries = self.pane_selected_entries(ActivePane::Local);
                if entries.is_empty() {
                    Some(t!("sftp.error.select_local").to_string())
                } else {
                    let mut errors = Vec::new();
                    let mut deleted = 0usize;
                    for entry in &entries {
                        let path = self.local_path.join(&entry.name);
                        let result = if entry.is_dir {
                            std::fs::remove_dir_all(&path)
                        } else {
                            std::fs::remove_file(&path)
                        };
                        match result {
                            Ok(()) => deleted += 1,
                            Err(err) => errors.push(format!("{}: {err}", entry.name)),
                        }
                    }
                    if errors.is_empty() {
                        self.status = Some((
                            t!("sftp.session.status.deleted_count", count = deleted),
                            false,
                        ));
                        self.pane_selected_mut(ActivePane::Local).clear();
                        self.local_anchor = None;
                        self.refresh_local(cx);
                        None
                    } else {
                        Some(errors.join("; "))
                    }
                }
            }
        };

        if let Some(message) = error {
            if dialog.kind == SftpDialogKind::Delete {
                self.status = Some((message, true));
                cx.notify();
                return true;
            }
            self.dialog = Some(SftpDialog {
                kind: dialog.kind,
                pane: ActivePane::Local,
                error: Some(message),
            });
            cx.notify();
            return false;
        }
        cx.notify();
        true
    }

    fn begin_path_edit(&mut self, pane: ActivePane, window: &mut Window, cx: &mut Context<Self>) {
        if pane == ActivePane::Remote && !self.remote_connected {
            return;
        }
        let current = self.pane_path_string(pane);
        match pane {
            ActivePane::Local => {
                self.local_path_editing = true;
                let input = self.ensure_local_path_input(window, cx);
                input.update(cx, |state, cx| {
                    state.set_value(current, window, cx);
                });
                input.focus_handle(cx).focus(window, cx);
            }
            ActivePane::Remote => {
                self.remote_path_editing = true;
                let input = self.ensure_remote_path_input(window, cx);
                input.update(cx, |state, cx| {
                    state.set_value(current, window, cx);
                });
                input.focus_handle(cx).focus(window, cx);
            }
        }
        cx.notify();
    }

    fn ensure_local_path_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(input) = &self.local_path_input {
            return input.clone();
        }
        let input = cx
            .new(|cx| InputState::new(window, cx).placeholder(t!("sftp.dialog.placeholder_path")));
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this, input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    let value = input.read(cx).value().trim().to_string();
                    this.local_path_editing = false;
                    window.focus(&this.focus_handle, cx);
                    if !value.is_empty() {
                        let target = expand_local_path(&value, &this.local_path);
                        this.navigate_local(target, cx);
                    }
                    cx.notify();
                }
            },
        );
        self._subscriptions.push(subscription);
        self.local_path_input = Some(input.clone());
        input
    }

    fn ensure_remote_path_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(input) = &self.remote_path_input {
            return input.clone();
        }
        let input = cx
            .new(|cx| InputState::new(window, cx).placeholder(t!("sftp.dialog.placeholder_path")));
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this, input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    let value = input.read(cx).value().trim().to_string();
                    this.remote_path_editing = false;
                    window.focus(&this.focus_handle, cx);
                    if !value.is_empty() {
                        let target = this.expand_remote_input(&value);
                        this.navigate_remote(target, cx);
                    }
                    cx.notify();
                }
            },
        );
        self._subscriptions.push(subscription);
        self.remote_path_input = Some(input.clone());
        input
    }

    // ---------------------------------------------------------------------
    // Chmod dialog
    // ---------------------------------------------------------------------

    fn open_chmod_dialog(
        &mut self,
        pane: ActivePane,
        entry: SftpEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = match pane {
            ActivePane::Local => self.local_path.join(&entry.name).display().to_string(),
            ActivePane::Remote => join_remote_path(&self.remote_path, &entry.name),
        };
        let mode = entry
            .permissions
            .unwrap_or(if entry.is_dir { 0o755 } else { 0o644 })
            & 0o777;
        self.chmod_dialog = Some(ChmodDialog {
            pane,
            path,
            error: None,
        });
        let input = match &self.chmod_input {
            Some(input) => input.clone(),
            None => {
                let input = cx.new(|cx| {
                    InputState::new(window, cx).placeholder(t!("sftp.chmod.placeholder"))
                });
                self.chmod_input = Some(input.clone());
                input
            }
        };
        input.update(cx, |state, cx| {
            state.set_value(format!("{mode:o}"), window, cx);
        });
        let view = cx.entity();
        let initial_focus = Cell::new(true);
        let title_name = entry.name.clone();
        window.open_dialog(cx, move |dialog, window, cx| {
            if initial_focus.replace(false) {
                input.focus_handle(cx).focus(window, cx);
            }
            let error = view
                .read(cx)
                .chmod_dialog
                .as_ref()
                .and_then(|dialog| dialog.error.clone());
            let confirm_view = view.clone();
            let close_view = view.clone();
            dialog
                .title(t!("sftp.chmod.title", name = title_name))
                .w(px(380.0))
                .child(
                    v_flex()
                        .gap_3()
                        .child(Label::new(t!("sftp.chmod.prompt")).text_xs())
                        .child(Input::new(&input))
                        .when_some(error, |el, error| {
                            el.child(Alert::error("sftp-chmod-error", error))
                        }),
                )
                .footer(
                    DialogFooter::new()
                        .child(crate::dialog_ui::close_button(
                            t!("sftp.common.cancel"),
                            crate::dialog_ui::button_width(&[
                                t!("sftp.common.cancel"),
                                t!("sftp.dialog.confirm"),
                            ]),
                        ))
                        .child(crate::dialog_ui::action_button(
                            Button::new("sftp-chmod-confirm")
                                .label(t!("sftp.dialog.confirm"))
                                .primary(),
                            crate::dialog_ui::button_width(&[
                                t!("sftp.common.cancel"),
                                t!("sftp.dialog.confirm"),
                            ]),
                        )),
                )
                .on_ok(move |_, _, cx| confirm_view.update(cx, |this, cx| this.submit_chmod(cx)))
                .on_close(move |_, _, cx| {
                    close_view.update(cx, |this, cx| {
                        this.chmod_dialog = None;
                        cx.notify();
                    });
                })
        });
        cx.notify();
    }

    fn submit_chmod(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(dialog) = self.chmod_dialog.take() else {
            return true;
        };
        let raw = self
            .chmod_input
            .as_ref()
            .map(|input| input.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let mode = u32::from_str_radix(&raw, 8)
            .ok()
            .filter(|mode| *mode <= 0o7777);
        let Some(mode) = mode else {
            self.chmod_dialog = Some(ChmodDialog {
                error: Some(t!("sftp.chmod.invalid").to_string()),
                ..dialog
            });
            cx.notify();
            return false;
        };
        match dialog.pane {
            ActivePane::Local => match set_local_permissions(Path::new(&dialog.path), mode) {
                Ok(()) => {
                    self.status = Some((
                        t!(
                            "sftp.session.status.permissions_changed",
                            path = dialog.path,
                            mode = format!("{mode:o}")
                        ),
                        false,
                    ));
                    self.refresh_local(cx);
                }
                Err(error) => {
                    self.status =
                        Some((format!("{}: {error}", t!("sftp.session.error.chmod")), true));
                }
            },
            ActivePane::Remote => {
                if self
                    .commands
                    .send(SftpCommand::Chmod {
                        path: dialog.path,
                        mode,
                    })
                    .is_err()
                {
                    self.status = Some((t!("sftp.status.disconnected").to_string(), true));
                } else {
                    self.status = Some((t!("sftp.status.chmodding").to_string(), false));
                }
            }
        }
        cx.notify();
        true
    }

    // ---------------------------------------------------------------------
    // Filter inputs
    // ---------------------------------------------------------------------

    fn toggle_filter(&mut self, pane: ActivePane, window: &mut Window, cx: &mut Context<Self>) {
        match pane {
            ActivePane::Local => {
                self.local_filter_visible = !self.local_filter_visible;
                if self.local_filter_visible {
                    let input = self.ensure_local_filter_input(window, cx);
                    input.focus_handle(cx).focus(window, cx);
                } else {
                    self.local_filter.clear();
                    if let Some(input) = &self.local_filter_input {
                        input.update(cx, |state, cx| state.set_value("", window, cx));
                    }
                    self.rebuild_local_visible();
                }
            }
            ActivePane::Remote => {
                self.remote_filter_visible = !self.remote_filter_visible;
                if self.remote_filter_visible {
                    let input = self.ensure_remote_filter_input(window, cx);
                    input.focus_handle(cx).focus(window, cx);
                } else {
                    self.remote_filter.clear();
                    if let Some(input) = &self.remote_filter_input {
                        input.update(cx, |state, cx| state.set_value("", window, cx));
                    }
                    self.rebuild_remote_visible();
                }
            }
        }
        cx.notify();
    }

    fn ensure_local_filter_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(input) = &self.local_filter_input {
            return input.clone();
        }
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t!("sftp.filter.placeholder")));
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this, input, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.local_filter = input.read(cx).value().to_string();
                    this.rebuild_local_visible();
                    cx.notify();
                }
            },
        );
        self._subscriptions.push(subscription);
        self.local_filter_input = Some(input.clone());
        input
    }

    fn ensure_remote_filter_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(input) = &self.remote_filter_input {
            return input.clone();
        }
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t!("sftp.filter.placeholder")));
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this, input, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.remote_filter = input.read(cx).value().to_string();
                    this.rebuild_remote_visible();
                    cx.notify();
                }
            },
        );
        self._subscriptions.push(subscription);
        self.remote_filter_input = Some(input.clone());
        input
    }

    // ---------------------------------------------------------------------
    // Keyboard navigation
    // ---------------------------------------------------------------------

    fn move_active_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let pane = self.active_pane;
        let entries = self.pane_visible(pane).clone();
        if entries.is_empty() {
            return;
        }
        let current =
            self.pane_anchor(pane)
                .and_then(|anchor| entries.iter().position(|entry| entry.name == anchor))
                .or_else(|| {
                    self.pane_selected(pane).iter().next().and_then(|selected| {
                        entries.iter().position(|entry| &entry.name == selected)
                    })
                });
        let next = match (current, delta.is_negative()) {
            (None, false) => 0,
            (None, true) => entries.len() - 1,
            (Some(index), false) => (index + 1).min(entries.len() - 1),
            (Some(index), true) => index.saturating_sub(1),
        };
        let name = entries[next].name.clone();
        self.select_single(pane, &name);
        let visual_index = next + usize::from(self.pane_can_go_up(pane));
        match pane {
            ActivePane::Local => self
                .local_scroll
                .scroll_to_item(visual_index, ScrollStrategy::Nearest),
            ActivePane::Remote => self
                .remote_scroll
                .scroll_to_item(visual_index, ScrollStrategy::Nearest),
        }
        cx.notify();
    }

    fn select_all_active(&mut self, cx: &mut Context<Self>) {
        let pane = self.active_pane;
        let names: Vec<String> = self
            .pane_visible(pane)
            .iter()
            .map(|entry| entry.name.clone())
            .collect();
        let selected = self.pane_selected_mut(pane);
        selected.clear();
        selected.extend(names);
        cx.notify();
    }

    fn go_up_active(&mut self, cx: &mut Context<Self>) {
        self.go_up_pane(self.active_pane, cx);
    }

    fn go_up_pane(&mut self, pane: ActivePane, cx: &mut Context<Self>) {
        match pane {
            ActivePane::Local => {
                if let Some(parent) = self.local_path.parent() {
                    let parent = parent.to_path_buf();
                    self.navigate_local(parent, cx);
                }
            }
            ActivePane::Remote => {
                if self.remote_connected && self.remote_path != "/" && !self.remote_path.is_empty()
                {
                    let parent = parent_remote_path(&self.remote_path);
                    self.navigate_remote(parent, cx);
                }
            }
        }
    }

    fn open_active_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.active_pane;
        if let Some(entry) = self.pane_selected_entries(pane).into_iter().next() {
            self.open_entry(pane, &entry.name, window, cx);
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dialog.is_some() || self.chmod_dialog.is_some() || self.preview.is_some() {
            if event.keystroke.key == "escape" && self.preview.is_some() {
                self.preview = None;
                cx.notify();
            }
            return;
        }
        if !self.conflicts.is_empty() && event.keystroke.key == "escape" {
            self.resolve_conflict(ConflictChoice::Cancel, cx);
            return;
        }
        if !self.focus_handle.is_focused(window) {
            return;
        }
        if self.pane_path_editing(self.active_pane) {
            if event.keystroke.key == "escape" {
                match self.active_pane {
                    ActivePane::Local => self.local_path_editing = false,
                    ActivePane::Remote => self.remote_path_editing = false,
                }
                window.focus(&self.focus_handle, cx);
                cx.notify();
            }
            return;
        }
        let modifiers = event.keystroke.modifiers;
        let secondary = modifiers.platform || modifiers.control;
        if secondary {
            match event.keystroke.key.as_str() {
                "l" => {
                    self.begin_path_edit(self.active_pane, window, cx);
                    return;
                }
                "f" => {
                    self.toggle_filter(self.active_pane, window, cx);
                    return;
                }
                "a" => {
                    self.select_all_active(cx);
                    return;
                }
                "r" => {
                    match self.active_pane {
                        ActivePane::Local => self.refresh_local(cx),
                        ActivePane::Remote => {
                            let path = self.remote_path.clone();
                            if !path.is_empty() {
                                self.request_remote_list(path);
                            }
                        }
                    }
                    cx.notify();
                    return;
                }
                "up" => {
                    self.go_up_active(cx);
                    return;
                }
                "c" if modifiers.shift => {
                    self.copy_selected_paths(cx);
                    return;
                }
                _ => {}
            }
        }
        match event.keystroke.key.as_str() {
            "tab" => {
                self.active_pane = match self.active_pane {
                    ActivePane::Local => ActivePane::Remote,
                    ActivePane::Remote => ActivePane::Local,
                };
                cx.notify();
            }
            "up" => self.move_active_selection(-1, cx),
            "down" => self.move_active_selection(1, cx),
            "backspace" => self.go_up_active(cx),
            "enter" => self.open_active_selection(window, cx),
            "delete" => {
                let pane = self.active_pane;
                self.open_dialog(SftpDialogKind::Delete, pane, String::new(), window, cx);
            }
            "f2" => {
                let pane = self.active_pane;
                if let Some(entry) = self.pane_selected_entries(pane).into_iter().next() {
                    self.open_dialog(SftpDialogKind::Rename, pane, entry.name, window, cx);
                }
            }
            "f5" => match self.active_pane {
                ActivePane::Local => self.refresh_local(cx),
                ActivePane::Remote => {
                    let path = self.remote_path.clone();
                    if !path.is_empty() {
                        self.request_remote_list(path);
                    }
                    cx.notify();
                }
            },
            "escape" => {
                if self.queue_open {
                    self.queue_open = false;
                    cx.notify();
                }
                if self.active_pane == ActivePane::Remote && self.remote_filter_visible {
                    self.toggle_filter(ActivePane::Remote, window, cx);
                } else if self.active_pane == ActivePane::Local && self.local_filter_visible {
                    self.toggle_filter(ActivePane::Local, window, cx);
                }
            }
            key => {
                if !secondary && !modifiers.alt && key.chars().count() == 1 {
                    if let Some(ch) = key.chars().next() {
                        self.jump_to_char(ch, cx);
                    }
                }
            }
        }
    }

    fn jump_to_char(&mut self, ch: char, cx: &mut Context<Self>) {
        let pane = self.active_pane;
        let entries = self.pane_visible(pane).clone();
        if entries.is_empty() {
            return;
        }
        let lower = ch.to_lowercase().next().unwrap_or(ch);
        let start = self
            .pane_anchor(pane)
            .and_then(|anchor| entries.iter().position(|entry| entry.name == anchor))
            .map(|index| index + 1)
            .unwrap_or(0);
        let mut found = None;
        for offset in 0..entries.len() {
            let index = (start + offset) % entries.len();
            if entries[index]
                .name
                .chars()
                .next()
                .map(|first| first.to_lowercase().next().unwrap_or(first) == lower)
                .unwrap_or(false)
            {
                found = Some(index);
                break;
            }
        }
        if let Some(index) = found {
            let name = entries[index].name.clone();
            self.select_single(pane, &name);
            let visual_index = index + usize::from(self.pane_can_go_up(pane));
            match pane {
                ActivePane::Local => self
                    .local_scroll
                    .scroll_to_item(visual_index, ScrollStrategy::Nearest),
                ActivePane::Remote => self
                    .remote_scroll
                    .scroll_to_item(visual_index, ScrollStrategy::Nearest),
            }
            cx.notify();
        }
    }

    fn toggle_sort(&mut self, pane: ActivePane, key: SortKey, cx: &mut Context<Self>) {
        let sort = match pane {
            ActivePane::Local => &mut self.local_sort,
            ActivePane::Remote => &mut self.remote_sort,
        };
        if sort.key == key {
            sort.ascending = !sort.ascending;
        } else {
            sort.key = key;
            sort.ascending = true;
        }
        match pane {
            ActivePane::Local => self.rebuild_local_visible(),
            ActivePane::Remote => self.rebuild_remote_visible(),
        }
        cx.notify();
    }

    fn toggle_hidden(&mut self, pane: ActivePane, cx: &mut Context<Self>) {
        match pane {
            ActivePane::Local => {
                self.local_show_hidden = !self.local_show_hidden;
                self.rebuild_local_visible();
            }
            ActivePane::Remote => {
                self.remote_show_hidden = !self.remote_show_hidden;
                self.rebuild_remote_visible();
            }
        }
        cx.notify();
    }

    // ---------------------------------------------------------------------
    // Misc actions
    // ---------------------------------------------------------------------

    fn copy_selected_paths(&mut self, cx: &mut Context<Self>) {
        let pane = self.active_pane;
        let paths: Vec<String> = self
            .pane_selected_entries(pane)
            .into_iter()
            .map(|entry| match pane {
                ActivePane::Local => self.local_path.join(&entry.name).display().to_string(),
                ActivePane::Remote => join_remote_path(&self.remote_path, &entry.name),
            })
            .collect();
        if paths.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(paths.join("\n")));
        self.status = Some((t!("sftp.status.copied_paths").to_string(), false));
        cx.notify();
    }

    fn copy_text(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.status = Some((t!("sftp.status.copied_paths").to_string(), false));
        cx.notify();
    }

    fn duplicate_selection(&mut self, cx: &mut Context<Self>) {
        if !self.remote_connected {
            return;
        }
        let Some(entry) = self.remote_selected_entries_single() else {
            self.status = Some((t!("sftp.error.select_remote").to_string(), true));
            cx.notify();
            return;
        };
        let new_name = duplicate_remote_name(&self.remote_entries, &entry.name);
        let source = join_remote_path(&self.remote_path, &entry.name);
        let dest = join_remote_path(&self.remote_path, &new_name);
        if self
            .commands
            .send(SftpCommand::Copy { source, dest })
            .is_err()
        {
            self.status = Some((t!("sftp.status.disconnected").to_string(), true));
        } else {
            self.status = Some((t!("sftp.status.copying_remote").to_string(), false));
        }
        cx.notify();
    }

    fn move_selection(&mut self, pane: ActivePane, window: &mut Window, cx: &mut Context<Self>) {
        let prefill = self.remote_path.clone();
        self.open_dialog(SftpDialogKind::Move, pane, prefill, window, cx);
    }

    fn rename_selection(&mut self, pane: ActivePane, window: &mut Window, cx: &mut Context<Self>) {
        let entries = self.pane_selected_entries(pane);
        if entries.len() != 1 {
            self.status = Some((
                match pane {
                    ActivePane::Local => t!("sftp.error.select_local").to_string(),
                    ActivePane::Remote => t!("sftp.error.select_remote").to_string(),
                },
                true,
            ));
            cx.notify();
            return;
        }
        let entry = entries.into_iter().next().unwrap();
        self.open_dialog(SftpDialogKind::Rename, pane, entry.name, window, cx);
    }

    fn chmod_selection(&mut self, pane: ActivePane, window: &mut Window, cx: &mut Context<Self>) {
        let entries = self.pane_selected_entries(pane);
        if entries.len() != 1 {
            self.status = Some((
                match pane {
                    ActivePane::Local => t!("sftp.error.select_local").to_string(),
                    ActivePane::Remote => t!("sftp.error.select_remote").to_string(),
                },
                true,
            ));
            cx.notify();
            return;
        }
        let entry = entries.into_iter().next().unwrap();
        self.open_chmod_dialog(pane, entry, window, cx);
    }

    fn delete_selection(&mut self, pane: ActivePane, window: &mut Window, cx: &mut Context<Self>) {
        self.open_dialog(SftpDialogKind::Delete, pane, String::new(), window, cx);
    }

    fn open_terminal_for_selection(&mut self, pane: ActivePane, cx: &mut Context<Self>) {
        match pane {
            ActivePane::Local => {
                let entries = self.pane_selected_entries(pane);
                let path = entries
                    .iter()
                    .find(|entry| entry.is_dir)
                    .map(|entry| self.local_path.join(&entry.name))
                    .unwrap_or_else(|| self.local_path.clone());
                self.open_local_terminal(path, cx);
            }
            ActivePane::Remote => {
                let entries = self.pane_selected_entries(pane);
                let dir = entries
                    .iter()
                    .find(|entry| entry.is_dir)
                    .map(|entry| join_remote_path(&self.remote_path, &entry.name))
                    .unwrap_or_else(|| self.remote_path.clone());
                self.open_remote_terminal(dir, cx);
            }
        }
    }

    fn open_terminal_current_dir(&mut self, pane: ActivePane, cx: &mut Context<Self>) {
        match pane {
            ActivePane::Local => {
                let path = self.local_path.clone();
                self.open_local_terminal(path, cx);
            }
            ActivePane::Remote => {
                let dir = self.remote_path.clone();
                self.open_remote_terminal(dir, cx);
            }
        }
    }

    fn open_local_terminal(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.clone() else {
            return;
        };
        let _ = workspace.update(cx, |workspace, cx| {
            workspace.open_local_terminal_at(&path, cx);
        });
    }

    fn open_remote_terminal(&mut self, dir: String, cx: &mut Context<Self>) {
        let (Some(workspace), Some(profile)) = (self.workspace.clone(), self.profile.clone())
        else {
            return;
        };
        let _ = workspace.update(cx, |workspace, cx| {
            workspace.open_ssh_terminal_at(&profile, &dir, cx);
        });
    }

    fn reveal_in_finder(&mut self, pane: ActivePane, cx: &mut Context<Self>) {
        if pane != ActivePane::Local {
            return;
        }
        let entries = self.pane_selected_entries(pane);
        let path = entries
            .first()
            .map(|entry| self.local_path.join(&entry.name))
            .unwrap_or_else(|| self.local_path.clone());
        reveal_path(&path);
        cx.notify();
    }

    fn add_bookmark(&mut self, pane: ActivePane, cx: &mut Context<Self>) {
        let current = self.pane_path_string(pane);
        if current.is_empty() {
            return;
        }
        match pane {
            ActivePane::Local => {
                let path = self.local_path.clone();
                if !self.local_bookmarks.contains(&path) {
                    self.local_bookmarks.push(path);
                    self.persist.local_bookmarks = self
                        .local_bookmarks
                        .iter()
                        .map(|path| path.display().to_string())
                        .collect();
                    self.persist.save();
                }
            }
            ActivePane::Remote => {
                if !self.remote_bookmarks.contains(&current) {
                    self.remote_bookmarks.push(current);
                    self.persist
                        .remote_bookmarks
                        .insert(self.host_label.clone(), self.remote_bookmarks.clone());
                    self.persist.save();
                }
            }
        }
        self.status = Some((t!("sftp.bookmark_added").to_string(), false));
        cx.notify();
    }

    fn remove_bookmark(&mut self, pane: ActivePane, target: &str, cx: &mut Context<Self>) {
        match pane {
            ActivePane::Local => {
                self.local_bookmarks
                    .retain(|path| path.display().to_string() != target);
                self.persist.local_bookmarks = self
                    .local_bookmarks
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect();
                self.persist.save();
            }
            ActivePane::Remote => {
                self.remote_bookmarks.retain(|path| path != target);
                self.persist
                    .remote_bookmarks
                    .insert(self.host_label.clone(), self.remote_bookmarks.clone());
                self.persist.save();
            }
        }
        self.status = Some((t!("sftp.bookmark_removed").to_string(), false));
        cx.notify();
    }

    fn expand_remote_input(&self, value: &str) -> String {
        if self.remote_home.is_empty() {
            return value.to_string();
        }
        if value == "~" {
            return self.remote_home.clone();
        }
        if let Some(rest) = value.strip_prefix("~/") {
            return join_remote_path(&self.remote_home, rest);
        }
        value.to_string()
    }

    fn reconnect(&mut self, cx: &mut Context<Self>) {
        self.connection = ConnectionState::Connecting;
        self.connection_error = None;
        self.remote_loading = true;
        self.status = Some((t!("sftp.remote.connecting").to_string(), false));
        let _ = self.commands.send(SftpCommand::Reconnect);
        cx.notify();
    }

    // ---------------------------------------------------------------------
    // Rendering helpers
    // ---------------------------------------------------------------------

    fn render_icon_button<I: Into<gpui_kit::ElementId>>(
        &self,
        id: I,
        icon: IconName,
        tooltip: String,
        enabled: bool,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Button {
        Button::new(id)
            .ghost()
            .xsmall()
            .icon(Icon::new(icon))
            .tooltip(tooltip)
            .disabled(!enabled)
            .on_click(cx.listener(move |this, _, window, cx| {
                if enabled {
                    on_click(this, window, cx);
                }
            }))
    }

    fn render_breadcrumbs(&self, pane: ActivePane, cx: &mut Context<Self>) -> AnyElement {
        let crumbs = self.breadcrumbs(pane);
        let mut row = h_flex().gap_1().flex_1().min_w(px(0.0)).items_center();
        let count = crumbs.len();
        for (index, (label, target)) in crumbs.into_iter().enumerate() {
            if index > 0 {
                row = row.child(
                    Label::new("/")
                        .text_xs()
                        .text_color(cx.theme().muted_foreground),
                );
            }
            let target_for_click = target.clone();
            let is_last = index + 1 == count;
            row = row.child(
                div()
                    .id(SharedString::new(format!("sftp-crumb-{pane:?}-{target}")))
                    .px_1()
                    .rounded(px(3.0))
                    .hover(|style| style.bg(cx.theme().muted))
                    .cursor_pointer()
                    .child(Label::new(label).text_xs().text_color(if is_last {
                        cx.theme().foreground
                    } else {
                        cx.theme().primary
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.active_pane = pane;
                        match pane {
                            ActivePane::Local => {
                                this.navigate_local(PathBuf::from(&target_for_click), cx)
                            }
                            ActivePane::Remote => {
                                this.navigate_remote(target_for_click.clone(), cx)
                            }
                        }
                    })),
            );
        }
        row.into_any_element()
    }

    fn breadcrumbs(&self, pane: ActivePane) -> Vec<(String, String)> {
        match pane {
            ActivePane::Local => {
                let mut result = Vec::new();
                let mut current = PathBuf::new();
                for component in self.local_path.components() {
                    current.push(component);
                    let label = match component {
                        std::path::Component::RootDir => "/".to_string(),
                        std::path::Component::Prefix(prefix) => {
                            prefix.as_os_str().to_string_lossy().into_owned()
                        }
                        other => other.as_os_str().to_string_lossy().into_owned(),
                    };
                    result.push((label, current.display().to_string()));
                }
                if result.is_empty() {
                    result.push(("/".to_string(), "/".to_string()));
                }
                result
            }
            ActivePane::Remote => {
                let path = if self.remote_path.is_empty() {
                    "/"
                } else {
                    self.remote_path.as_str()
                };
                let mut result = vec![("/".to_string(), "/".to_string())];
                let mut current = String::new();
                for segment in path.split('/').filter(|segment| !segment.is_empty()) {
                    current.push('/');
                    current.push_str(segment);
                    result.push((segment.to_string(), current.clone()));
                }
                result
            }
        }
    }

    fn render_path_bar(&self, pane: ActivePane, cx: &mut Context<Self>) -> AnyElement {
        let active = self.active_pane == pane;
        let editing = self.pane_path_editing(pane);
        let mut bar = h_flex()
            .id(SharedString::new(format!("sftp-path-{pane:?}")))
            .h(px(30.0))
            .flex_none()
            .px_2()
            .gap_1()
            .items_center()
            .border_b_1()
            .border_color(cx.theme().border)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.active_pane = pane;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }));

        if editing {
            if let Some(input) = self.pane_path_input(pane) {
                bar = bar.child(Input::new(&input).xsmall().flex_1());
            }
            let cancel_pane = pane;
            bar = bar
                .child(self.render_icon_button(
                    SharedString::new(format!("sftp-path-confirm-{pane:?}")),
                    IconName::Check,
                    t!("sftp.dialog.confirm").to_string(),
                    true,
                    cx,
                    move |this, window, cx| {
                        let value = this
                            .pane_path_input(cancel_pane)
                            .map(|input| input.read(cx).value().trim().to_string())
                            .unwrap_or_default();
                        match cancel_pane {
                            ActivePane::Local => {
                                this.local_path_editing = false;
                                window.focus(&this.focus_handle, cx);
                                if !value.is_empty() {
                                    let target = expand_local_path(&value, &this.local_path);
                                    this.navigate_local(target, cx);
                                }
                            }
                            ActivePane::Remote => {
                                this.remote_path_editing = false;
                                window.focus(&this.focus_handle, cx);
                                if !value.is_empty() {
                                    let target = this.expand_remote_input(&value);
                                    this.navigate_remote(target, cx);
                                }
                            }
                        }
                        cx.notify();
                    },
                ))
                .child(self.render_icon_button(
                    SharedString::new(format!("sftp-path-cancel-{pane:?}")),
                    IconName::X,
                    t!("sftp.common.cancel").to_string(),
                    true,
                    cx,
                    move |this, window, cx| {
                        match cancel_pane {
                            ActivePane::Local => this.local_path_editing = false,
                            ActivePane::Remote => this.remote_path_editing = false,
                        }
                        window.focus(&this.focus_handle, cx);
                        cx.notify();
                    },
                ));
        } else {
            bar = bar.child(self.render_breadcrumbs(pane, cx));
            let can_edit = self.pane_connected(pane);
            bar = bar.child(self.render_icon_button(
                SharedString::new(format!("sftp-path-edit-{pane:?}")),
                IconName::Pencil,
                t!("sftp.toolbar.edit_path").to_string(),
                can_edit,
                cx,
                move |this, window, cx| this.begin_path_edit(pane, window, cx),
            ));
        }
        if active {
            bar = bar.border_color(cx.theme().border);
        }
        bar.into_any_element()
    }

    fn render_filter_bar(&self, pane: ActivePane, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.pane_filter_visible(pane) {
            return None;
        }
        let input = self.pane_filter_input(pane)?;
        Some(
            h_flex()
                .flex_none()
                .h(px(30.0))
                .px_2()
                .gap_1()
                .items_center()
                .border_b_1()
                .border_color(cx.theme().border)
                .child(
                    Icon::new(IconName::Search)
                        .size(px(12.0))
                        .text_color(cx.theme().muted_foreground),
                )
                .child(Input::new(&input).xsmall().flex_1())
                .child(self.render_icon_button(
                    SharedString::new(format!("sftp-filter-clear-{pane:?}")),
                    IconName::X,
                    t!("sftp.filter.clear").to_string(),
                    true,
                    cx,
                    move |this, window, cx| this.toggle_filter(pane, window, cx),
                ))
                .into_any_element(),
        )
    }

    fn render_pane_header(&self, pane: ActivePane, cx: &mut Context<Self>) -> AnyElement {
        let connected = self.pane_connected(pane);
        let has_selection = !self.pane_selected(pane).is_empty();
        let can_up = self.pane_can_go_up(pane);
        let can_back = self.pane_can_go_back(pane);
        let can_forward = self.pane_can_go_forward(pane);
        let show_hidden = self.pane_show_hidden(pane);
        let (title_text, title_color) = match pane {
            ActivePane::Local => (t!("sftp.local.title").to_string(), cx.theme().success),
            ActivePane::Remote => (format!("SSH · {}", self.title), cx.theme().primary),
        };
        let bookmarks = self.pane_bookmarks(pane);
        let quick_paths = self.pane_quick_paths(pane);
        let current_path = self.pane_path_string(pane);
        let current_bookmarked = bookmarks.iter().any(|path| path == &current_path);

        let mut header = h_flex()
            .id(SharedString::new(format!("sftp-header-{pane:?}")))
            .h(px(36.0))
            .flex_none()
            .gap_1()
            .px_2()
            .items_center()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().sidebar)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.active_pane = pane;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .child(Label::new(title_text).text_sm().text_color(title_color))
            .child(div().flex_1());

        header = header
            .child(self.render_icon_button(
                SharedString::new(format!("sftp-pane-back-{pane:?}")),
                IconName::ArrowLeft,
                t!("sftp.toolbar.back").to_string(),
                can_back,
                cx,
                move |this, _, cx| match pane {
                    ActivePane::Local => this.local_back(cx),
                    ActivePane::Remote => this.remote_back(cx),
                },
            ))
            .child(self.render_icon_button(
                SharedString::new(format!("sftp-pane-forward-{pane:?}")),
                IconName::ArrowRight,
                t!("sftp.toolbar.forward").to_string(),
                can_forward,
                cx,
                move |this, _, cx| match pane {
                    ActivePane::Local => this.local_forward(cx),
                    ActivePane::Remote => this.remote_forward(cx),
                },
            ))
            .child(self.render_icon_button(
                SharedString::new(format!("sftp-pane-up-{pane:?}")),
                IconName::ArrowUp,
                t!("sftp.toolbar.up").to_string(),
                can_up,
                cx,
                move |this, _, cx| {
                    this.active_pane = pane;
                    this.go_up_active(cx);
                },
            ))
            .child(self.render_icon_button(
                SharedString::new(format!("sftp-pane-home-{pane:?}")),
                IconName::House,
                t!("sftp.toolbar.home").to_string(),
                connected,
                cx,
                move |this, _, cx| {
                    this.active_pane = pane;
                    match pane {
                        ActivePane::Local => {
                            let home = session::home_dir().unwrap_or_else(|| PathBuf::from("/"));
                            this.navigate_local(home, cx);
                        }
                        ActivePane::Remote if !this.remote_home.is_empty() => {
                            let home = this.remote_home.clone();
                            this.navigate_remote(home, cx);
                        }
                        _ => {}
                    }
                },
            ));

        // Quick locations / bookmarks dropdown.
        let quick_view = cx.entity();
        header = header.child(
            Button::new(SharedString::new(format!("sftp-quick-{pane:?}")))
                .ghost()
                .xsmall()
                .icon(IconName::FolderOpen)
                .tooltip(t!("sftp.toolbar.quick").to_string())
                .disabled(!connected)
                .dropdown_menu(move |menu, _, _| {
                    let mut menu = menu;
                    for (label, target) in &quick_paths {
                        let view = quick_view.clone();
                        let target = target.clone();
                        menu = menu.item(
                            PopupMenuItem::new(label.clone())
                                .icon(Icon::new(IconName::Folder))
                                .on_click(move |_, _, cx| {
                                    let target = target.clone();
                                    view.update(cx, |this, cx| {
                                        this.active_pane = pane;
                                        match pane {
                                            ActivePane::Local => {
                                                this.navigate_local(PathBuf::from(target), cx)
                                            }
                                            ActivePane::Remote => this.navigate_remote(target, cx),
                                        }
                                    });
                                }),
                        );
                    }
                    if !bookmarks.is_empty() {
                        menu = menu.item(PopupMenuItem::separator());
                        for bookmark in &bookmarks {
                            let view = quick_view.clone();
                            let target = bookmark.clone();
                            menu = menu.item(
                                PopupMenuItem::new(SftpView::bookmark_display_name(bookmark))
                                    .icon(Icon::new(IconName::Bookmark))
                                    .on_click(move |_, _, cx| {
                                        let target = target.clone();
                                        view.update(cx, |this, cx| {
                                            this.active_pane = pane;
                                            match pane {
                                                ActivePane::Local => {
                                                    this.navigate_local(PathBuf::from(target), cx)
                                                }
                                                ActivePane::Remote => {
                                                    this.navigate_remote(target, cx)
                                                }
                                            }
                                        });
                                    }),
                            );
                        }
                    }
                    menu = menu.item(PopupMenuItem::separator());
                    let view_add = quick_view.clone();
                    menu = menu.item(
                        PopupMenuItem::new(t!("sftp.bookmark_add_current"))
                            .icon(Icon::new(IconName::BookmarkPlus))
                            .on_click(move |_, _, cx| {
                                view_add.update(cx, |this, cx| this.add_bookmark(pane, cx));
                            }),
                    );
                    if current_bookmarked {
                        let view_remove = quick_view.clone();
                        let current = current_path.clone();
                        menu = menu.item(
                            PopupMenuItem::new(t!("sftp.bookmark_remove_current"))
                                .icon(Icon::new(IconName::BookmarkMinus))
                                .on_click(move |_, _, cx| {
                                    let current = current.clone();
                                    view_remove.update(cx, |this, cx| {
                                        this.remove_bookmark(pane, &current, cx)
                                    });
                                }),
                        );
                    }
                    menu
                }),
        );

        header = header
            .child(self.render_icon_button(
                SharedString::new(format!("sftp-pane-refresh-{pane:?}")),
                IconName::RefreshCw,
                t!("sftp.toolbar.refresh").to_string(),
                connected,
                cx,
                move |this, _, cx| {
                    this.active_pane = pane;
                    match pane {
                        ActivePane::Local => this.refresh_local(cx),
                        ActivePane::Remote => {
                            let path = this.remote_path.clone();
                            if !path.is_empty() {
                                this.request_remote_list(path);
                            }
                            cx.notify();
                        }
                    }
                },
            ))
            .child(self.render_icon_button(
                SharedString::new(format!("sftp-pane-new-folder-{pane:?}")),
                IconName::FolderPlus,
                t!("sftp.toolbar.new_folder").to_string(),
                connected,
                cx,
                move |this, window, cx| {
                    this.open_dialog(SftpDialogKind::NewFolder, pane, String::new(), window, cx)
                },
            ))
            .child(self.render_icon_button(
                SharedString::new(format!("sftp-pane-rename-{pane:?}")),
                IconName::Pencil,
                t!("sftp.toolbar.rename").to_string(),
                connected && has_selection,
                cx,
                move |this, window, cx| this.rename_selection(pane, window, cx),
            ))
            .child(self.render_icon_button(
                SharedString::new(format!("sftp-pane-delete-{pane:?}")),
                IconName::Trash,
                t!("sftp.toolbar.delete").to_string(),
                connected && has_selection,
                cx,
                move |this, window, cx| this.delete_selection(pane, window, cx),
            ))
            .child(self.render_icon_button(
                SharedString::new(format!("sftp-pane-hidden-{pane:?}")),
                if show_hidden {
                    IconName::Eye
                } else {
                    IconName::EyeOff
                },
                if show_hidden {
                    t!("sftp.toolbar.hide_hidden").to_string()
                } else {
                    t!("sftp.toolbar.show_hidden").to_string()
                },
                true,
                cx,
                move |this, _, cx| this.toggle_hidden(pane, cx),
            ))
            .child(self.render_icon_button(
                SharedString::new(format!("sftp-pane-filter-{pane:?}")),
                IconName::Search,
                t!("sftp.toolbar.filter").to_string(),
                true,
                cx,
                move |this, window, cx| this.toggle_filter(pane, window, cx),
            ));
        header.into_any_element()
    }

    fn render_columns(&self, pane: ActivePane, cx: &mut Context<Self>) -> AnyElement {
        let sort = self.pane_sort(pane);
        let column = |id: SharedString,
                      key: SortKey,
                      label: String,
                      width: Option<Pixels>,
                      right_align: bool,
                      cx: &mut Context<Self>| {
            let mut item = h_flex()
                .id(id)
                .gap_1()
                .items_center()
                .cursor_pointer()
                .hover(|style| style.bg(cx.theme().muted))
                .when_some(width, |el, width| el.w(width).flex_none())
                .when(right_align, |el| el.justify_end());
            item = item
                .child(
                    Label::new(label)
                        .text_xs()
                        .text_color(cx.theme().muted_foreground),
                )
                .when(sort.key == key, |el| {
                    el.child(
                        Label::new(if sort.ascending { "▲" } else { "▼" })
                            .text_xs()
                            .text_color(cx.theme().primary),
                    )
                });
            item.on_click(cx.listener(move |this, _, _, cx| this.toggle_sort(pane, key, cx)))
        };

        h_flex()
            .w_full()
            .flex_none()
            .gap_2()
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(div().w(px(18.0)).flex_none())
            .child(
                column(
                    SharedString::new(format!("sftp-col-name-{pane:?}")),
                    SortKey::Name,
                    t!("sftp.column.name").to_string(),
                    None,
                    false,
                    cx,
                )
                .flex_1()
                .min_w(px(0.0)),
            )
            .child(column(
                SharedString::new(format!("sftp-col-size-{pane:?}")),
                SortKey::Size,
                t!("sftp.column.size").to_string(),
                Some(px(64.0)),
                true,
                cx,
            ))
            .child(column(
                SharedString::new(format!("sftp-col-modified-{pane:?}")),
                SortKey::Modified,
                t!("sftp.column.modified").to_string(),
                Some(px(108.0)),
                false,
                cx,
            ))
            .child(column(
                SharedString::new(format!("sftp-col-permissions-{pane:?}")),
                SortKey::Permissions,
                t!("sftp.column.permissions").to_string(),
                Some(px(72.0)),
                false,
                cx,
            ))
            .into_any_element()
    }

    /// Synthetic `..` row shown at the top of every directory that has a parent.
    fn render_parent_row(&self, pane: ActivePane, cx: &mut Context<Self>) -> AnyElement {
        let menu_view = cx.entity();
        let remote_connected = self.remote_connected;
        h_flex()
            .id(SharedString::new(format!("sftp-parent-row-{pane:?}")))
            .w_full()
            .h(ROW_HEIGHT)
            .flex_none()
            .gap_2()
            .px_3()
            .items_center()
            .hover(|style| style.bg(cx.theme().muted))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, _, cx| {
                    this.active_pane = pane;
                    cx.notify();
                }),
            )
            .on_click(
                cx.listener(move |this, event: &gpui_kit::ClickEvent, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.active_pane = pane;
                    if event.click_count() >= 2 {
                        this.go_up_pane(pane, cx);
                    } else {
                        cx.notify();
                    }
                }),
            )
            .context_menu(move |menu, _, _| {
                build_pane_menu(menu, menu_view.clone(), pane, remote_connected)
            })
            .child(
                div().w(px(18.0)).child(
                    Icon::new(IconName::FolderUp)
                        .size(px(14.0))
                        .text_color(cx.theme().primary),
                ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .child(Label::new("..").text_sm().text_color(cx.theme().primary)),
            )
            .child(div().w(px(64.0)).flex_none())
            .child(div().w(px(108.0)).flex_none())
            .child(div().w(px(72.0)).flex_none())
            .into_any_element()
    }

    fn render_entry_row(
        &self,
        pane: ActivePane,
        entry: &SftpEntry,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = self.active_pane == pane;
        let selected = self.pane_selected(pane).contains(&entry.name);
        let name = entry.name.clone();
        let display_name = if entry.is_symlink {
            match &entry.link_target {
                Some(target) => format!("{name} -> {target}"),
                None => name.clone(),
            }
        } else {
            name.clone()
        };
        let is_dir = entry.is_dir;
        let size = if is_dir {
            "-".to_string()
        } else {
            format_size(entry.size)
        };
        let modified = format_modified(entry.modified);
        let permissions = format_permissions(entry.permissions);
        let drag_names = if selected {
            self.pane_selected(pane).iter().cloned().collect()
        } else {
            vec![name.clone()]
        };
        let drag_label = if drag_names.len() > 1 {
            format!("{} (+{})", name, drag_names.len() - 1)
        } else {
            name.clone()
        };
        let click_name = name.clone();
        let right_name = name.clone();
        let menu_view = cx.entity();
        let remote_connected = self.remote_connected;
        let icon = file_icon(entry);

        h_flex()
            .id(SharedString::new(format!("sftp-entry-{pane:?}-{name}")))
            .w_full()
            .h(ROW_HEIGHT)
            .flex_none()
            .gap_2()
            .px_3()
            .items_center()
            .when(selected, |el| {
                el.bg(if active {
                    cx.theme().selection
                } else {
                    cx.theme().muted
                })
            })
            .hover(|style| style.bg(cx.theme().muted))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, _, cx| {
                    this.handle_entry_right_click(pane, &right_name, cx);
                }),
            )
            .on_click(
                cx.listener(move |this, event: &gpui_kit::ClickEvent, window, cx| {
                    this.handle_entry_click(pane, &click_name, event, window, cx);
                }),
            )
            .on_drag(
                DraggedFile {
                    pane,
                    names: drag_names,
                },
                move |dragged, _, _, cx| {
                    let label = drag_label.clone();
                    let _ = dragged;
                    cx.new(|_| SftpDragGhost { label })
                },
            )
            .context_menu(move |menu, _, _| {
                build_entry_menu(menu, menu_view.clone(), pane, remote_connected)
            })
            .child(
                div()
                    .w(px(18.0))
                    .child(Icon::new(icon).size(px(14.0)).text_color(if is_dir {
                        cx.theme().primary
                    } else {
                        cx.theme().muted_foreground
                    })),
            )
            .child(
                div().flex_1().min_w(px(0.0)).overflow_hidden().child(
                    Label::new(display_name)
                        .truncate()
                        .text_sm()
                        .text_color(if is_dir {
                            cx.theme().primary
                        } else {
                            cx.theme().foreground
                        }),
                ),
            )
            .child(
                div().w(px(64.0)).flex_none().flex().justify_end().child(
                    Label::new(size)
                        .text_xs()
                        .text_color(cx.theme().muted_foreground),
                ),
            )
            .child(
                div().w(px(108.0)).flex_none().child(
                    Label::new(modified)
                        .text_xs()
                        .text_color(cx.theme().muted_foreground),
                ),
            )
            .child(
                div().w(px(72.0)).flex_none().child(
                    Label::new(permissions)
                        .text_xs()
                        .text_color(cx.theme().muted_foreground),
                ),
            )
            .into_any_element()
    }

    fn render_pane(&self, pane: ActivePane, cx: &mut Context<Self>) -> AnyElement {
        let active = self.active_pane == pane;
        let connected = self.pane_connected(pane);
        let loading = self.pane_loading(pane);
        let has_entries = !self.pane_visible(pane).is_empty();
        let show_parent = self.pane_can_go_up(pane);
        let filter_bar = self.render_filter_bar(pane, cx);

        let list_body: AnyElement = if pane == ActivePane::Remote && !connected {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Label::new(
                        if self.connection == ConnectionState::Connecting || loading {
                            t!("sftp.remote.connecting").to_string()
                        } else {
                            t!("sftp.remote.not_connected").to_string()
                        },
                    )
                    .text_sm()
                    .text_color(cx.theme().muted_foreground),
                )
                .into_any_element()
        } else if loading && !has_entries {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Label::new(match pane {
                        ActivePane::Local => t!("sftp.local.loading").to_string(),
                        ActivePane::Remote => t!("sftp.remote.loading").to_string(),
                    })
                    .text_sm()
                    .text_color(cx.theme().muted_foreground),
                )
                .into_any_element()
        } else if !has_entries && !show_parent {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Label::new(t!("sftp.empty_dir"))
                        .text_sm()
                        .text_color(cx.theme().muted_foreground),
                )
                .into_any_element()
        } else {
            let parent_offset = usize::from(show_parent);
            let item_count = self.pane_visible(pane).len() + parent_offset;
            let list_id = SharedString::new(format!("sftp-list-{pane:?}"));
            let scroll_handle = match pane {
                ActivePane::Local => self.local_scroll.clone(),
                ActivePane::Remote => self.remote_scroll.clone(),
            };
            let menu_view = cx.entity();
            let remote_connected = self.remote_connected;
            div()
                .id(SharedString::new(format!("sftp-list-wrap-{pane:?}")))
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(0.0))
                .min_w(px(0.0))
                .on_drop(cx.listener(move |this, dragged: &DraggedFile, _, cx| {
                    if dragged.pane == pane {
                        return;
                    }
                    let names = dragged.names.clone();
                    match (dragged.pane, pane) {
                        (ActivePane::Local, ActivePane::Remote) => {
                            if !this.remote_connected {
                                this.status =
                                    Some((t!("sftp.error.not_connected").to_string(), true));
                                cx.notify();
                                return;
                            }
                            for name in names {
                                let local = this.local_path.join(&name);
                                let remote = join_remote_path(&this.remote_path, &name);
                                let is_dir = this
                                    .local_entries
                                    .iter()
                                    .find(|entry| entry.name == name)
                                    .map(|entry| entry.is_dir)
                                    .unwrap_or(false);
                                this.enqueue_transfer(
                                    TransferDirection::Upload,
                                    local.to_string_lossy().into_owned(),
                                    remote,
                                    is_dir,
                                    name,
                                    cx,
                                );
                            }
                        }
                        (ActivePane::Remote, ActivePane::Local) => {
                            for name in names {
                                let remote = join_remote_path(&this.remote_path, &name);
                                let local = this.local_path.join(&name);
                                let is_dir = this
                                    .remote_entries
                                    .iter()
                                    .find(|entry| entry.name == name)
                                    .map(|entry| entry.is_dir)
                                    .unwrap_or(false);
                                this.enqueue_transfer(
                                    TransferDirection::Download,
                                    local.to_string_lossy().into_owned(),
                                    remote,
                                    is_dir,
                                    name,
                                    cx,
                                );
                            }
                        }
                        _ => {}
                    }
                }))
                .on_drop(cx.listener(move |this, paths: &ExternalPaths, _, cx| {
                    if pane == ActivePane::Remote {
                        this.upload_external_paths(paths, cx);
                    } else {
                        this.copy_external_paths_to_local(paths, cx);
                    }
                }))
                .context_menu(move |menu, _, _| {
                    build_pane_menu(menu, menu_view.clone(), pane, remote_connected)
                })
                .child(
                    uniform_list(
                        list_id,
                        item_count,
                        cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                            range
                                .map(|index| {
                                    if show_parent && index == 0 {
                                        return this.render_parent_row(pane, cx);
                                    }
                                    let entry =
                                        this.pane_visible(pane)[index - parent_offset].clone();
                                    this.render_entry_row(pane, &entry, cx)
                                })
                                .collect::<Vec<_>>()
                        }),
                    )
                    .track_scroll(&scroll_handle)
                    .flex_1()
                    .min_h(px(0.0)),
                )
                .into_any_element()
        };

        let mut container = v_flex()
            .size_full()
            .min_w(px(0.0))
            .border_1()
            .border_color(if active {
                cx.theme().primary
            } else {
                cx.theme().border
            })
            .child(self.render_pane_header(pane, cx))
            .child(self.render_path_bar(pane, cx));
        if let Some(filter_bar) = filter_bar {
            container = container.child(filter_bar);
        }
        container = container
            .child(self.render_columns(pane, cx))
            .child(list_body);
        container.into_any_element()
    }

    fn render_transfer_queue(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.queue_open {
            return None;
        }
        let active_count = self
            .transfers
            .iter()
            .filter(|item| item.is_active())
            .count();
        let finished_count = self
            .transfers
            .iter()
            .filter(|item| !item.is_active())
            .count();
        let preserve = self.transfer_options.preserve_mtime;
        let rate = self.transfer_options.rate_limit_bps;
        let options_view = cx.entity();

        let rows: Vec<AnyElement> = self
            .transfers
            .iter()
            .map(|item| {
                let id = item.id;
                let status_label = match item.status {
                    QueueStatus::Queued => t!("sftp.queue.queued").to_string(),
                    QueueStatus::Running => t!("sftp.queue.running").to_string(),
                    QueueStatus::Paused => t!("sftp.queue.paused").to_string(),
                    QueueStatus::Completed => t!("sftp.queue.completed").to_string(),
                    QueueStatus::Cancelled => t!("sftp.queue.cancelled").to_string(),
                    QueueStatus::Failed => t!("sftp.queue.failed").to_string(),
                };
                let percent = if item.total > 0 {
                    (item.transferred.min(item.total) as f64 / item.total as f64 * 100.0) as f32
                } else if item.status == QueueStatus::Completed {
                    100.0
                } else {
                    0.0
                };
                let detail = if item.is_active() {
                    let mut parts = vec![format!(
                        "{} / {}",
                        format_size(item.transferred),
                        format_size(item.total)
                    )];
                    if item.files_total > 1 {
                        parts.push(t!(
                            "sftp.queue.files_progress",
                            done = item.files_done,
                            total = item.files_total
                        ));
                    }
                    if item.status == QueueStatus::Running && item.speed_bps > 0.0 {
                        parts.push(format!("{}/s", format_size(item.speed_bps as u64)));
                        if item.total > item.transferred {
                            let eta = ((item.total - item.transferred) as f64 / item.speed_bps)
                                .max(0.0) as u64;
                            parts.push(t!("sftp.queue.eta", time = format_duration(eta)));
                        }
                    }
                    if !item.current_file.is_empty() && item.current_file != item.name {
                        parts.push(item.current_file.clone());
                    }
                    parts.join(" · ")
                } else {
                    item.message.clone().unwrap_or_else(|| {
                        format!(
                            "{} / {}",
                            format_size(item.transferred),
                            format_size(item.total)
                        )
                    })
                };
                let direction_icon = match item.direction {
                    TransferDirection::Upload => IconName::Upload,
                    TransferDirection::Download => IconName::Download,
                };
                h_flex()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .items_center()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        Icon::new(direction_icon)
                            .size(px(14.0))
                            .text_color(cx.theme().primary),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.0))
                            .gap_1()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(Label::new(item.name.clone()).text_sm().truncate())
                                    .child(Label::new(status_label).text_xs().text_color(
                                        match item.status {
                                            QueueStatus::Failed => cx.theme().danger,
                                            QueueStatus::Completed => cx.theme().success,
                                            QueueStatus::Paused | QueueStatus::Queued => {
                                                cx.theme().muted_foreground
                                            }
                                            _ => cx.theme().primary,
                                        },
                                    )),
                            )
                            .child(
                                Progress::new(SharedString::new(format!("sftp-transfer-{id}")))
                                    .xsmall()
                                    .value(percent),
                            )
                            .child(
                                Label::new(detail)
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .truncate(),
                            ),
                    )
                    .when(item.status == QueueStatus::Running, |el| {
                        el.child(self.render_icon_button(
                            SharedString::new(format!("sftp-transfer-pause-{id}")),
                            IconName::Pause,
                            t!("sftp.queue.pause").to_string(),
                            true,
                            cx,
                            move |this, _, cx| {
                                let _ = this.commands.send(SftpCommand::PauseTransfer { id });
                                if let Some(item) = this.transfer_mut(id) {
                                    item.status = QueueStatus::Paused;
                                    item.speed_bps = 0.0;
                                    item.last_sample = None;
                                }
                                cx.notify();
                            },
                        ))
                    })
                    .when(item.status == QueueStatus::Paused, |el| {
                        el.child(self.render_icon_button(
                            SharedString::new(format!("sftp-transfer-resume-{id}")),
                            IconName::Play,
                            t!("sftp.queue.resume").to_string(),
                            true,
                            cx,
                            move |this, _, cx| {
                                let _ = this.commands.send(SftpCommand::ResumeTransfer { id });
                                if let Some(item) = this.transfer_mut(id) {
                                    item.status = QueueStatus::Running;
                                    item.last_sample = None;
                                }
                                cx.notify();
                            },
                        ))
                    })
                    .when(item.is_active(), |el| {
                        el.child(self.render_icon_button(
                            SharedString::new(format!("sftp-transfer-cancel-{id}")),
                            IconName::X,
                            t!("sftp.queue.cancel").to_string(),
                            true,
                            cx,
                            move |this, _, cx| {
                                if let Some(item) = this.transfer_mut(id) {
                                    item.status = QueueStatus::Cancelled;
                                    item.message = Some(t!("sftp.status.cancelling").to_string());
                                }
                                let _ = this.commands.send(SftpCommand::CancelTransfer { id });
                                cx.notify();
                            },
                        ))
                    })
                    .when(
                        matches!(item.status, QueueStatus::Failed | QueueStatus::Cancelled),
                        |el| {
                            el.child(self.render_icon_button(
                                SharedString::new(format!("sftp-transfer-retry-{id}")),
                                IconName::RotateCcw,
                                t!("sftp.queue.retry").to_string(),
                                true,
                                cx,
                                move |this, _, cx| this.retry_transfer(id, cx),
                            ))
                        },
                    )
                    .when(!item.is_active(), |el| {
                        el.child(self.render_icon_button(
                            SharedString::new(format!("sftp-transfer-remove-{id}")),
                            IconName::Trash,
                            t!("sftp.queue.remove").to_string(),
                            true,
                            cx,
                            move |this, _, cx| {
                                this.transfers.retain(|item| item.id != id);
                                cx.notify();
                            },
                        ))
                    })
                    .into_any_element()
            })
            .collect();

        let header = h_flex()
            .flex_none()
            .h(px(32.0))
            .px_3()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().sidebar)
            .child(
                Label::new(t!("sftp.queue.title"))
                    .text_xs()
                    .text_color(cx.theme().foreground),
            )
            .child(
                Label::new(format!("{active_count} / {}", self.transfers.len()))
                    .text_xs()
                    .text_color(cx.theme().muted_foreground),
            )
            .child(div().flex_1())
            .child(
                Button::new("sftp-transfer-options")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Settings)
                    .tooltip(t!("sftp.queue.options").to_string())
                    .dropdown_menu(move |menu, _, _| {
                        let toggle_view = options_view.clone();
                        let mut menu = menu.item(
                            PopupMenuItem::new(t!("sftp.queue.preserve_mtime"))
                                .checked(preserve)
                                .on_click(move |_, _, cx| {
                                    toggle_view.update(cx, |this, cx| {
                                        this.transfer_options.preserve_mtime = !preserve;
                                        cx.notify();
                                    });
                                }),
                        );
                        menu = menu.item(PopupMenuItem::separator());
                        menu = menu.item(PopupMenuItem::label(t!("sftp.queue.rate_limit")));
                        for (label, bps) in [
                            (t!("sftp.queue.rate_unlimited").to_string(), None),
                            (t!("sftp.queue.rate_1mb").to_string(), Some(1024 * 1024)),
                            (t!("sftp.queue.rate_5mb").to_string(), Some(5 * 1024 * 1024)),
                            (
                                t!("sftp.queue.rate_10mb").to_string(),
                                Some(10 * 1024 * 1024),
                            ),
                        ] {
                            let view = options_view.clone();
                            menu =
                                menu.item(PopupMenuItem::new(label).checked(rate == bps).on_click(
                                    move |_, _, cx| {
                                        view.update(cx, |this, cx| {
                                            this.transfer_options.rate_limit_bps = bps;
                                            cx.notify();
                                        });
                                    },
                                ));
                        }
                        menu
                    }),
            )
            .when(active_count > 0, |el| {
                el.child(
                    Button::new("sftp-cancel-all")
                        .ghost()
                        .xsmall()
                        .label(t!("sftp.queue.cancel_all"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let _ = this.commands.send(SftpCommand::CancelAllTransfers);
                            for item in &mut this.transfers {
                                if item.is_active() {
                                    item.status = QueueStatus::Cancelled;
                                    item.message = Some(t!("sftp.status.cancelling").to_string());
                                }
                            }
                            cx.notify();
                        })),
                )
            })
            .when(finished_count > 0, |el| {
                el.child(
                    Button::new("sftp-clear-finished")
                        .ghost()
                        .xsmall()
                        .label(t!("sftp.queue.clear_completed"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.transfers.retain(|item| item.is_active());
                            cx.notify();
                        })),
                )
            })
            .child(self.render_icon_button(
                "sftp-queue-close",
                IconName::PanelBottom,
                t!("sftp.queue.close").to_string(),
                true,
                cx,
                |this, _, cx| {
                    this.queue_open = false;
                    cx.notify();
                },
            ));

        let body: AnyElement = if self.transfers.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Label::new(t!("sftp.queue.empty"))
                        .text_xs()
                        .text_color(cx.theme().muted_foreground),
                )
                .into_any_element()
        } else {
            div()
                .id("sftp-transfer-list")
                .flex_1()
                .min_h(px(0.0))
                .overflow_y_scrollbar()
                .children(rows)
                .into_any_element()
        };

        // Grow with the list up to a fixed cap, then scroll inside `body`.
        let panel_height = (32.0 + self.transfers.len() as f32 * 56.0).clamp(120.0, 220.0);
        Some(
            v_flex()
                .flex_none()
                .h(px(panel_height))
                .border_t_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().background)
                .child(header)
                .child(body)
                .into_any_element(),
        )
    }

    fn render_conflict_overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let conflict = self.conflicts.first()?;
        let id = conflict.id;
        let apply_all = conflict.apply_to_all;
        let description = t!(
            "sftp.conflict.description",
            name = conflict.name,
            source_size = format_size(conflict.source_size),
            dest_size = format_size(conflict.dest_size)
        );
        let detail = format!(
            "{}: {} · {}  |  {}: {} · {}",
            t!("sftp.conflict.source"),
            format_size(conflict.source_size),
            format_modified(conflict.source_modified),
            t!("sftp.conflict.dest"),
            format_size(conflict.dest_size),
            format_modified(conflict.dest_modified),
        );
        let _ = id;
        Some(
            div()
                .id("sftp-conflict-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    v_flex()
                        .w(px(520.0))
                        .gap_3()
                        .p_4()
                        .rounded(px(6.0))
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().popover)
                        .text_color(cx.theme().popover_foreground)
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            Label::new(t!("sftp.conflict.title"))
                                .text_base()
                                .text_color(cx.theme().foreground),
                        )
                        .child(Label::new(description).text_sm())
                        .child(
                            Label::new(detail)
                                .text_xs()
                                .text_color(cx.theme().muted_foreground),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(
                                    Button::new("sftp-conflict-apply-all")
                                        .ghost()
                                        .xsmall()
                                        .label(if apply_all {
                                            t!("sftp.conflict.apply_all_on")
                                        } else {
                                            t!("sftp.conflict.apply_all")
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(conflict) = this.conflicts.first_mut() {
                                                conflict.apply_to_all = !conflict.apply_to_all;
                                            }
                                            cx.notify();
                                        })),
                                )
                                .child(div().flex_1()),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .justify_end()
                                .child(
                                    Button::new("sftp-conflict-cancel")
                                        .ghost()
                                        .small()
                                        .label(t!("sftp.conflict.cancel"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.resolve_conflict(ConflictChoice::Cancel, cx)
                                        })),
                                )
                                .child(
                                    Button::new("sftp-conflict-skip")
                                        .outline()
                                        .small()
                                        .label(t!("sftp.conflict.skip"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.resolve_conflict(ConflictChoice::Skip, cx)
                                        })),
                                )
                                .child(
                                    Button::new("sftp-conflict-keep-both")
                                        .outline()
                                        .small()
                                        .label(t!("sftp.conflict.keep_both"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.resolve_conflict(ConflictChoice::KeepBoth, cx)
                                        })),
                                )
                                .child(
                                    Button::new("sftp-conflict-overwrite")
                                        .primary()
                                        .small()
                                        .label(t!("sftp.conflict.overwrite"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.resolve_conflict(ConflictChoice::Overwrite, cx)
                                        })),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    fn render_preview_overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let preview = self.preview.as_ref()?;
        let path = preview.path.clone();
        let name = preview.name.clone();
        let content = preview.content.clone();
        let loading = preview.loading;
        let binary = preview.binary;
        let truncated = preview.truncated;
        let size = preview.size;
        let error = preview.error.clone();
        let hex = preview.hex.clone();
        let image = preview.image.clone();
        let can_edit = !loading && error.is_none() && !binary && !truncated && content.is_some();

        let body: AnyElement = if loading {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Label::new(t!("sftp.preview.loading"))
                        .text_sm()
                        .text_color(cx.theme().muted_foreground),
                )
                .into_any_element()
        } else if let Some(error) = error {
            div()
                .flex_1()
                .p_3()
                .child(Alert::error("sftp-preview-error", error))
                .into_any_element()
        } else if let Some(image) = image {
            div()
                .flex_1()
                .min_h(px(0.0))
                .flex()
                .items_center()
                .justify_center()
                .p_3()
                .child(
                    img(ImageSource::from(image))
                        .w(px(680.0))
                        .h(px(420.0))
                        .object_fit(ObjectFit::Contain),
                )
                .into_any_element()
        } else if binary {
            if let Some(hex) = hex {
                div()
                    .id("sftp-preview-hex")
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scrollbar()
                    .p_3()
                    .child(
                        div()
                            .text_xs()
                            .font_family("monospace")
                            .child(Label::new(hex).text_xs()),
                    )
                    .into_any_element()
            } else {
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        Label::new(t!("sftp.preview.binary", size = format_size(size)))
                            .text_sm()
                            .text_color(cx.theme().muted_foreground),
                    )
                    .into_any_element()
            }
        } else {
            let text = content.unwrap_or_default();
            div()
                .id("sftp-preview-content")
                .flex_1()
                .min_h(px(0.0))
                .overflow_y_scrollbar()
                .p_3()
                .child(div().text_xs().child(Label::new(text).text_xs()))
                .into_any_element()
        };

        let path_for_copy = path.clone();
        let path_for_open = path.clone();
        let name_for_open = name.clone();
        let content_for_edit = preview.content.clone().unwrap_or_default();
        let path_for_edit = path.clone();
        let name_for_edit = name.clone();
        let size_for_edit = preview.size;
        let modified_for_edit = preview.modified;

        Some(
            div()
                .id("sftp-preview-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    v_flex()
                        .w(px(720.0))
                        .h(px(520.0))
                        .gap_2()
                        .p_4()
                        .rounded(px(6.0))
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().popover)
                        .text_color(cx.theme().popover_foreground)
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(Label::new(name.clone()).text_base().truncate().flex_1())
                                .child(
                                    Label::new(format_size(size))
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground),
                                ),
                        )
                        .child(
                            Label::new(path.clone())
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .truncate(),
                        )
                        .when(truncated, |el| {
                            el.child(Alert::warning(
                                "sftp-preview-truncated",
                                t!("sftp.preview.truncated"),
                            ))
                        })
                        .child(body)
                        .child(
                            h_flex()
                                .flex_none()
                                .gap_2()
                                .justify_end()
                                .child(
                                    Button::new("sftp-preview-copy-path")
                                        .ghost()
                                        .small()
                                        .icon(IconName::Copy)
                                        .label(t!("sftp.preview.copy_path"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.copy_text(path_for_copy.clone(), cx);
                                        })),
                                )
                                .child(
                                    Button::new("sftp-preview-download-open")
                                        .outline()
                                        .small()
                                        .icon(IconName::Download)
                                        .label(t!("sftp.preview.download_open"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.download_remote_and_open(
                                                path_for_open.clone(),
                                                name_for_open.clone(),
                                                cx,
                                            );
                                        })),
                                )
                                .when(can_edit, |el| {
                                    let path = path_for_edit.clone();
                                    let name = name_for_edit.clone();
                                    let content = content_for_edit.clone();
                                    el.child(
                                        Button::new("sftp-preview-edit")
                                            .primary()
                                            .small()
                                            .icon(IconName::FilePen)
                                            .label(t!("sftp.preview.edit"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.open_editor_dialog(
                                                    name.clone(),
                                                    path.clone(),
                                                    content.clone(),
                                                    size_for_edit,
                                                    modified_for_edit,
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    )
                                })
                                .child(
                                    Button::new("sftp-preview-close")
                                        .ghost()
                                        .small()
                                        .label(t!("sftp.common.close"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.preview = None;
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn open_editor_dialog(
        &mut self,
        name: String,
        path: String,
        content: String,
        expected_size: u64,
        expected_modified: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let textarea = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(18)
                .default_value(content)
        });
        let view = cx.entity();
        let initial_focus = Cell::new(true);
        let path_for_save = path.clone();
        self.preview = None;
        window.open_dialog(cx, move |dialog, window, cx| {
            if initial_focus.replace(false) {
                textarea.focus_handle(cx).focus(window, cx);
            }
            let confirm_view = view.clone();
            let path = path_for_save.clone();
            let textarea_for_ok = textarea.clone();
            dialog
                .title(t!("sftp.editor.title", name = name))
                .w(px(760.0))
                .child(Textarea::new(&textarea).h(px(380.0)))
                .footer(
                    DialogFooter::new()
                        .child(crate::dialog_ui::close_button(
                            t!("sftp.common.cancel"),
                            crate::dialog_ui::button_width(&[
                                t!("sftp.common.cancel"),
                                t!("sftp.editor.save"),
                            ]),
                        ))
                        .child(crate::dialog_ui::action_button(
                            Button::new("sftp-editor-save")
                                .label(t!("sftp.editor.save"))
                                .primary(),
                            crate::dialog_ui::button_width(&[
                                t!("sftp.common.cancel"),
                                t!("sftp.editor.save"),
                            ]),
                        )),
                )
                .on_ok(move |_, _, cx| {
                    let content = textarea_for_ok.read(cx).value().to_string();
                    let path = path.clone();
                    confirm_view.update(cx, |this, cx| {
                        this.save_remote_file(path, content, expected_size, expected_modified, cx);
                    });
                    true
                })
        });
        cx.notify();
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> StatusBar {
        let left = match &self.status {
            Some((message, is_error)) => Label::new(message.clone())
                .text_xs()
                .text_color(if *is_error {
                    cx.theme().danger
                } else {
                    cx.theme().primary
                })
                .into_any_element(),
            None => Label::new(t!("sftp.ready"))
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .into_any_element(),
        };

        let mut right = h_flex().gap_3().items_center();

        for pane in [ActivePane::Local, ActivePane::Remote] {
            let selected = self.pane_selected_entries(pane);
            if !selected.is_empty() {
                let total: u64 = selected.iter().map(|entry| entry.size).sum();
                right = right.child(
                    Label::new(t!(
                        "sftp.selected_summary",
                        count = selected.len(),
                        size = format_size(total)
                    ))
                    .text_xs()
                    .text_color(cx.theme().muted_foreground),
                );
            }
        }
        right = right.child(
            Label::new(t!(
                "sftp.items_count",
                count = self.local_visible.len() + self.remote_visible.len()
            ))
            .text_xs()
            .text_color(cx.theme().muted_foreground),
        );
        if let Some((free, total)) = self.remote_free_space {
            right = right.child(
                Label::new(t!(
                    "sftp.space_free",
                    free = format_size(free),
                    total = format_size(total)
                ))
                .text_xs()
                .text_color(cx.theme().muted_foreground),
            );
        }
        right = right.child(
            Label::new(t!("sftp.footer_hint"))
                .text_xs()
                .text_color(cx.theme().muted_foreground),
        );

        StatusBar::new().left(left).right(right)
    }
}

impl Focusable for SftpView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for SftpView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let can_upload =
            self.remote_connected && !self.pane_selected_entries(ActivePane::Local).is_empty();
        let can_download =
            self.remote_connected && !self.pane_selected_entries(ActivePane::Remote).is_empty();
        let active_transfers = self
            .transfers
            .iter()
            .filter(|item| item.is_active())
            .count();

        let connection_indicator = match self.connection {
            ConnectionState::Connecting => (
                t!("sftp.connection.connecting").to_string(),
                cx.theme().warning,
            ),
            ConnectionState::Connected => (
                t!("sftp.connection.connected").to_string(),
                cx.theme().success,
            ),
            ConnectionState::Disconnected => (
                t!("sftp.connection.disconnected").to_string(),
                cx.theme().danger,
            ),
        };

        let header = h_flex()
            .h(px(44.0))
            .flex_none()
            .gap_2()
            .px_3()
            .items_center()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().sidebar)
            .child(
                Label::new("SFTP")
                    .text_base()
                    .text_color(cx.theme().primary),
            )
            .child(
                Label::new(self.title.clone())
                    .text_sm()
                    .text_color(cx.theme().foreground),
            )
            .child(
                Label::new(self.host_label.clone())
                    .text_xs()
                    .text_color(cx.theme().muted_foreground),
            )
            .child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .child(
                        div()
                            .size(px(7.0))
                            .rounded_full()
                            .bg(connection_indicator.1),
                    )
                    .child(
                        Label::new(connection_indicator.0)
                            .text_xs()
                            .text_color(connection_indicator.1),
                    ),
            )
            .when(self.connection == ConnectionState::Disconnected, |el| {
                el.child(
                    Button::new("sftp-reconnect")
                        .outline()
                        .small()
                        .icon(IconName::RotateCcw)
                        .label(t!("sftp.reconnect"))
                        .on_click(cx.listener(|this, _, _, cx| this.reconnect(cx))),
                )
            })
            .child(div().flex_1())
            .child(
                Button::new("sftp-upload")
                    .primary()
                    .small()
                    .icon(IconName::Upload)
                    .label(t!("sftp.upload_button"))
                    .disabled(!can_upload)
                    .on_click(cx.listener(|this, _, _, cx| this.upload_selected(cx))),
            )
            .child(
                Button::new("sftp-download")
                    .outline()
                    .small()
                    .icon(IconName::Download)
                    .label(t!("sftp.download_button"))
                    .disabled(!can_download)
                    .on_click(cx.listener(|this, _, _, cx| this.download_selected(cx))),
            )
            .child(
                Button::new("sftp-queue-toggle")
                    .outline()
                    .small()
                    .icon(IconName::PanelBottom)
                    .label(if active_transfers > 0 {
                        t!("sftp.queue.toggle_count", count = active_transfers)
                    } else {
                        t!("sftp.queue.title").to_string()
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.queue_open = !this.queue_open;
                        cx.notify();
                    })),
            );

        let local_pane = self.render_pane(ActivePane::Local, cx);
        let remote_pane = self.render_pane(ActivePane::Remote, cx);
        const MIN_PANE_WIDTH: Pixels = px(260.0);
        let body = div().flex_1().min_h(px(0.0)).min_w(px(0.0)).child(
            h_resizable("sftp-pane-split")
                .child(
                    resizable_panel()
                        .size_range(MIN_PANE_WIDTH..Pixels::MAX)
                        .child(div().size_full().min_w(px(0.0)).child(local_pane)),
                )
                .child(
                    resizable_panel()
                        .size_range(MIN_PANE_WIDTH..Pixels::MAX)
                        .child(div().size_full().min_w(px(0.0)).child(remote_pane)),
                ),
        );

        let queue = self.render_transfer_queue(cx);
        let conflict_overlay = self.render_conflict_overlay(cx);
        let preview_overlay = self.render_preview_overlay(cx);

        v_flex()
            .size_full()
            .relative()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .child(header)
            .child(body)
            .when_some(queue, |el, queue| el.child(queue))
            .child(self.render_status_bar(cx))
            .when_some(conflict_overlay, |el, overlay| el.child(overlay))
            .when_some(preview_overlay, |el, overlay| el.child(overlay))
    }
}

// -------------------------------------------------------------------------
// Context menus
// -------------------------------------------------------------------------

fn menu_action(
    view: &Entity<SftpView>,
    label: String,
    icon: IconName,
    handler: impl Fn(&mut SftpView, &mut Window, &mut Context<SftpView>) + 'static,
) -> PopupMenuItem {
    let view = view.clone();
    PopupMenuItem::new(label)
        .icon(Icon::new(icon))
        .on_click(move |_, window, cx| {
            view.update(cx, |this, cx| handler(this, window, cx));
        })
}

fn build_entry_menu(
    mut menu: PopupMenu,
    view: Entity<SftpView>,
    pane: ActivePane,
    remote_connected: bool,
) -> PopupMenu {
    match pane {
        ActivePane::Local => {
            menu = menu
                .item(menu_action(
                    &view,
                    t!("sftp.action.upload").to_string(),
                    IconName::Upload,
                    |this, _, cx| this.upload_selected(cx),
                ))
                .item(menu_action(
                    &view,
                    t!("sftp.action.open_default").to_string(),
                    IconName::ExternalLink,
                    |this, _, cx| this.open_selected_with_default(ActivePane::Local, cx),
                ))
                .item(PopupMenuItem::separator())
                .item(menu_action(
                    &view,
                    t!("sftp.action.rename").to_string(),
                    IconName::Pencil,
                    |this, window, cx| this.rename_selection(ActivePane::Local, window, cx),
                ))
                .item(menu_action(
                    &view,
                    t!("sftp.action.delete").to_string(),
                    IconName::Trash,
                    |this, window, cx| this.delete_selection(ActivePane::Local, window, cx),
                ))
                .item(menu_action(
                    &view,
                    t!("sftp.action.chmod").to_string(),
                    IconName::Shield,
                    |this, window, cx| this.chmod_selection(ActivePane::Local, window, cx),
                ))
                .item(PopupMenuItem::separator())
                .item(menu_action(
                    &view,
                    t!("sftp.action.copy_path").to_string(),
                    IconName::Copy,
                    |this, _, cx| this.copy_selected_paths(cx),
                ))
                .item(menu_action(
                    &view,
                    t!("sftp.action.open_terminal").to_string(),
                    IconName::Terminal,
                    |this, _, cx| this.open_terminal_for_selection(ActivePane::Local, cx),
                ))
                .item(menu_action(
                    &view,
                    t!("sftp.action.reveal_finder").to_string(),
                    IconName::FolderOpen,
                    |this, _, cx| this.reveal_in_finder(ActivePane::Local, cx),
                ));
        }
        ActivePane::Remote => {
            if remote_connected {
                menu = menu
                    .item(menu_action(
                        &view,
                        t!("sftp.action.download").to_string(),
                        IconName::Download,
                        |this, _, cx| this.download_selected(cx),
                    ))
                    .item(menu_action(
                        &view,
                        t!("sftp.action.preview_edit").to_string(),
                        IconName::Eye,
                        |this, _, cx| this.preview_selection(cx),
                    ))
                    .item(PopupMenuItem::separator())
                    .item(menu_action(
                        &view,
                        t!("sftp.action.rename").to_string(),
                        IconName::Pencil,
                        |this, window, cx| this.rename_selection(ActivePane::Remote, window, cx),
                    ))
                    .item(menu_action(
                        &view,
                        t!("sftp.action.move_to").to_string(),
                        IconName::FolderOpen,
                        |this, window, cx| this.move_selection(ActivePane::Remote, window, cx),
                    ))
                    .item(menu_action(
                        &view,
                        t!("sftp.action.duplicate").to_string(),
                        IconName::Copy,
                        |this, _, cx| this.duplicate_selection(cx),
                    ))
                    .item(menu_action(
                        &view,
                        t!("sftp.action.delete").to_string(),
                        IconName::Trash,
                        |this, window, cx| this.delete_selection(ActivePane::Remote, window, cx),
                    ))
                    .item(menu_action(
                        &view,
                        t!("sftp.action.chmod").to_string(),
                        IconName::Shield,
                        |this, window, cx| this.chmod_selection(ActivePane::Remote, window, cx),
                    ))
                    .item(PopupMenuItem::separator())
                    .item(menu_action(
                        &view,
                        t!("sftp.action.copy_path").to_string(),
                        IconName::Copy,
                        |this, _, cx| this.copy_selected_paths(cx),
                    ))
                    .item(menu_action(
                        &view,
                        t!("sftp.action.open_terminal").to_string(),
                        IconName::Terminal,
                        |this, _, cx| this.open_terminal_for_selection(ActivePane::Remote, cx),
                    ));
            } else {
                menu = menu.item(menu_action(
                    &view,
                    t!("sftp.reconnect").to_string(),
                    IconName::RotateCcw,
                    |this, _, cx| this.reconnect(cx),
                ));
            }
        }
    }
    menu
}

fn build_pane_menu(
    mut menu: PopupMenu,
    view: Entity<SftpView>,
    pane: ActivePane,
    remote_connected: bool,
) -> PopupMenu {
    let connected = pane == ActivePane::Local || remote_connected;
    if connected {
        menu = menu
            .item(menu_action(
                &view,
                t!("sftp.action.new_folder").to_string(),
                IconName::FolderPlus,
                move |this, window, cx| {
                    this.open_dialog(SftpDialogKind::NewFolder, pane, String::new(), window, cx)
                },
            ))
            .item(menu_action(
                &view,
                t!("sftp.action.refresh").to_string(),
                IconName::RefreshCw,
                move |this, _, cx| match pane {
                    ActivePane::Local => this.refresh_local(cx),
                    ActivePane::Remote => {
                        let path = this.remote_path.clone();
                        if !path.is_empty() {
                            this.request_remote_list(path);
                        }
                        cx.notify();
                    }
                },
            ))
            .item(PopupMenuItem::separator())
            .item(menu_action(
                &view,
                t!("sftp.action.toggle_hidden").to_string(),
                IconName::Eye,
                move |this, _, cx| this.toggle_hidden(pane, cx),
            ))
            .item(menu_action(
                &view,
                t!("sftp.action.edit_path").to_string(),
                IconName::Pencil,
                move |this, window, cx| this.begin_path_edit(pane, window, cx),
            ))
            .item(PopupMenuItem::separator())
            .item(menu_action(
                &view,
                t!("sftp.bookmark_add_current").to_string(),
                IconName::BookmarkPlus,
                move |this, _, cx| this.add_bookmark(pane, cx),
            ))
            .item(menu_action(
                &view,
                t!("sftp.action.open_terminal").to_string(),
                IconName::Terminal,
                move |this, _, cx| this.open_terminal_current_dir(pane, cx),
            ));
        if pane == ActivePane::Local {
            menu = menu.item(menu_action(
                &view,
                t!("sftp.action.reveal_finder").to_string(),
                IconName::FolderOpen,
                move |this, _, cx| this.reveal_in_finder(ActivePane::Local, cx),
            ));
        }
    } else {
        menu = menu.item(menu_action(
            &view,
            t!("sftp.reconnect").to_string(),
            IconName::RotateCcw,
            |this, _, cx| this.reconnect(cx),
        ));
    }
    menu
}

// -------------------------------------------------------------------------
// Local filesystem helpers
// -------------------------------------------------------------------------

fn list_local_directory(path: &Path) -> Result<Vec<SftpEntry>, String> {
    let read_dir = std::fs::read_dir(path).map_err(|error| {
        t!(
            "sftp.error.read_local_dir",
            path = path.display(),
            error = error
        )
    })?;
    let mut entries = Vec::new();
    for entry in read_dir {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                tracing::warn!("Failed to read local entry: {error}");
                continue;
            }
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        let link_meta = entry.metadata().ok();
        let is_symlink = link_meta
            .as_ref()
            .map(|metadata| metadata.file_type().is_symlink())
            .unwrap_or(false);
        let metadata = if is_symlink {
            std::fs::metadata(entry.path()).ok().or(link_meta)
        } else {
            link_meta
        };
        let is_dir = metadata.as_ref().map(|m| m.is_dir()).unwrap_or(false);
        let size = metadata.as_ref().map(|m| m.len()).unwrap_or(0);
        let modified = metadata
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs() as u32);
        let permissions = metadata.as_ref().and_then(local_permissions);
        let link_target = if is_symlink {
            std::fs::read_link(entry.path())
                .ok()
                .map(|target| target.to_string_lossy().into_owned())
        } else {
            None
        };
        entries.push(SftpEntry {
            name,
            is_dir,
            is_symlink,
            size,
            modified,
            permissions,
            link_target,
        });
    }
    entries.sort_by(|left, right| {
        right
            .is_dir
            .cmp(&left.is_dir)
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
    });
    Ok(entries)
}

#[cfg(unix)]
fn local_permissions(metadata: &std::fs::Metadata) -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    Some(metadata.mode())
}

#[cfg(not(unix))]
fn local_permissions(_metadata: &std::fs::Metadata) -> Option<u32> {
    None
}

#[cfg(unix)]
fn set_local_permissions(path: &Path, mode: u32) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let permissions = std::fs::Permissions::from_mode(mode);
    std::fs::set_permissions(path, permissions).map_err(|error| error.to_string())
}

#[cfg(not(unix))]
fn set_local_permissions(_path: &Path, _mode: u32) -> Result<(), String> {
    Err(t!("sftp.chmod.unsupported").to_string())
}

fn expand_local_path(value: &str, base: &Path) -> PathBuf {
    if value == "~" {
        return session::home_dir().unwrap_or_else(|| PathBuf::from("/"));
    }
    if let Some(rest) = value.strip_prefix("~/") {
        if let Some(home) = session::home_dir() {
            return home.join(rest);
        }
    }
    let path = PathBuf::from(value);
    if path.is_absolute() {
        path
    } else {
        base.join(path)
    }
}

fn open_with_default_app(path: &Path) {
    #[cfg(target_os = "macos")]
    let command = "open";
    #[cfg(target_os = "windows")]
    let command = "explorer";
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    let command = "xdg-open";
    if let Err(error) = std::process::Command::new(command).arg(path).spawn() {
        tracing::warn!("Failed to open {}: {error}", path.display());
    }
}

fn reveal_path(path: &Path) {
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open")
            .arg("-R")
            .arg(path)
            .spawn();
    }
    #[cfg(not(target_os = "macos"))]
    {
        let target = if path.is_dir() {
            path
        } else {
            path.parent().unwrap_or(path)
        };
        open_with_default_app(target);
    }
}

// -------------------------------------------------------------------------
// Formatting and pure helpers
// -------------------------------------------------------------------------

fn sort_and_filter(entries: &mut Vec<SftpEntry>, sort: SortState, filter: &str, show_hidden: bool) {
    let filter_lower = filter.to_lowercase();
    entries.retain(|entry| {
        (show_hidden || !entry.name.starts_with('.'))
            && (filter_lower.is_empty() || entry.name.to_lowercase().contains(&filter_lower))
    });
    entries.sort_by(|left, right| {
        let dir_order = right.is_dir.cmp(&left.is_dir);
        if dir_order != std::cmp::Ordering::Equal {
            return dir_order;
        }
        let order = match sort.key {
            SortKey::Name => left
                .name
                .to_lowercase()
                .cmp(&right.name.to_lowercase())
                .then_with(|| left.name.cmp(&right.name)),
            SortKey::Size => left.size.cmp(&right.size),
            SortKey::Modified => left.modified.unwrap_or(0).cmp(&right.modified.unwrap_or(0)),
            SortKey::Permissions => {
                format_permissions(left.permissions).cmp(&format_permissions(right.permissions))
            }
        };
        if sort.ascending {
            order
        } else {
            order.reverse()
        }
    });
}

fn file_icon(entry: &SftpEntry) -> IconName {
    if entry.is_dir {
        IconName::Folder
    } else if entry.is_symlink {
        IconName::Link
    } else {
        let lower = entry.name.to_lowercase();
        if lower.ends_with(".png")
            || lower.ends_with(".jpg")
            || lower.ends_with(".jpeg")
            || lower.ends_with(".gif")
            || lower.ends_with(".webp")
            || lower.ends_with(".svg")
            || lower.ends_with(".bmp")
        {
            IconName::FileImage
        } else if lower.ends_with(".zip")
            || lower.ends_with(".tar")
            || lower.ends_with(".gz")
            || lower.ends_with(".bz2")
            || lower.ends_with(".xz")
            || lower.ends_with(".rar")
            || lower.ends_with(".7z")
        {
            IconName::FileArchive
        } else if lower.ends_with(".sh")
            || lower.ends_with(".bash")
            || lower.ends_with(".zsh")
            || lower.ends_with(".rs")
            || lower.ends_with(".py")
            || lower.ends_with(".js")
            || lower.ends_with(".ts")
            || lower.ends_with(".go")
            || lower.ends_with(".c")
            || lower.ends_with(".cpp")
            || lower.ends_with(".json")
            || lower.ends_with(".yaml")
            || lower.ends_with(".yml")
            || lower.ends_with(".toml")
        {
            IconName::FileCode
        } else if lower.ends_with(".txt")
            || lower.ends_with(".md")
            || lower.ends_with(".log")
            || lower.ends_with(".conf")
            || lower.ends_with(".cfg")
            || lower.ends_with(".ini")
        {
            IconName::FileText
        } else {
            IconName::File
        }
    }
}

fn copy_local_path(source: &Path, dest_root: &Path) -> std::io::Result<()> {
    let metadata = std::fs::metadata(source)?;
    let name = source.file_name().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "cannot copy a path without a file name",
        )
    })?;
    let dest = dest_root.join(name);
    if metadata.is_dir() {
        let canonical_source = source.canonicalize()?;
        let canonical_root = dest_root
            .canonicalize()
            .unwrap_or_else(|_| dest_root.to_path_buf());
        if canonical_root == canonical_source || canonical_root.starts_with(&canonical_source) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "cannot copy a directory into itself",
            ));
        }
        copy_local_dir_recursive(source, &dest)?;
    } else if metadata.is_file() {
        std::fs::copy(source, &dest)?;
    }
    Ok(())
}

fn copy_local_dir_recursive(source: &Path, dest: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dest)?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        let target = dest.join(entry.file_name());
        if file_type.is_dir() {
            copy_local_dir_recursive(&entry.path(), &target)?;
        } else if file_type.is_file() {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

fn duplicate_remote_name(entries: &[SftpEntry], name: &str) -> String {
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() && !extension.is_empty() => {
            (stem, Some(extension))
        }
        _ => (name, None),
    };
    for index in 1..=10_000 {
        let suffix = if index == 1 {
            " (copy)".to_string()
        } else {
            format!(" (copy {index})")
        };
        let candidate = match extension {
            Some(extension) => format!("{stem}{suffix}.{extension}"),
            None => format!("{stem}{suffix}"),
        };
        if !entries.iter().any(|entry| entry.name == candidate) {
            return candidate;
        }
    }
    format!("{name} (copy)")
}

fn image_format_for_path(path: &str) -> Option<ImageFormat> {
    let extension = path.rsplit('.').next()?.to_ascii_lowercase();
    match extension.as_str() {
        "png" => Some(ImageFormat::Png),
        "jpg" | "jpeg" => Some(ImageFormat::Jpeg),
        "gif" => Some(ImageFormat::Gif),
        "webp" => Some(ImageFormat::Webp),
        "bmp" => Some(ImageFormat::Bmp),
        "ico" => Some(ImageFormat::Ico),
        "tif" | "tiff" => Some(ImageFormat::Tiff),
        _ => None,
    }
}

fn join_remote_path(base: &str, name: &str) -> String {
    if base == "/" {
        format!("/{name}")
    } else if base.ends_with('/') {
        format!("{base}{name}")
    } else {
        format!("{base}/{name}")
    }
}

fn parent_remote_path(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/".to_string();
    }
    match trimmed.rfind('/') {
        Some(0) => "/".to_string(),
        Some(index) => trimmed[..index].to_string(),
        None => "/".to_string(),
    }
}

fn validate_entry_name(name: &str) -> Result<(), &'static str> {
    if name.is_empty() {
        return Err(t!("sftp.error.name_empty"));
    }
    if name == "." || name == ".." {
        return Err(t!("sftp.error.name_invalid"));
    }
    if name.contains('/') || name.contains('\\') || name.contains('\0') {
        return Err(t!("sftp.error.name_separator"));
    }
    Ok(())
}

fn format_size(size: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    const TB: f64 = GB * 1024.0;
    let value = size as f64;
    if value >= TB {
        format!("{:.1} TB", value / TB)
    } else if value >= GB {
        format!("{:.1} GB", value / GB)
    } else if value >= MB {
        format!("{:.1} MB", value / MB)
    } else if value >= KB {
        format!("{:.1} KB", value / KB)
    } else {
        format!("{size} B")
    }
}

fn format_modified(modified: Option<u32>) -> String {
    let Some(seconds) = modified else {
        return "-".to_string();
    };
    let naive = chrono::DateTime::from_timestamp(seconds as i64, 0)
        .map(|time| time.with_timezone(&chrono::Local))
        .map(|time| time.format("%Y-%m-%d %H:%M").to_string());
    naive.unwrap_or_else(|| "-".to_string())
}

fn format_duration(seconds: u64) -> String {
    if seconds >= 3600 {
        format!("{}h{:02}m", seconds / 3600, (seconds % 3600) / 60)
    } else if seconds >= 60 {
        format!("{}m{:02}s", seconds / 60, seconds % 60)
    } else {
        format!("{seconds}s")
    }
}

fn format_permissions(mode: Option<u32>) -> String {
    let Some(mode) = mode else {
        return "-".to_string();
    };
    let mut result = String::with_capacity(9);
    for shift in [6, 3, 0] {
        let bits = (mode >> shift) & 0o7;
        result.push(if bits & 0o4 != 0 { 'r' } else { '-' });
        result.push(if bits & 0o2 != 0 { 'w' } else { '-' });
        result.push(if bits & 0o1 != 0 { 'x' } else { '-' });
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_remote_path_handles_roots_and_trailing_slashes() {
        assert_eq!(join_remote_path("/", "etc"), "/etc");
        assert_eq!(join_remote_path("/home", "user"), "/home/user");
        assert_eq!(join_remote_path("/home/", "user"), "/home/user");
    }

    #[test]
    fn parent_remote_path_steps_up_to_root() {
        assert_eq!(parent_remote_path("/home/user"), "/home");
        assert_eq!(parent_remote_path("/home"), "/");
        assert_eq!(parent_remote_path("/"), "/");
        assert_eq!(parent_remote_path("/home/user/"), "/home");
    }

    #[test]
    fn validate_entry_name_rejects_invalid_names() {
        assert!(validate_entry_name("report.txt").is_ok());
        assert!(validate_entry_name("").is_err());
        assert!(validate_entry_name("..").is_err());
        assert!(validate_entry_name("a/b").is_err());
    }

    #[test]
    fn format_size_uses_binary_units() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(1024), "1.0 KB");
        assert_eq!(format_size(1024 * 1024), "1.0 MB");
    }

    #[test]
    fn format_permissions_renders_rwx_bits() {
        assert_eq!(format_permissions(Some(0o755)), "rwxr-xr-x");
        assert_eq!(format_permissions(Some(0o644)), "rw-r--r--");
        assert_eq!(format_permissions(None), "-");
    }

    #[test]
    fn sort_and_filter_sorts_dirs_first_and_applies_filter() {
        let entries = vec![
            SftpEntry {
                name: "b.txt".to_string(),
                is_dir: false,
                is_symlink: false,
                size: 20,
                modified: Some(1),
                permissions: Some(0o644),
                link_target: None,
            },
            SftpEntry {
                name: "a_dir".to_string(),
                is_dir: true,
                is_symlink: false,
                size: 0,
                modified: Some(1),
                permissions: Some(0o755),
                link_target: None,
            },
            SftpEntry {
                name: ".hidden".to_string(),
                is_dir: false,
                is_symlink: false,
                size: 5,
                modified: Some(1),
                permissions: Some(0o644),
                link_target: None,
            },
        ];
        let mut visible = entries.clone();
        sort_and_filter(
            &mut visible,
            SortState {
                key: SortKey::Name,
                ascending: true,
            },
            "",
            false,
        );
        assert_eq!(visible.len(), 2);
        assert_eq!(visible[0].name, "a_dir");
        assert_eq!(visible[1].name, "b.txt");

        let mut filtered = entries;
        sort_and_filter(&mut filtered, SortState::default(), "txt", false);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].name, "b.txt");
    }
}

#[cfg(test)]
mod local_copy_tests {
    use super::*;

    #[test]
    fn copies_directory_contents_and_skips_self_copy() {
        let root =
            std::env::temp_dir().join(format!("rabby-sftp-copy-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let source = root.join("src");
        let dest = root.join("dest");
        std::fs::create_dir_all(source.join("nested")).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(source.join("a.txt"), b"hello").unwrap();
        std::fs::write(source.join("nested").join("b.txt"), b"world").unwrap();

        copy_local_path(&source, &dest).unwrap();
        assert_eq!(
            std::fs::read(dest.join("src").join("a.txt")).unwrap(),
            b"hello"
        );
        assert_eq!(
            std::fs::read(dest.join("src").join("nested").join("b.txt")).unwrap(),
            b"world"
        );

        // Copying a directory into itself must fail instead of recursing.
        assert!(copy_local_path(&root, &root.join("src")).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod image_preview_tests {
    use super::*;

    #[test]
    fn image_formats_are_recognized_by_extension() {
        assert_eq!(image_format_for_path("/tmp/a.PNG"), Some(ImageFormat::Png));
        assert_eq!(image_format_for_path("/tmp/a.jpg"), Some(ImageFormat::Jpeg));
        assert_eq!(image_format_for_path("/tmp/a.bin"), None);
    }
}

#[cfg(test)]
mod duplicate_name_tests {
    use super::*;

    fn entry(name: &str) -> SftpEntry {
        SftpEntry {
            name: name.to_string(),
            is_dir: false,
            is_symlink: false,
            size: 0,
            modified: None,
            permissions: None,
            link_target: None,
        }
    }

    #[test]
    fn duplicate_name_keeps_extension_and_increments() {
        let entries = vec![entry("a.txt"), entry("a (copy).txt")];
        assert_eq!(duplicate_remote_name(&entries, "a.txt"), "a (copy 2).txt");
        assert_eq!(duplicate_remote_name(&entries, "folder"), "folder (copy)");
    }
}
