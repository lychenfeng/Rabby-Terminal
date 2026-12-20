use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use gpui_kit::{
    div, prelude::*, px, AnyElement, App, Bounds, ClickEvent, Context, EntityInputHandler,
    FocusHandle, Focusable, InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Pixels,
    Render, SharedString, StatefulInteractiveElement, Styled, UTF16Selection, Window,
};
use std::ops::Range;
use tabby_core::t;
use tabby_ssh::SftpEntry;
use tokio::sync::mpsc::UnboundedSender;

use crate::session;
use crate::sftp_session::{SftpCommand, SftpRefresh, SftpResponse};
use crate::theme::Palette;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActivePane {
    Local,
    Remote,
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
    input: String,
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
    dialog: Option<SftpDialog>,
    /// UTF-8 byte range of the active IME composition in the dialog input.
    ime_marked_range: Option<Range<usize>>,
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
            dialog: None,
            ime_marked_range: None,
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
            self.status = Some((t!("sftp.status.downloading", name = entry.name), false));
        }
        cx.notify();
    }

    fn open_dialog(
        &mut self,
        kind: SftpDialogKind,
        prefill: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.remote_connected {
            return;
        }
        self.active_pane = ActivePane::Remote;
        self.dialog = Some(SftpDialog {
            kind,
            input: prefill,
            error: None,
        });
        self.ime_marked_range = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn ime_edit(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        mark: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.focus_handle.is_focused(window) {
            return;
        }
        let Some(dialog) = self.dialog.as_mut() else {
            return;
        };
        if dialog.kind == SftpDialogKind::Delete {
            return;
        }
        let mut marked = self.ime_marked_range.take();
        if mark {
            crate::ui::ime_replace_and_mark_text(
                &mut dialog.input,
                &mut marked,
                range_utf16,
                new_text,
            );
        } else {
            crate::ui::ime_replace_text(&mut dialog.input, &mut marked, range_utf16, new_text);
        }
        dialog.error = None;
        self.ime_marked_range = marked;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn submit_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        self.ime_marked_range = None;
        let input = dialog.input.trim().to_string();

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
            self.dialog = Some(SftpDialog {
                kind: dialog.kind,
                input: dialog.input,
                error: Some(message),
            });
        }
        cx.notify();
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
        let keystroke = &event.keystroke;
        if self.dialog.is_some() {
            match keystroke.key.as_str() {
                "escape" => {
                    self.dialog = None;
                    self.ime_marked_range = None;
                    cx.notify();
                }
                "enter" => self.submit_dialog(cx),
                "backspace" => {
                    self.ime_marked_range = None;
                    if let Some(dialog) = self.dialog.as_mut() {
                        dialog.input.pop();
                        dialog.error = None;
                    }
                    cx.notify();
                }
                _ => {
                    if keystroke.modifiers.platform || keystroke.modifiers.control {
                        return;
                    }
                    let Some(text) = keystroke.key_char.as_ref() else {
                        return;
                    };
                    if text.is_empty() || text.chars().any(|c| c.is_control()) {
                        return;
                    }
                    if let Some(dialog) = self.dialog.as_mut() {
                        dialog.input.push_str(text);
                        dialog.error = None;
                    }
                    cx.notify();
                }
            }
            return;
        }

        match keystroke.key.as_str() {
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
        enabled: bool,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let palette = Palette::current(cx);
        div()
            .id(id)
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(4.0))
            .text_xs()
            .bg(if enabled {
                palette.button
            } else {
                palette.surface_alt
            })
            .text_color(if enabled {
                palette.text
            } else {
                palette.text_dim
            })
            .when(enabled, |style| {
                style
                    .cursor_pointer()
                    .hover(|style| style.bg(palette.hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        on_click(this, window, cx);
                    }))
            })
            .child(label)
            .into_any_element()
    }

    fn render_local_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = Palette::current(cx);
        let active = self.active_pane == ActivePane::Local;
        let can_go_up = self.local_path.parent().is_some();
        let selected_name = self.local_selected.as_deref();

        let header = div()
            .id("sftp-local-header")
            .h(px(36.0))
            .flex_none()
            .bg(palette.panel)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .px(px(8.0))
            .border_b_1()
            .border_color(palette.border)
            .on_click(cx.listener(|this, _, window, cx| {
                this.active_pane = ActivePane::Local;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .child(
                div()
                    .text_color(palette.success)
                    .text_sm()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(t!("sftp.local.title")),
            )
            .child(div().flex_1())
            .child(
                self.render_action_button("local-home", "🏠", true, cx, |this, _, cx| {
                    let home = session::home_dir().unwrap_or_else(|| PathBuf::from("/"));
                    this.active_pane = ActivePane::Local;
                    this.navigate_local(home, cx);
                }),
            )
            .child(self.render_action_button(
                "local-up",
                t!("sftp.parent"),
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
            .child(
                self.render_action_button("local-refresh", "⟳", true, cx, |this, _, cx| {
                    this.active_pane = ActivePane::Local;
                    this.refresh_local(cx);
                }),
            );

        let path_bar = div()
            .id("local-path-display")
            .h(px(28.0))
            .flex_none()
            .px(px(10.0))
            .py(px(5.0))
            .bg(palette.surface)
            .border_b_1()
            .border_color(palette.border)
            .flex()
            .items_center()
            .text_xs()
            .text_color(palette.text)
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| {
                this.active_pane = ActivePane::Local;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .truncate()
                    .child(self.local_path.display().to_string()),
            );

        let list_header = div()
            .flex()
            .flex_none()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .px(px(10.0))
            .py(px(4.0))
            .bg(palette.surface_alt)
            .border_b_1()
            .border_color(palette.border)
            .text_xs()
            .text_color(palette.text_muted)
            .child(div().w(px(18.0)))
            .child(div().flex_1().child(t!("sftp.column.name")))
            .child(div().w(px(72.0)).text_right().child(t!("sftp.column.size")))
            .child(div().w(px(72.0)).child(t!("sftp.column.permissions")));

        let list_body: AnyElement = if self.local_loading && self.local_entries.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(palette.text_muted)
                .text_sm()
                .child(t!("sftp.local.loading"))
                .into_any_element()
        } else if self.local_entries.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(palette.text_muted)
                .text_sm()
                .child(t!("sftp.empty_dir"))
                .into_any_element()
        } else {
            let rows: Vec<AnyElement> = self
                .local_entries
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
                    let row_bg = if selected {
                        if active {
                            palette.selection
                        } else {
                            palette.panel
                        }
                    } else {
                        palette.background
                    };
                    div()
                        .id(SharedString::new(format!("sftp-local-entry-{name}")))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .px(px(10.0))
                        .py(px(4.0))
                        .bg(row_bg)
                        .hover(|style| style.bg(palette.panel))
                        .cursor_pointer()
                        .text_sm()
                        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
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
                        }))
                        .child(div().w(px(18.0)).child(icon))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .truncate()
                                .text_color(if is_dir {
                                    palette.accent_text
                                } else {
                                    palette.text
                                })
                                .child(name),
                        )
                        .child(
                            div()
                                .w(px(72.0))
                                .text_right()
                                .text_xs()
                                .text_color(palette.text_muted)
                                .child(size),
                        )
                        .child(
                            div()
                                .w(px(72.0))
                                .text_xs()
                                .text_color(palette.text_muted)
                                .child(permissions),
                        )
                        .into_any_element()
                })
                .collect();

            div()
                .id("sftp-local-list")
                .flex_1()
                .min_h(px(0.0))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .children(rows)
                .into_any_element()
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(palette.background)
            .border_1()
            .border_color(if active {
                palette.accent
            } else {
                palette.panel
            })
            .child(header)
            .child(path_bar)
            .child(list_header)
            .child(list_body)
            .into_any_element()
    }

    fn render_remote_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = Palette::current(cx);
        let active = self.active_pane == ActivePane::Remote;
        let can_home = self.remote_connected && !self.remote_home.is_empty();
        let can_go_up = self.remote_connected && self.remote_path != "/";
        let can_act = self.remote_connected && self.remote_selected_entry().is_some();
        let selected_name = self.remote_selected.as_deref();

        let header = div()
            .id("sftp-remote-header")
            .h(px(36.0))
            .flex_none()
            .bg(palette.panel)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .px(px(8.0))
            .border_b_1()
            .border_color(palette.border)
            .on_click(cx.listener(|this, _, window, cx| {
                this.active_pane = ActivePane::Remote;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .child(
                div()
                    .text_color(palette.accent)
                    .text_sm()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(format!("🌐 SSH · {}", self.title)),
            )
            .child(div().flex_1())
            .child(
                self.render_action_button("remote-home", "🏠", can_home, cx, |this, _, cx| {
                    this.active_pane = ActivePane::Remote;
                    let home = this.remote_home.clone();
                    if !home.is_empty() {
                        this.navigate_remote(home, cx);
                    }
                }),
            )
            .child(self.render_action_button(
                "remote-up",
                t!("sftp.parent"),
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
                "⟳",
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
                self.remote_connected,
                cx,
                |this, window, cx| {
                    this.open_dialog(SftpDialogKind::NewFolder, String::new(), window, cx);
                },
            ))
            .child(self.render_action_button(
                "remote-rename",
                "✎",
                can_act,
                cx,
                |this, window, cx| {
                    if let Some(entry) = this.remote_selected_entry().cloned() {
                        this.open_dialog(SftpDialogKind::Rename, entry.name, window, cx);
                    }
                },
            ))
            .child(self.render_action_button(
                "remote-delete",
                "🗑",
                can_act,
                cx,
                |this, window, cx| {
                    this.open_dialog(SftpDialogKind::Delete, String::new(), window, cx);
                },
            ));

        let path_bar = div()
            .id("remote-path-display")
            .h(px(28.0))
            .flex_none()
            .px(px(10.0))
            .py(px(5.0))
            .bg(palette.surface)
            .border_b_1()
            .border_color(palette.border)
            .flex()
            .items_center()
            .text_xs()
            .text_color(palette.text)
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| {
                this.active_pane = ActivePane::Remote;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .child(div().flex_1().min_w(px(0.0)).truncate().child(
                if self.remote_path.is_empty() {
                    "/".to_string()
                } else {
                    self.remote_path.clone()
                },
            ));

        let list_header = div()
            .flex()
            .flex_none()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .px(px(10.0))
            .py(px(4.0))
            .bg(palette.surface_alt)
            .border_b_1()
            .border_color(palette.border)
            .text_xs()
            .text_color(palette.text_muted)
            .child(div().w(px(18.0)))
            .child(div().flex_1().child(t!("sftp.column.name")))
            .child(div().w(px(72.0)).text_right().child(t!("sftp.column.size")))
            .child(div().w(px(72.0)).child(t!("sftp.column.permissions")));

        let list_body: AnyElement = if !self.remote_connected {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(palette.text_muted)
                .text_sm()
                .child(if self.remote_loading {
                    t!("sftp.remote.connecting").to_string()
                } else {
                    t!("sftp.remote.not_connected").to_string()
                })
                .into_any_element()
        } else if self.remote_loading && self.remote_entries.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(palette.text_muted)
                .text_sm()
                .child(t!("sftp.remote.loading"))
                .into_any_element()
        } else if self.remote_entries.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(palette.text_muted)
                .text_sm()
                .child(t!("sftp.empty_dir"))
                .into_any_element()
        } else {
            let rows: Vec<AnyElement> = self
                .remote_entries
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
                    let row_bg = if selected {
                        if active {
                            palette.selection
                        } else {
                            palette.panel
                        }
                    } else {
                        palette.background
                    };
                    div()
                        .id(SharedString::new(format!("sftp-remote-entry-{name}")))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .px(px(10.0))
                        .py(px(4.0))
                        .bg(row_bg)
                        .hover(|style| style.bg(palette.panel))
                        .cursor_pointer()
                        .text_sm()
                        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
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
                        }))
                        .child(div().w(px(18.0)).child(icon))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .truncate()
                                .text_color(if is_dir {
                                    palette.accent_text
                                } else {
                                    palette.text
                                })
                                .child(name),
                        )
                        .child(
                            div()
                                .w(px(72.0))
                                .text_right()
                                .text_xs()
                                .text_color(palette.text_muted)
                                .child(size),
                        )
                        .child(
                            div()
                                .w(px(72.0))
                                .text_xs()
                                .text_color(palette.text_muted)
                                .child(permissions),
                        )
                        .into_any_element()
                })
                .collect();

            div()
                .id("sftp-remote-list")
                .flex_1()
                .min_h(px(0.0))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .children(rows)
                .into_any_element()
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(palette.background)
            .border_1()
            .border_color(if active {
                palette.accent
            } else {
                palette.panel
            })
            .child(header)
            .child(path_bar)
            .child(list_header)
            .child(list_body)
            .into_any_element()
    }

    fn render_dialog(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let palette = Palette::current(cx);
        let Some(dialog) = self.dialog.as_ref() else {
            return div().into_any_element();
        };
        let kind = dialog.kind;
        let is_empty = dialog.input.is_empty();
        let display = if is_empty {
            kind.placeholder().to_string()
        } else {
            dialog.input.clone()
        };
        let text_color = if is_empty {
            palette.text_dim
        } else {
            palette.text_strong
        };
        let selected_name = self.remote_selected.clone().unwrap_or_default();
        let show_caret = kind != SftpDialogKind::Delete && self.focus_handle.is_focused(window);
        let marked = if show_caret {
            self.ime_marked_range.clone()
        } else {
            None
        };

        let body: AnyElement =
            if kind == SftpDialogKind::Delete {
                div()
                    .text_sm()
                    .text_color(palette.text)
                    .child(t!("sftp.confirm_delete", name = selected_name))
                    .into_any_element()
            } else {
                div()
                    .id("sftp-dialog-input")
                    .relative()
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(4.0))
                    .bg(palette.background)
                    .border_1()
                    .border_color(if show_caret {
                        palette.accent
                    } else {
                        palette.border
                    })
                    .text_sm()
                    .text_color(text_color)
                    .child(crate::ui::input_text(
                        display,
                        is_empty,
                        show_caret,
                        marked,
                        "sftp-dialog-caret",
                        palette.text_strong,
                    ))
                    .on_click(cx.listener(|this, _, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        cx.notify();
                    }))
                    .children(show_caret.then(|| {
                        crate::ui::ime_input_handler(cx.entity(), self.focus_handle.clone())
                    }))
                    .into_any_element()
            };

        div()
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(palette.backdrop)
            .child(
                div()
                    .w(px(460.0))
                    .p(px(16.0))
                    .bg(palette.surface)
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(palette.border_strong)
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_color(palette.text_strong)
                            .text_lg()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(kind.title()),
                    )
                    .child(body)
                    .child(if let Some(error) = &dialog.error {
                        div()
                            .text_xs()
                            .text_color(palette.error)
                            .child(error.clone())
                    } else {
                        div()
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(palette.text_muted)
                            .child(t!("sftp.dialog.hint")),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_end()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("sftp-dialog-cancel")
                                    .px(px(12.0))
                                    .py(px(6.0))
                                    .rounded(px(4.0))
                                    .cursor_pointer()
                                    .bg(palette.button)
                                    .text_sm()
                                    .text_color(palette.text_secondary)
                                    .hover(|style| style.bg(palette.hover))
                                    .child(t!("sftp.common.cancel"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.dialog = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("sftp-dialog-confirm")
                                    .px(px(12.0))
                                    .py(px(6.0))
                                    .rounded(px(4.0))
                                    .cursor_pointer()
                                    .bg(if kind == SftpDialogKind::Delete {
                                        palette.danger
                                    } else {
                                        palette.accent
                                    })
                                    .text_sm()
                                    .text_color(palette.on_accent)
                                    .hover(|style| style.bg(palette.accent_hover))
                                    .child(kind.confirm_label())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.submit_dialog(cx);
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }
}

impl EntityInputHandler for SftpView {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let dialog = self.dialog.as_ref()?;
        if dialog.kind == SftpDialogKind::Delete {
            return None;
        }
        crate::ui::ime_text_for_range(&dialog.input, range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let dialog = self.dialog.as_ref()?;
        if dialog.kind == SftpDialogKind::Delete {
            return None;
        }
        Some(crate::ui::ime_selected_text_range(&dialog.input))
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        let dialog = self.dialog.as_ref()?;
        if dialog.kind == SftpDialogKind::Delete {
            return None;
        }
        crate::ui::ime_marked_text_range(&dialog.input, &self.ime_marked_range)
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ime_marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ime_edit(range, text, false, window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new_text: &str,
        _new_selected_range: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ime_edit(range, new_text, true, window, cx);
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(crate::ui::ime_bounds(element_bounds))
    }

    fn character_index_for_point(
        &mut self,
        _point: gpui_kit::Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let dialog = self.dialog.as_ref()?;
        if dialog.kind == SftpDialogKind::Delete {
            return None;
        }
        Some(crate::ui::text_len_utf16(&dialog.input))
    }
}

impl Focusable for SftpView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for SftpView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::current(cx);
        let can_upload = self.remote_connected && self.local_selected_entry().is_some();
        let can_download = self.remote_connected && self.remote_selected_entry().is_some();

        let header = div()
            .id("sftp-header")
            .h(px(44.0))
            .flex_none()
            .bg(palette.panel)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .px(px(12.0))
            .border_b_1()
            .border_color(palette.border)
            .child(
                div()
                    .text_color(palette.accent)
                    .text_base()
                    .font_weight(gpui_kit::FontWeight::BOLD)
                    .child("📁 SFTP"),
            )
            .child(
                div()
                    .text_color(palette.text)
                    .text_sm()
                    .child(self.title.clone()),
            )
            .child(
                div()
                    .text_color(palette.text_muted)
                    .text_xs()
                    .child(self.host_label.clone()),
            )
            .child(div().flex_1())
            .child(self.render_action_button(
                "sftp-upload",
                t!("sftp.upload_button"),
                can_upload,
                cx,
                |this, _, cx| this.upload_selection(cx),
            ))
            .child(self.render_action_button(
                "sftp-download",
                t!("sftp.download_button"),
                can_download,
                cx,
                |this, _, cx| this.download_selection(cx),
            ));

        let local_pane = self.render_local_pane(cx);
        let remote_pane = self.render_remote_pane(cx);
        let body = div()
            .flex_1()
            .min_h(px(0.0))
            .flex()
            .flex_row()
            .child(div().flex_1().min_w(px(0.0)).h_full().child(local_pane))
            .child(div().w(px(1.0)).h_full().bg(palette.border))
            .child(div().flex_1().min_w(px(0.0)).h_full().child(remote_pane));

        let status_bar = div()
            .h(px(26.0))
            .flex_none()
            .bg(palette.surface)
            .border_t_1()
            .border_color(palette.border)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .px(px(12.0))
            .text_xs()
            .child(if let Some((message, is_error)) = &self.status {
                div()
                    .text_color(if *is_error {
                        palette.error
                    } else {
                        palette.accent_text
                    })
                    .child(message.clone())
            } else {
                div().text_color(palette.text_muted).child(t!("sftp.ready"))
            })
            .child(div().flex_1())
            .child(
                div()
                    .text_color(palette.text_dim)
                    .child(t!("sftp.footer_hint")),
            );

        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(palette.background)
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .child(header)
            .child(body)
            .child(status_bar)
            .child(self.render_dialog(window, cx))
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
