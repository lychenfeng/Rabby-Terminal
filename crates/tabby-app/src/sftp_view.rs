use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonVariants},
    dialog::{DialogAction, DialogClose, DialogFooter},
    h_flex, h_resizable,
    input::{Input, InputState},
    label::Label,
    resizable_panel,
    scroll::ScrollableElement,
    status_bar::StatusBar,
    v_flex, ActiveTheme, Disableable, Icon, Sizable, WindowExt,
};
use gpui_kit::{
    div, prelude::*, px, AnyElement, App, AppContext, Context, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Pixels, Render, Styled, Window,
};
use tabby_core::t;
use tabby_ssh::SftpEntry;
use tokio::sync::mpsc::UnboundedSender;

use crate::session;
use crate::sftp_session::{SftpCommand, SftpRefresh, SftpResponse};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActivePane {
    Local,
    Remote,
}

/// Payload dragged between the local and remote panes to start a transfer.
#[derive(Clone)]
struct DraggedFile {
    pane: ActivePane,
    name: String,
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
    Delete,
}

impl SftpDialogKind {
    fn title(self) -> &'static str {
        match self {
            Self::NewFolder => t!("sftp.dialog.title_new_folder"),
            Self::Rename => t!("sftp.dialog.title_rename"),
            Self::Delete => t!("sftp.dialog.title_delete"),
        }
    }

    fn placeholder(self) -> &'static str {
        match self {
            Self::NewFolder => t!("sftp.dialog.placeholder_folder"),
            Self::Rename => t!("sftp.dialog.placeholder_rename"),
            Self::Delete => "",
        }
    }

    fn confirm_label(self) -> &'static str {
        match self {
            Self::NewFolder | Self::Rename => t!("sftp.dialog.confirm"),
            Self::Delete => t!("sftp.common.delete"),
        }
    }
}

struct SftpDialog {
    kind: SftpDialogKind,
    pane: ActivePane,
    error: Option<String>,
}

/// A GPUI view for browsing local and remote files side by side over SFTP.
pub struct SftpView {
    focus_handle: FocusHandle,
    title: String,
    host_label: String,
    commands: UnboundedSender<SftpCommand>,
    local_path: PathBuf,
    local_entries: Vec<SftpEntry>,
    local_selected: Option<String>,
    local_loading: bool,
    remote_path: String,
    remote_home: String,
    remote_entries: Vec<SftpEntry>,
    remote_selected: Option<String>,
    remote_loading: bool,
    remote_connected: bool,
    active_pane: ActivePane,
    status: Option<(String, bool)>,
    /// Whether an upload/download is currently running (enables Cancel).
    transfer_in_progress: bool,
    dialog: Option<SftpDialog>,
    dialog_input: Option<Entity<InputState>>,
}

