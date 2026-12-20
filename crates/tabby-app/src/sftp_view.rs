use std::path::Path;

use gpui::{
    prelude::*, div, px, rgb, rgba, AnyElement, App, ClickEvent, Context, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Window,
};
use tabby_ssh::SftpEntry;
use tokio::sync::mpsc::UnboundedSender;

use crate::session;
use crate::sftp_session::{SftpCommand, SftpResponse};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SftpDialogKind {
    Upload,
    Download,
    NewFolder,
    Rename,
    Delete,
}

impl SftpDialogKind {
    fn title(self) -> &'static str {
        match self {
            Self::Upload => "上传文件",
            Self::Download => "下载文件",
            Self::NewFolder => "新建文件夹",
            Self::Rename => "重命名",
            Self::Delete => "删除确认",
        }
    }

    fn placeholder(self) -> &'static str {
        match self {
            Self::Upload => "本地文件路径，例如 ~/Desktop/report.pdf",
            Self::Download => "本地保存路径",
            Self::NewFolder => "文件夹名称",
            Self::Rename => "新名称",
            Self::Delete => "",
        }
    }

    fn confirm_label(self) -> &'static str {
        match self {
            Self::Upload => "上传",
            Self::Download => "下载",
            Self::NewFolder | Self::Rename => "确定",
            Self::Delete => "删除",
        }
    }
}

struct SftpDialog {
    kind: SftpDialogKind,
    input: String,
    error: Option<String>,
}

/// A GPUI view for browsing and transferring remote files over SFTP.
pub struct SftpView {
    focus_handle: FocusHandle,
    title: String,
    host_label: String,
    commands: UnboundedSender<SftpCommand>,
    current_path: String,
    entries: Vec<SftpEntry>,
    selected: Option<String>,
    status: Option<(String, bool)>,
    connected: bool,
    loading: bool,
    dialog: Option<SftpDialog>,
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
            current_path: String::new(),
            entries: Vec::new(),
            selected: None,
            status: None,
            connected: false,
            loading: true,
            dialog: None,
        }
    }

    /// Apply a response from the background SFTP session.
    pub fn handle_response(&mut self, response: SftpResponse, cx: &mut Context<Self>) {
        match response {
            SftpResponse::Listed { path, entries } => {
                self.connected = true;
                self.loading = false;
                if self.current_path != path {
                    self.selected = None;
                }
                self.current_path = path;
                self.entries = entries;
                if let Some(selected) = &self.selected {
                    if !self.entries.iter().any(|entry| &entry.name == selected) {
                        self.selected = None;
                    }
                }
            }
            SftpResponse::OperationDone { message, refresh } => {
                self.status = Some((message, false));
                if refresh {
                    self.request_list(self.current_path.clone());
                }
            }
            SftpResponse::Error {
                context,
                message,
                refresh,
            } => {
                self.loading = false;
                self.status = Some((format!("{context}: {message}"), true));
                if refresh {
                    self.request_list(self.current_path.clone());
                }
            }
        }
        cx.notify();
    }

    fn request_list(&mut self, path: String) {
        self.loading = true;
        if self.commands.send(SftpCommand::List(path)).is_err() {
            self.loading = false;
            self.connected = false;
            self.status = Some(("SFTP 会话已断开".to_string(), true));
        }
    }

    fn navigate_to(&mut self, path: String, cx: &mut Context<Self>) {
        self.selected = None;
        self.status = None;
        self.request_list(path);
        cx.notify();
    }

    fn selected_entry(&self) -> Option<&SftpEntry> {
        let name = self.selected.as_deref()?;
        self.entries.iter().find(|entry| entry.name == name)
    }

    fn open_dialog(
        &mut self,
        kind: SftpDialogKind,
        prefill: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.connected {
            return;
        }
        self.dialog = Some(SftpDialog {
            kind,
            input: prefill,
            error: None,
        });
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn submit_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        let input = dialog.input.trim().to_string();

        let validation_error = match dialog.kind {
            SftpDialogKind::Upload => {
                if input.is_empty() {
                    Some("请输入本地文件路径".to_string())
                } else {
                    let local = session::expand_tilde(&input);
                    let local_path = Path::new(&local);
                    let file_name = local_path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .map(str::to_string);
                    if !local_path.is_file() {
                        Some(format!("本地文件不存在: {local}"))
                    } else if let Some(file_name) = file_name {
                        let remote = join_remote_path(&self.current_path, &file_name);
                        if self
                            .commands
                            .send(SftpCommand::Upload { local, remote })
                            .is_err()
                        {
                            Some("SFTP 会话已断开".to_string())
                        } else {
                            self.status = Some(("正在上传...".to_string(), false));
                            None
                        }
                    } else {
                        Some("无法解析文件名".to_string())
                    }
                }
            }
            SftpDialogKind::Download => {
                let selected = self.selected_entry().cloned();
                if input.is_empty() {
                    Some("请输入本地保存路径".to_string())
                } else if let Some(entry) = selected {
                    if entry.is_dir {
                        Some("请选择文件而不是文件夹".to_string())
                    } else {
                        let remote = join_remote_path(&self.current_path, &entry.name);
                        let mut local = session::expand_tilde(&input);
                        if Path::new(&local).is_dir() {
                            local = join_local_path(&local, &entry.name);
                        }
                        if self
                            .commands
                            .send(SftpCommand::Download { remote, local })
                            .is_err()
                        {
                            Some("SFTP 会话已断开".to_string())
                        } else {
                            self.status = Some(("正在下载...".to_string(), false));
                            None
                        }
                    }
                } else {
                    Some("请先选择一个文件".to_string())
                }
            }
            SftpDialogKind::NewFolder => match validate_remote_name(&input) {
                Err(message) => Some(message.to_string()),
                Ok(()) => {
                    let path = join_remote_path(&self.current_path, &input);
                    if self.commands.send(SftpCommand::CreateDir(path)).is_err() {
                        Some("SFTP 会话已断开".to_string())
                    } else {
                        self.status = Some(("正在创建文件夹...".to_string(), false));
                        None
                    }
                }
            },
            SftpDialogKind::Rename => {
                let selected = self.selected_entry().cloned();
                match (selected, validate_remote_name(&input)) {
                    (None, _) => Some("请先选择一个文件或文件夹".to_string()),
                    (Some(_), Err(message)) => Some(message.to_string()),
                    (Some(entry), Ok(())) => {
                        if entry.name == input {
                            None
                        } else {
                            let old = join_remote_path(&self.current_path, &entry.name);
                            let new = join_remote_path(&self.current_path, &input);
                            if self.commands.send(SftpCommand::Rename { old, new }).is_err() {
                                Some("SFTP 会话已断开".to_string())
                            } else {
                                self.status = Some(("正在重命名...".to_string(), false));
                                None
                            }
                        }
                    }
                }
            }
            SftpDialogKind::Delete => {
                let selected = self.selected_entry().cloned();
                match selected {
                    None => Some("请先选择一个文件或文件夹".to_string()),
                    Some(entry) => {
                        let path = join_remote_path(&self.current_path, &entry.name);
                        if self
                            .commands
                            .send(SftpCommand::Remove {
                                path,
                                is_dir: entry.is_dir,
                            })
                            .is_err()
                        {
                            Some("SFTP 会话已断开".to_string())
                        } else {
                            self.status = Some(("正在删除...".to_string(), false));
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

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.entries.is_empty() {
            return;
        }
        let current = self
            .selected
            .as_deref()
            .and_then(|name| self.entries.iter().position(|entry| entry.name == name));
        let next = match (current, delta.is_negative()) {
            (None, false) => 0,
            (None, true) => self.entries.len() - 1,
            (Some(index), false) => (index + 1).min(self.entries.len() - 1),
            (Some(index), true) => index.saturating_sub(1),
        };
        if let Some(entry) = self.entries.get(next) {
            self.selected = Some(entry.name.clone());
        }
        cx.notify();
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
                    cx.notify();
                }
                "enter" => self.submit_dialog(cx),
                "backspace" => {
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
            "up" => self.move_selection(-1, cx),
            "down" => self.move_selection(1, cx),
            "backspace" => {
                if self.connected && self.current_path != "/" {
                    let parent = parent_remote_path(&self.current_path);
                    self.navigate_to(parent, cx);
                }
            }
            "enter" => {
                if let Some(entry) = self.selected_entry().cloned() {
                    if entry.is_dir {
                        let path = join_remote_path(&self.current_path, &entry.name);
                        self.navigate_to(path, cx);
                    }
                }
            }
            _ => {}
        }
    }

    fn format_status(&self) -> Option<AnyElement> {
        let (message, is_error) = self.status.as_ref()?;
        Some(
            div()
                .px(px(12.0))
                .py(px(4.0))
                .text_xs()
                .text_color(if *is_error {
                    rgb(0xf14c4c)
                } else {
                    rgb(0x9cdcfe)
                })
                .child(message.clone())
                .into_any_element(),
        )
    }

    fn render_toolbar_button(
        &self,
        id: &'static str,
        label: &'static str,
        enabled: bool,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        div()
            .id(id)
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(4.0))
            .text_xs()
            .bg(rgb(0x3a3a3d))
            .text_color(if enabled {
                rgb(0xdddddd)
            } else {
                rgb(0x6f6f6f)
            })
            .when(enabled, |style| {
                style
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(0x4a4a4e)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        on_click(this, window, cx);
                    }))
            })
            .child(label)
            .into_any_element()
    }

    fn render_dialog(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(dialog) = self.dialog.as_ref() else {
            return div().into_any_element();
        };
        let kind = dialog.kind;
        let display = if dialog.input.is_empty() {
            kind.placeholder().to_string()
        } else {
            dialog.input.clone()
        };
        let text_color = if dialog.input.is_empty() {
            rgb(0x6f6f6f)
        } else {
            rgb(0xeeeeee)
        };
        let selected_name = self
            .selected
            .clone()
            .unwrap_or_default();

        let body: AnyElement = if kind == SftpDialogKind::Delete {
            div()
                .text_sm()
                .text_color(rgb(0xdddddd))
                .child(format!("确定要永久删除「{selected_name}」吗？此操作不可撤销。"))
                .into_any_element()
        } else {
            div()
                .id("sftp-dialog-input")
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(4.0))
                .bg(rgb(0x1e1e1e))
                .border_1()
                .border_color(rgb(0x007acc))
                .text_sm()
                .text_color(text_color)
                .child(display)
                .on_click(cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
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
            .bg(rgba(0x000000aa))
            .child(
                div()
                    .w(px(460.0))
                    .p(px(16.0))
                    .bg(rgb(0x252526))
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(rgb(0x4a4a4e))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_color(rgb(0xffffff))
                            .text_lg()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(kind.title()),
                    )
                    .child(body)
                    .child(if let Some(error) = &dialog.error {
                        div()
                            .text_xs()
                            .text_color(rgb(0xf14c4c))
                            .child(error.clone())
                    } else {
                        div()
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(0x858585))
                            .child("Enter 确认 · Esc 取消"),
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
                                    .bg(rgb(0x3a3a3d))
                                    .text_sm()
                                    .text_color(rgb(0xcccccc))
                                    .hover(|style| style.bg(rgb(0x4a4a4e)))
                                    .child("取消")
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
                                        rgb(0xc42b1c)
                                    } else {
                                        rgb(0x007acc)
                                    })
                                    .text_sm()
                                    .text_color(rgb(0xffffff))
                                    .hover(|style| style.bg(rgb(0x1a8ad4)))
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

impl Focusable for SftpView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for SftpView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let can_go_up = self.connected && self.current_path != "/";
        let has_selection = self.selected_entry().is_some();
        let selected_is_file = self
            .selected_entry()
            .is_some_and(|entry| !entry.is_dir);
        let can_act = self.connected && has_selection;

        let header = div()
            .id("sftp-header")
            .h(px(44.0))
            .flex_none()
            .bg(rgb(0x2d2d30))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .px(px(12.0))
            .border_b_1()
            .border_color(rgb(0x3e3e42))
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.focus_handle, cx);
            }))
            .child(
                div()
                    .text_color(rgb(0x007acc))
                    .text_base()
                    .font_weight(gpui::FontWeight::BOLD)
                    .child("📁 SFTP"),
            )
            .child(
                div()
                    .text_color(rgb(0xdddddd))
                    .text_sm()
                    .child(self.title.clone()),
            )
            .child(
                div()
                    .text_color(rgb(0x858585))
                    .text_xs()
                    .child(self.host_label.clone()),
            )
            .child(div().flex_1())
            .child(self.render_toolbar_button("sftp-up", "↑ 上级", can_go_up, cx, |this, _, cx| {
                let parent = parent_remote_path(&this.current_path);
                this.navigate_to(parent, cx);
            }))
            .child(self.render_toolbar_button(
                "sftp-refresh",
                "⟳ 刷新",
                self.connected,
                cx,
                |this, _, cx| {
                    let path = this.current_path.clone();
                    this.request_list(path);
                    cx.notify();
                },
            ))
            .child(self.render_toolbar_button(
                "sftp-upload",
                "⬆ 上传",
                self.connected,
                cx,
                |this, window, cx| {
                    this.open_dialog(SftpDialogKind::Upload, String::new(), window, cx);
                },
            ))
            .child(self.render_toolbar_button(
                "sftp-download",
                "⬇ 下载",
                self.connected && selected_is_file,
                cx,
                |this, window, cx| {
                    if let Some(entry) = this.selected_entry().cloned() {
                        let prefill = default_download_path(&entry.name);
                        this.open_dialog(SftpDialogKind::Download, prefill, window, cx);
                    }
                },
            ))
            .child(self.render_toolbar_button(
                "sftp-new-folder",
                "＋ 文件夹",
                self.connected,
                cx,
                |this, window, cx| {
                    this.open_dialog(SftpDialogKind::NewFolder, String::new(), window, cx);
                },
            ))
            .child(self.render_toolbar_button(
                "sftp-rename",
                "✎ 重命名",
                can_act,
                cx,
                |this, window, cx| {
                    if let Some(entry) = this.selected_entry().cloned() {
                        this.open_dialog(SftpDialogKind::Rename, entry.name, window, cx);
                    }
                },
            ))
            .child(self.render_toolbar_button(
                "sftp-delete",
                "🗑 删除",
                can_act,
                cx,
                |this, window, cx| {
                    this.open_dialog(SftpDialogKind::Delete, String::new(), window, cx);
                },
            ));

        let path_bar = div()
            .px(px(12.0))
            .pt(px(10.0))
            .pb(px(6.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .id("sftp-path-display")
                    .w_full()
                    .px(px(10.0))
                    .py(px(6.0))
                    .bg(rgb(0x252526))
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(rgb(0x3e3e42))
                    .text_sm()
                    .text_color(rgb(0xdddddd))
                    .child(if self.current_path.is_empty() {
                        "/".to_string()
                    } else {
                        self.current_path.clone()
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        window.focus(&this.focus_handle, cx);
                    })),
            )
            .child(
                div()
                    .text_color(rgb(0x858585))
                    .text_xs()
                    .child("双击文件夹进入 · 单击选中文件 · ↑↓ 选择 · Enter 进入 · Backspace 返回上级"),
            );

        let list_header = div()
            .flex()
            .flex_none()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .px(px(12.0))
            .py(px(5.0))
            .bg(rgb(0x2a2a2c))
            .border_b_1()
            .border_color(rgb(0x3e3e42))
            .text_xs()
            .text_color(rgb(0x969696))
            .child(div().w(px(20.0)))
            .child(div().flex_1().child("名称"))
            .child(div().w(px(90.0)).text_right().child("大小"))
            .child(div().w(px(90.0)).child("权限"));

        let list_body: AnyElement = if !self.connected {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(0x858585))
                .text_sm()
                .child(if self.loading {
                    "正在连接并打开 SFTP ...".to_string()
                } else {
                    "SFTP 未连接".to_string()
                })
                .into_any_element()
        } else if self.loading && self.entries.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(0x858585))
                .text_sm()
                .child("正在加载目录...")
                .into_any_element()
        } else if self.entries.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(0x858585))
                .text_sm()
                .child("（空目录）")
                .into_any_element()
        } else {
            let rows: Vec<AnyElement> = self
                .entries
                .iter()
                .map(|entry| {
                    let name = entry.name.clone();
                    let selected = self.selected.as_deref() == Some(entry.name.as_str());
                    let is_dir = entry.is_dir;
                    let icon = if is_dir {
                        "📁"
                    } else if entry.is_symlink {
                        "🔗"
                    } else {
                        "📄"
                    };
                    let size = if is_dir {
                        "-".to_string()
                    } else {
                        format_size(entry.size)
                    };
                    let permissions = format_permissions(entry.permissions);
                    let click_name = name.clone();
                    div()
                        .id(SharedString::new(format!("sftp-entry-{name}")))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(12.0))
                        .py(px(5.0))
                        .bg(if selected {
                            rgb(0x094771)
                        } else {
                            rgb(0x1e1e1e)
                        })
                        .hover(|style| style.bg(rgb(0x2d2d30)))
                        .cursor_pointer()
                        .text_sm()
                        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.selected = Some(click_name.clone());
                            let is_directory = this
                                .entries
                                .iter()
                                .find(|entry| entry.name == click_name)
                                .is_some_and(|entry| entry.is_dir);
                            if is_directory && event.click_count() >= 2 {
                                let path =
                                    join_remote_path(&this.current_path, &click_name);
                                this.navigate_to(path, cx);
                            } else {
                                cx.notify();
                            }
                        }))
                        .child(div().w(px(20.0)).child(icon))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .truncate()
                                .text_color(if is_dir {
                                    rgb(0x9cdcfe)
                                } else {
                                    rgb(0xdddddd)
                                })
                                .child(name),
                        )
                        .child(div().w(px(90.0)).text_right().text_xs().text_color(rgb(0x969696)).child(size))
                        .child(div().w(px(90.0)).text_xs().text_color(rgb(0x969696)).child(permissions))
                        .into_any_element()
                })
                .collect();

            div()
                .id("sftp-list")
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
            .relative()
            .flex()
            .flex_col()
            .bg(rgb(0x1e1e1e))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .child(header)
            .child(path_bar)
            .when_some(self.format_status(), |parent, status| parent.child(status))
            .child(list_header)
            .child(list_body)
            .child(self.render_dialog(cx))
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

fn join_local_path(base: &str, name: &str) -> String {
    let base = base.trim_end_matches('/');
    if base.is_empty() {
        format!("/{name}")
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
        return Err("名称不能为空");
    }
    if name == "." || name == ".." {
        return Err("名称无效");
    }
    if name.contains('/') || name.contains('\\') || name.contains('\0') {
        return Err("名称不能包含路径分隔符");
    }
    Ok(())
}

fn default_download_path(file_name: &str) -> String {
    let Some(home) = session::home_dir() else {
        return file_name.to_string();
    };
    if home.join("Downloads").is_dir() {
        format!("~/Downloads/{file_name}")
    } else {
        format!("~/{file_name}")
    }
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
}