impl SftpView {
    pub fn new(
        title: String,
        host_label: String,
        commands: UnboundedSender<SftpCommand>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            title,
            host_label,
            commands,
            local_path: session::home_dir().unwrap_or_else(|| PathBuf::from("/")),
            local_entries: Vec::new(),
            local_selected: None,
            local_loading: true,
            remote_path: String::new(),
            remote_home: String::new(),
            remote_entries: Vec::new(),
            remote_selected: None,
            remote_loading: true,
            remote_connected: false,
            active_pane: ActivePane::Remote,
            status: None,
            transfer_in_progress: false,
            dialog: None,
            dialog_input: None,
        }
    }

    /// Kick off the initial local directory listing.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        self.refresh_local(cx);
    }

    /// Apply a response from the background SFTP session.
    pub fn handle_response(&mut self, response: SftpResponse, cx: &mut Context<Self>) {
        match response {
            SftpResponse::Listed { path, entries } => {
                self.remote_connected = true;
                self.remote_loading = false;
                if self.remote_home.is_empty() {
                    self.remote_home = path.clone();
                }
                if self.remote_path != path {
                    self.remote_selected = None;
                }
                self.remote_path = path;
                self.remote_entries = entries;
                if let Some(selected) = &self.remote_selected {
                    if !self
                        .remote_entries
                        .iter()
                        .any(|entry| &entry.name == selected)
                    {
                        self.remote_selected = None;
                    }
                }
            }
            SftpResponse::OperationDone { message, refresh } => {
                self.transfer_in_progress = false;
                self.status = Some((message, false));
                self.apply_refresh(refresh, cx);
            }
            SftpResponse::Error {
                context,
                message,
                refresh,
            } => {
                self.remote_loading = false;
                self.transfer_in_progress = false;
                self.status = Some((format!("{context}: {message}"), true));
                self.apply_refresh(refresh, cx);
            }
            SftpResponse::Progress {
                name,
                transferred,
                total,
            } => {
                self.transfer_in_progress = true;
                let message = if total > 0 {
                    let percent = (transferred.min(total) as f64 / total as f64 * 100.0) as u32;
                    t!(
                        "sftp.status.progress",
                        name = name,
                        percent = percent,
                        transferred = format_size(transferred),
                        total = format_size(total)
                    )
                } else {
                    t!(
                        "sftp.status.progress_unknown",
                        name = name,
                        transferred = format_size(transferred)
                    )
                };
                self.status = Some((message, false));
            }
            SftpResponse::Status { message } => {
                self.status = Some((message, false));
            }
        }
        cx.notify();
    }

    fn apply_refresh(&mut self, refresh: SftpRefresh, cx: &mut Context<Self>) {
        if matches!(refresh, SftpRefresh::Remote) {
            let path = self.remote_path.clone();
            self.request_remote_list(path);
        }
        if matches!(refresh, SftpRefresh::Local) {
            self.refresh_local(cx);
        }
    }

    fn request_remote_list(&mut self, path: String) {
        self.remote_loading = true;
        if self.commands.send(SftpCommand::List(path)).is_err() {
            self.remote_loading = false;
            self.remote_connected = false;
            self.status = Some((t!("sftp.status.disconnected").to_string(), true));
        }
    }

    fn navigate_remote(&mut self, path: String, cx: &mut Context<Self>) {
        self.remote_selected = None;
        self.status = None;
        self.request_remote_list(path);
        cx.notify();
    }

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
                        if let Some(selected) = &this.local_selected {
                            if !this
                                .local_entries
                                .iter()
                                .any(|entry| &entry.name == selected)
                            {
                                this.local_selected = None;
                            }
                        }
                    }
                    Err(message) => {
                        this.local_entries.clear();
                        this.local_selected = None;
                        this.status = Some((message, true));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn navigate_local(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.local_path != path {
            self.local_selected = None;
        }
        self.local_path = path;
        self.status = None;
        self.refresh_local(cx);
    }

    fn local_selected_entry(&self) -> Option<&SftpEntry> {
        let name = self.local_selected.as_deref()?;
        self.local_entries.iter().find(|entry| entry.name == name)
    }

    fn remote_selected_entry(&self) -> Option<&SftpEntry> {
        let name = self.remote_selected.as_deref()?;
        self.remote_entries.iter().find(|entry| entry.name == name)
    }

    fn upload_selection(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.local_selected_entry().cloned() else {
            self.status = Some((t!("sftp.error.select_upload").to_string(), true));
            cx.notify();
            return;
        };
        if !self.remote_connected {
            self.status = Some((t!("sftp.error.not_connected").to_string(), true));
            cx.notify();
            return;
        }
        let local_path = self.local_path.join(&entry.name);
        let local = local_path.to_string_lossy().into_owned();
        let remote = join_remote_path(&self.remote_path, &entry.name);
        if self
            .commands
            .send(SftpCommand::Upload {
                local,
                remote,
                is_dir: entry.is_dir,
            })
            .is_err()
        {
            self.status = Some((t!("sftp.status.disconnected").to_string(), true));
        } else {
            self.transfer_in_progress = true;
            self.status = Some((t!("sftp.status.uploading", name = entry.name), false));
        }
        cx.notify();
    }

    fn download_selection(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.remote_selected_entry().cloned() else {
            self.status = Some((t!("sftp.error.select_download").to_string(), true));
            cx.notify();
            return;
        };
        if !self.remote_connected {
            self.status = Some((t!("sftp.error.not_connected").to_string(), true));
            cx.notify();
            return;
        }
        let remote = join_remote_path(&self.remote_path, &entry.name);
        let local = self
            .local_path
            .join(&entry.name)
            .to_string_lossy()
            .into_owned();
        if self
            .commands
            .send(SftpCommand::Download {
                remote,
                local,
                is_dir: entry.is_dir,
            })
            .is_err()
        {
            self.status = Some((t!("sftp.status.disconnected").to_string(), true));
        } else {
            self.transfer_in_progress = true;
            self.status = Some((t!("sftp.status.downloading", name = entry.name), false));
        }
        cx.notify();
    }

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
            let selected_name = match pane {
                ActivePane::Local => self.local_selected.clone().unwrap_or_default(),
                ActivePane::Remote => self.remote_selected.clone().unwrap_or_default(),
            };
            window.open_alert_dialog(cx, move |alert, _, _| {
                let confirm_view = view.clone();
                let close_view = view.clone();
                let close_view2 = view.clone();
                alert
                    .title(kind.title())
                    .description(t!("sftp.confirm_delete", name = selected_name))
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
            let initial_focus = std::cell::Cell::new(true);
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
                    .title(kind.title())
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
                            .child(
                                DialogClose::new().trigger(|button| {
                                    button.label(t!("sftp.common.cancel")).outline()
                                }),
                            )
                            .child(
                                DialogAction::new().child(
                                    Button::new("sftp-dialog-confirm")
                                        .label(kind.confirm_label())
                                        .primary(),
                                ),
                            ),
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
            SftpDialogKind::NewFolder => match validate_remote_name(&input) {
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
                let selected = self.remote_selected_entry().cloned();
                match (selected, validate_remote_name(&input)) {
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
            SftpDialogKind::Delete => {
                let selected = self.remote_selected_entry().cloned();
                match selected {
                    None => Some(t!("sftp.error.select_remote").to_string()),
                    Some(entry) => {
                        let path = join_remote_path(&self.remote_path, &entry.name);
                        if self
                            .commands
                            .send(SftpCommand::Remove {
                                path,
                                is_dir: entry.is_dir,
                            })
                            .is_err()
                        {
                            Some(t!("sftp.status.disconnected").to_string())
                        } else {
                            self.status = Some((t!("sftp.status.deleting").to_string(), false));
                            None
                        }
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
            SftpDialogKind::NewFolder => match validate_remote_name(input) {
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
                let selected = self.local_selected_entry().cloned();
                match (selected, validate_remote_name(input)) {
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
                                    self.refresh_local(cx);
                                    None
                                }
                                Err(err) => Some(format!("{err}")),
                            }
                        }
                    }
                }
            }
            SftpDialogKind::Delete => {
                let selected = self.local_selected_entry().cloned();
                match selected {
                    None => Some(t!("sftp.error.select_local").to_string()),
                    Some(entry) => {
                        let path = self.local_path.join(&entry.name);
                        let result = if entry.is_dir {
                            std::fs::remove_dir(&path)
                        } else {
                            std::fs::remove_file(&path)
                        };
                        match result {
                            Ok(()) => {
                                self.status = Some((
                                    t!("sftp.session.status.deleted", path = path.display()),
                                    false,
                                ));
                                if self.local_selected.as_deref() == Some(entry.name.as_str()) {
                                    self.local_selected = None;
                                }
                                self.refresh_local(cx);
                                None
                            }
                            Err(err) => Some(format!("{err}")),
                        }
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

    fn move_active_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let moved = match self.active_pane {
            ActivePane::Local => {
                move_selection(&self.local_entries, &mut self.local_selected, delta)
            }
            ActivePane::Remote => {
                move_selection(&self.remote_entries, &mut self.remote_selected, delta)
            }
        };
        if moved {
            cx.notify();
        }
    }

    fn go_up_active(&mut self, cx: &mut Context<Self>) {
        match self.active_pane {
            ActivePane::Local => {
                if let Some(parent) = self.local_path.parent() {
                    let parent = parent.to_path_buf();
                    self.navigate_local(parent, cx);
                }
            }
            ActivePane::Remote => {
                if self.remote_connected && self.remote_path != "/" {
                    let parent = parent_remote_path(&self.remote_path);
                    self.navigate_remote(parent, cx);
                }
            }
        }
    }

    fn open_active_selection(&mut self, cx: &mut Context<Self>) {
        match self.active_pane {
            ActivePane::Local => {
                if let Some(entry) = self.local_selected_entry().cloned() {
                    if entry.is_dir {
                        let path = self.local_path.join(&entry.name);
                        self.navigate_local(path, cx);
                    }
                }
            }
            ActivePane::Remote => {
                if let Some(entry) = self.remote_selected_entry().cloned() {
                    if entry.is_dir {
                        let path = join_remote_path(&self.remote_path, &entry.name);
                        self.navigate_remote(path, cx);
                    }
                }
            }
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dialog.is_some() {
            return;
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
            "enter" => self.open_active_selection(cx),
            _ => {}
        }
    }

    fn render_action_button(
        &self,
        id: &'static str,
        label: &'static str,
        icon: Option<IconName>,
        enabled: bool,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Button {
        let mut button = Button::new(id)
            .ghost()
            .xsmall()
            .label(label)
            .disabled(!enabled);
        if let Some(icon) = icon {
            button = button.icon(Icon::new(icon));
        }
        button.on_click(cx.listener(move |this, _, window, cx| {
            if enabled {
                on_click(this, window, cx);
            }
        }))
    }

    fn render_local_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        let active = self.active_pane == ActivePane::Local;
        let can_go_up = self.local_path.parent().is_some();
        let selected_name = self.local_selected.as_deref();

        let header = h_flex()
            .id("sftp-local-header")
            .h(px(36.0))
            .flex_none()
            .gap_2()
            .px_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().sidebar)
            .on_click(cx.listener(|this, _, window, cx| {
                this.active_pane = ActivePane::Local;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .child(
                Label::new(t!("sftp.local.title"))
                    .text_sm()
                    .text_color(cx.theme().success),
            )
            .child(div().flex_1())
            .child(self.render_action_button(
                "local-home",
                "",
                Some(IconName::House),
                true,
                cx,
                |this, _, cx| {
                    let home = session::home_dir().unwrap_or_else(|| PathBuf::from("/"));
                    this.active_pane = ActivePane::Local;
                    this.navigate_local(home, cx);
                },
            ))
            .child(self.render_action_button(
                "local-up",
                t!("sftp.parent"),
                Some(IconName::ArrowUp),
                can_go_up,
                cx,
                |this, _, cx| {
                    this.active_pane = ActivePane::Local;
                    if let Some(parent) = this.local_path.parent() {
                        let parent = parent.to_path_buf();
                        this.navigate_local(parent, cx);
                    }
                },
            ))
            .child(self.render_action_button(
                "local-new-folder",
                t!("sftp.local.new_folder_button"),
                Some(IconName::FolderPlus),
                true,
                cx,
                |this, window, cx| {
                    this.open_dialog(
                        SftpDialogKind::NewFolder,
                        ActivePane::Local,
                        String::new(),
                        window,
                        cx,
                    );
                },
            ))
            .child(self.render_action_button(
                "local-rename",
                "",
                Some(IconName::Pencil),
                self.local_selected_entry().is_some(),
                cx,
                |this, window, cx| {
                    if let Some(entry) = this.local_selected_entry().cloned() {
                        this.open_dialog(
                            SftpDialogKind::Rename,
                            ActivePane::Local,
                            entry.name,
                            window,
                            cx,
                        );
                    }
                },
            ))
            .child(self.render_action_button(
                "local-delete",
                "",
                Some(IconName::Trash),
                self.local_selected_entry().is_some(),
                cx,
                |this, window, cx| {
                    this.open_dialog(
                        SftpDialogKind::Delete,
                        ActivePane::Local,
                        String::new(),
                        window,
                        cx,
                    );
                },
            ))
            .child(self.render_action_button(
                "local-refresh",
                "",
                Some(IconName::RefreshCw),
                true,
                cx,
                |this, _, cx| {
                    this.active_pane = ActivePane::Local;
                    this.refresh_local(cx);
                },
            ));

        let path_bar = h_flex()
            .id("local-path-display")
            .h(px(28.0))
            .flex_none()
            .px_3()
            .gap_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .on_click(cx.listener(|this, _, window, cx| {
                this.active_pane = ActivePane::Local;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .child(
                Label::new(self.local_path.display().to_string())
                    .text_xs()
                    .text_color(cx.theme().foreground),
            );

        let list_header = h_flex()
            .flex_none()
            .gap_2()
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(div().w(px(18.0)))
            .child(
                Label::new(t!("sftp.column.name"))
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .flex_1(),
            )
            .child(
                Label::new(t!("sftp.column.size"))
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .w(px(72.0))
                    .text_right(),
            )
            .child(
                Label::new(t!("sftp.column.permissions"))
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .w(px(72.0)),
            );

        let list_body: AnyElement = if self.local_loading && self.local_entries.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Label::new(t!("sftp.local.loading"))
                        .text_sm()
                        .text_color(cx.theme().muted_foreground),
                )
                .into_any_element()
        } else if self.local_entries.is_empty() {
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
            let rows: Vec<AnyElement> =
                self.local_entries
                    .iter()
                    .map(|entry| {
                        let name = entry.name.clone();
                        let selected = selected_name == Some(name.as_str());
                        let is_dir = entry.is_dir;
                        let icon = file_icon(entry);
                        let size = if is_dir {
                            "-".to_string()
                        } else {
                            format_size(entry.size)
                        };
                        let permissions = format_permissions(entry.permissions);
                        let click_name = name.clone();
                        h_flex()
                            .id(gpui_kit::SharedString::new(format!(
                                "sftp-local-entry-{name}"
                            )))
                            .gap_2()
                            .px_3()
                            .py_1()
                            .when(selected, |el| {
                                el.bg(if active {
                                    cx.theme().selection
                                } else {
                                    cx.theme().muted
                                })
                            })
                            .hover(|style| style.bg(cx.theme().muted))
                            .on_click(cx.listener(
                                move |this, event: &gpui_kit::ClickEvent, window, cx| {
                                    window.focus(&this.focus_handle, cx);
                                    this.active_pane = ActivePane::Local;
                                    this.local_selected = Some(click_name.clone());
                                    let is_directory = this
                                        .local_entries
                                        .iter()
                                        .find(|entry| entry.name == click_name)
                                        .is_some_and(|entry| entry.is_dir);
                                    if is_directory && event.click_count() >= 2 {
                                        let path = this.local_path.join(&click_name);
                                        this.navigate_local(path, cx);
                                    } else {
                                        cx.notify();
                                    }
                                },
                            ))
                            .on_drag(
                                DraggedFile {
                                    pane: ActivePane::Local,
                                    name: name.clone(),
                                },
                                |dragged, _, _, cx| {
                                    let label = dragged.name.clone();
                                    cx.new(|_| SftpDragGhost { label })
                                },
                            )
                            .child(div().w(px(18.0)).child(icon))
                            .child(Label::new(name.clone()).flex_1().text_sm().text_color(
                                if is_dir {
                                    cx.theme().primary
                                } else {
                                    cx.theme().foreground
                                },
                            ))
                            .child(
                                Label::new(size)
                                    .w(px(72.0))
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground),
                            )
                            .child(
                                Label::new(permissions)
                                    .w(px(72.0))
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground),
                            )
                            .into_any_element()
                    })
                    .collect();

            div()
                .id("sftp-local-list")
                .flex_1()
                .min_h(px(0.0))
                .overflow_y_scrollbar()
                .on_drop(cx.listener(|this, dragged: &DraggedFile, _, cx| {
                    if dragged.pane == ActivePane::Remote && this.remote_connected {
                        this.remote_selected = Some(dragged.name.clone());
                        this.download_selection(cx);
                    }
                }))
                .children(rows)
                .into_any_element()
        };

        v_flex()
            .size_full()
            .border_1()
            .border_color(if active {
                cx.theme().primary
            } else {
                cx.theme().border
            })
            .child(header)
            .child(path_bar)
            .child(list_header)
            .child(list_body)
            .into_any_element()
    }

    fn render_remote_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        let active = self.active_pane == ActivePane::Remote;
        let can_home = self.remote_connected && !self.remote_home.is_empty();
        let can_go_up = self.remote_connected && self.remote_path != "/";
        let can_act = self.remote_connected && self.remote_selected_entry().is_some();
        let selected_name = self.remote_selected.as_deref();

        let header = h_flex()
            .id("sftp-remote-header")
            .h(px(36.0))
            .flex_none()
            .gap_2()
            .px_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().sidebar)
            .on_click(cx.listener(|this, _, window, cx| {
                this.active_pane = ActivePane::Remote;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .child(
                Label::new(format!("SSH · {}", self.title))
                    .text_sm()
                    .text_color(cx.theme().primary),
            )
            .child(div().flex_1())
            .child(self.render_action_button(
                "remote-home",
                "",
                Some(IconName::House),
                can_home,
                cx,
                |this, _, cx| {
                    this.active_pane = ActivePane::Remote;
                    let home = this.remote_home.clone();
                    if !home.is_empty() {
                        this.navigate_remote(home, cx);
                    }
                },
            ))
            .child(self.render_action_button(
                "remote-up",
                t!("sftp.parent"),
                Some(IconName::ArrowUp),
                can_go_up,
                cx,
                |this, _, cx| {
                    this.active_pane = ActivePane::Remote;
                    let parent = parent_remote_path(&this.remote_path);
                    this.navigate_remote(parent, cx);
                },
            ))
            .child(self.render_action_button(
                "remote-refresh",
                "",
                Some(IconName::RefreshCw),
                self.remote_connected,
                cx,
                |this, _, cx| {
                    this.active_pane = ActivePane::Remote;
                    let path = this.remote_path.clone();
                    this.request_remote_list(path);
                    cx.notify();
                },
            ))
            .child(self.render_action_button(
                "remote-new-folder",
                t!("sftp.remote.new_folder_button"),
                Some(IconName::FolderPlus),
                self.remote_connected,
                cx,
                |this, window, cx| {
                    this.open_dialog(
                        SftpDialogKind::NewFolder,
                        ActivePane::Remote,
                        String::new(),
                        window,
                        cx,
                    );
                },
            ))
            .child(self.render_action_button(
                "remote-rename",
                "",
                Some(IconName::Pencil),
                can_act,
                cx,
                |this, window, cx| {
                    if let Some(entry) = this.remote_selected_entry().cloned() {
                        this.open_dialog(
                            SftpDialogKind::Rename,
                            ActivePane::Remote,
                            entry.name,
                            window,
                            cx,
                        );
                    }
                },
            ))
            .child(self.render_action_button(
                "remote-delete",
                "",
                Some(IconName::Trash),
                can_act,
                cx,
                |this, window, cx| {
                    this.open_dialog(
                        SftpDialogKind::Delete,
                        ActivePane::Remote,
                        String::new(),
                        window,
                        cx,
                    );
                },
            ));

        let path_bar = h_flex()
            .id("remote-path-display")
            .h(px(28.0))
            .flex_none()
            .px_3()
            .gap_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .on_click(cx.listener(|this, _, window, cx| {
                this.active_pane = ActivePane::Remote;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .child(
                Label::new(if self.remote_path.is_empty() {
                    "/".to_string()
                } else {
                    self.remote_path.clone()
                })
                .text_xs()
                .text_color(cx.theme().foreground),
            );

        let list_header = h_flex()
            .flex_none()
            .gap_2()
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(div().w(px(18.0)))
            .child(
                Label::new(t!("sftp.column.name"))
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .flex_1(),
            )
            .child(
                Label::new(t!("sftp.column.size"))
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .w(px(72.0))
                    .text_right(),
            )
            .child(
                Label::new(t!("sftp.column.permissions"))
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .w(px(72.0)),
            );

        let list_body: AnyElement = if !self.remote_connected {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Label::new(if self.remote_loading {
                        t!("sftp.remote.connecting").to_string()
                    } else {
                        t!("sftp.remote.not_connected").to_string()
                    })
                    .text_sm()
                    .text_color(cx.theme().muted_foreground),
                )
                .into_any_element()
        } else if self.remote_loading && self.remote_entries.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Label::new(t!("sftp.remote.loading"))
                        .text_sm()
                        .text_color(cx.theme().muted_foreground),
                )
                .into_any_element()
        } else if self.remote_entries.is_empty() {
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
            let rows: Vec<AnyElement> =
                self.remote_entries
                    .iter()
                    .map(|entry| {
                        let name = entry.name.clone();
                        let selected = selected_name == Some(name.as_str());
                        let is_dir = entry.is_dir;
                        let icon = file_icon(entry);
                        let size = if is_dir {
                            "-".to_string()
                        } else {
                            format_size(entry.size)
                        };
                        let permissions = format_permissions(entry.permissions);
                        let click_name = name.clone();
                        h_flex()
                            .id(gpui_kit::SharedString::new(format!(
                                "sftp-remote-entry-{name}"
                            )))
                            .gap_2()
                            .px_3()
                            .py_1()
                            .when(selected, |el| {
                                el.bg(if active {
                                    cx.theme().selection
                                } else {
                                    cx.theme().muted
                                })
                            })
                            .hover(|style| style.bg(cx.theme().muted))
                            .on_click(cx.listener(
                                move |this, event: &gpui_kit::ClickEvent, window, cx| {
                                    window.focus(&this.focus_handle, cx);
                                    this.active_pane = ActivePane::Remote;
                                    this.remote_selected = Some(click_name.clone());
                                    let is_directory = this
                                        .remote_entries
                                        .iter()
                                        .find(|entry| entry.name == click_name)
                                        .is_some_and(|entry| entry.is_dir);
                                    if is_directory && event.click_count() >= 2 {
                                        let path = join_remote_path(&this.remote_path, &click_name);
                                        this.navigate_remote(path, cx);
                                    } else {
                                        cx.notify();
                                    }
                                },
                            ))
                            .on_drag(
                                DraggedFile {
                                    pane: ActivePane::Remote,
                                    name: name.clone(),
                                },
                                |dragged, _, _, cx| {
                                    let label = dragged.name.clone();
                                    cx.new(|_| SftpDragGhost { label })
                                },
                            )
                            .child(div().w(px(18.0)).child(icon))
                            .child(Label::new(name.clone()).flex_1().text_sm().text_color(
                                if is_dir {
                                    cx.theme().primary
                                } else {
                                    cx.theme().foreground
                                },
                            ))
                            .child(
                                Label::new(size)
                                    .w(px(72.0))
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground),
                            )
                            .child(
                                Label::new(permissions)
                                    .w(px(72.0))
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground),
                            )
                            .into_any_element()
                    })
                    .collect();

            div()
                .id("sftp-remote-list")
                .flex_1()
                .min_h(px(0.0))
                .overflow_y_scrollbar()
                .on_drop(cx.listener(|this, dragged: &DraggedFile, _, cx| {
                    if dragged.pane == ActivePane::Local && this.remote_connected {
                        this.local_selected = Some(dragged.name.clone());
                        this.upload_selection(cx);
                    }
                }))
                .children(rows)
                .into_any_element()
        };

        v_flex()
            .size_full()
            .border_1()
            .border_color(if active {
                cx.theme().primary
            } else {
                cx.theme().border
            })
            .child(header)
            .child(path_bar)
            .child(list_header)
            .child(list_body)
            .into_any_element()
    }
}

impl Focusable for SftpView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for SftpView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let can_upload = self.remote_connected && self.local_selected_entry().is_some();
        let can_download = self.remote_connected && self.remote_selected_entry().is_some();

        let header = h_flex()
            .h(px(44.0))
            .flex_none()
            .gap_2()
            .px_3()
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
            .child(div().flex_1())
            .child(
                Button::new("sftp-upload")
                    .primary()
                    .small()
                    .icon(IconName::Upload)
                    .label(t!("sftp.upload_button"))
                    .disabled(!can_upload)
                    .on_click(cx.listener(|this, _, _, cx| this.upload_selection(cx))),
            )
            .child(
                Button::new("sftp-download")
                    .outline()
                    .small()
                    .icon(IconName::Download)
                    .label(t!("sftp.download_button"))
                    .disabled(!can_download)
                    .on_click(cx.listener(|this, _, _, cx| this.download_selection(cx))),
            )
            .child(
                Button::new("sftp-cancel-transfer")
                    .outline()
                    .small()
                    .label(t!("sftp.cancel_button"))
                    .disabled(!self.transfer_in_progress)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.commands.send(SftpCommand::CancelTransfer).is_ok() {
                            this.status = Some((t!("sftp.status.cancelling").to_string(), false));
                        }
                        cx.notify();
                    })),
            );

        let local_pane = self.render_local_pane(cx);
        let remote_pane = self.render_remote_pane(cx);
        // Both panes stay usable: the divider cannot squeeze either side below
        // this width.
        const MIN_PANE_WIDTH: Pixels = px(160.0);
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

        let status_bar = StatusBar::new()
            .left(match &self.status {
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
            })
            .right(
                Label::new(t!("sftp.footer_hint"))
                    .text_xs()
                    .text_color(cx.theme().muted_foreground),
            );

        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .child(header)
            .child(body)
            .child(status_bar)
    }
}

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
        entries.push(SftpEntry {
            name,
            is_dir,
            is_symlink,
            size,
            modified,
            permissions,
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

fn move_selection(entries: &[SftpEntry], selected: &mut Option<String>, delta: isize) -> bool {
    if entries.is_empty() {
        return false;
    }
    let current = selected
        .as_deref()
        .and_then(|name| entries.iter().position(|entry| entry.name == name));
    let next = match (current, delta.is_negative()) {
        (None, false) => 0,
        (None, true) => entries.len() - 1,
        (Some(index), false) => (index + 1).min(entries.len() - 1),
        (Some(index), true) => index.saturating_sub(1),
    };
    if let Some(entry) = entries.get(next) {
        *selected = Some(entry.name.clone());
        true
    } else {
        false
    }
}

fn file_icon(entry: &SftpEntry) -> &'static str {
    if entry.is_dir {
        "📁"
    } else if entry.is_symlink {
        "🔗"
    } else {
        "📄"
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

fn validate_remote_name(name: &str) -> Result<(), &'static str> {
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
    fn validate_remote_name_rejects_invalid_names() {
        assert!(validate_remote_name("report.txt").is_ok());
        assert!(validate_remote_name("").is_err());
        assert!(validate_remote_name("..").is_err());
        assert!(validate_remote_name("a/b").is_err());
    }

    #[test]
    fn format_size_uses_binary_units() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(1023), "1023 B");
        assert_eq!(format_size(1024), "1.0 KB");
        assert_eq!(format_size(1024 * 1024), "1.0 MB");
    }

    #[test]
    fn format_permissions_renders_rwx() {
        assert_eq!(format_permissions(Some(0o100644)), "rw-r--r--");
        assert_eq!(format_permissions(Some(0o40755)), "rwxr-xr-x");
        assert_eq!(format_permissions(None), "-");
    }

    #[test]
    fn list_local_directory_sorts_directories_first() {
        let dir = tempfile::TempDir::new().unwrap();
        std::fs::write(dir.path().join("zeta.txt"), b"hello").unwrap();
        std::fs::create_dir(dir.path().join("alpha")).unwrap();
        std::fs::write(dir.path().join("beta.txt"), b"hi").unwrap();

        let entries = list_local_directory(dir.path()).unwrap();
        let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, vec!["alpha", "beta.txt", "zeta.txt"]);
        assert!(entries[0].is_dir);
        assert!(!entries[1].is_dir);
        assert_eq!(entries[1].size, 2);
    }

    #[test]
    fn move_selection_clamps_to_bounds() {
        let entries = vec![
            SftpEntry {
                name: "a".to_string(),
                is_dir: false,
                is_symlink: false,
                size: 0,
                modified: None,
                permissions: None,
            },
            SftpEntry {
                name: "b".to_string(),
                is_dir: false,
                is_symlink: false,
                size: 0,
                modified: None,
                permissions: None,
            },
        ];
        let mut selected = None;
        assert!(move_selection(&entries, &mut selected, -1));
        assert_eq!(selected.as_deref(), Some("b"));
        assert!(move_selection(&entries, &mut selected, 1));
        assert_eq!(selected.as_deref(), Some("b"));
        assert!(move_selection(&entries, &mut selected, -1));
        assert_eq!(selected.as_deref(), Some("a"));
    }
}
