use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, InteractiveElement, IntoElement,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window, div, px, rgb,
};
use tabby_settings::{AppSettings, SettingsManager};

/// Events emitted by the settings view.
#[derive(Debug, Clone)]
pub enum SettingsEvent {
    /// The user asked to leave the settings view.
    Close,
}

/// Which settings section is currently displayed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsSection {
    Appearance,
    Terminal,
    Ssh,
    General,
}

impl SettingsSection {
    pub fn title(&self) -> &'static str {
        match self {
            SettingsSection::Appearance => "外观",
            SettingsSection::Terminal => "终端",
            SettingsSection::Ssh => "SSH",
            SettingsSection::General => "通用",
        }
    }
}

/// The settings view (T-C03 / FR-CF02).
///
/// Provides a sectioned settings UI bound to [`AppSettings`], persisted
/// through [`SettingsManager`].
pub struct SettingsView {
    manager: SettingsManager,
    active_section: SettingsSection,
    focus_handle: FocusHandle,
    /// Callback invoked after any change is persisted.
    on_change: Option<Box<dyn Fn(&AppSettings) + 'static>>,
}

impl SettingsView {
    pub fn new(manager: SettingsManager, cx: &mut Context<Self>) -> Self {
        Self {
            manager,
            active_section: SettingsSection::Appearance,
            focus_handle: cx.focus_handle(),
            on_change: None,
        }
    }

    pub fn with_on_change(mut self, f: impl Fn(&AppSettings) + 'static) -> Self {
        self.on_change = Some(Box::new(f));
        self
    }

    pub fn settings(&self) -> &AppSettings {
        self.manager.settings()
    }

    pub fn set_section(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        self.active_section = section;
        cx.notify();
    }

    fn persist(&mut self, cx: &mut Context<Self>) {
        if let Err(e) = self.manager.save() {
            tracing::error!("Failed to save settings: {}", e);
        }
        if let Some(ref f) = self.on_change {
            f(self.manager.settings());
        }
        cx.notify();
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let sections = [
            SettingsSection::Appearance,
            SettingsSection::Terminal,
            SettingsSection::Ssh,
            SettingsSection::General,
        ];

        div()
            .w(px(160.0))
            .h_full()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .p(px(8.0))
            .bg(rgb(0x252526))
            .child(
                div()
                    .id("settings-back")
                    .px(px(10.0))
                    .py(px(6.0))
                    .mb(px(6.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .text_color(rgb(0x9cdcfe))
                    .text_sm()
                    .hover(|style| style.bg(rgb(0x3e3e42)))
                    .child("← 返回首页")
                    .on_click(cx.listener(|_this, _, _, cx| {
                        cx.emit(SettingsEvent::Close);
                    })),
            )
            .children(sections.into_iter().map(|section| {
                let is_active = self.active_section == section;
                let id_name: SharedString =
                    SharedString::new(format!("settings-section-{}", section.title()));
                div()
                    .id(id_name)
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .bg(if is_active { rgb(0x007acc) } else { rgb(0x252526) })
                    .text_color(if is_active {
                        rgb(0xffffff)
                    } else {
                        rgb(0xcccccc)
                    })
                    .text_sm()
                    .child(section.title())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_section(section, cx);
                    }))
            }))
    }

    fn render_appearance(&mut self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let theme = self.manager.settings().appearance.theme.clone();
        let tab_position = self.manager.settings().appearance.tab_position.clone();
        let show_tab_bar = self.manager.settings().appearance.show_tab_bar;
        let window_padding = self.manager.settings().appearance.window_padding;

        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(Self::section_title("外观"))
            .child(Self::row(
                "主题",
                div()
                    .id("theme-select")
                    .px(px(8.0))
                    .py(px(4.0))
                    .bg(rgb(0x252526))
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(rgb(0x3e3e42))
                    .text_color(rgb(0xcccccc))
                    .text_sm()
                    .cursor_pointer()
                    .child(theme.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        // Cycle through themes.
                        let next = match this.manager.settings().appearance.theme.as_str() {
                            "dark" => "light",
                            "light" => "high-contrast",
                            _ => "dark",
                        };
                        this.manager.settings_mut().appearance.theme = next.to_string();
                        this.persist(cx);
                    })),
            ))
            .child(Self::row(
                "标签页位置",
                div()
                    .id("tab-position-select")
                    .px(px(8.0))
                    .py(px(4.0))
                    .bg(rgb(0x252526))
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(rgb(0x3e3e42))
                    .text_color(rgb(0xcccccc))
                    .text_sm()
                    .cursor_pointer()
                    .child(tab_position)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let next = match this.manager.settings().appearance.tab_position.as_str()
                        {
                            "top" => "bottom",
                            "bottom" => "left",
                            "left" => "right",
                            _ => "top",
                        };
                        this.manager.settings_mut().appearance.tab_position = next.to_string();
                        this.persist(cx);
                    })),
            ))
            .child(Self::toggle_row(
                "显示标签栏",
                show_tab_bar,
                cx.listener(move |this, _, _, cx| {
                    this.manager.settings_mut().appearance.show_tab_bar =
                        !this.manager.settings().appearance.show_tab_bar;
                    this.persist(cx);
                }),
            ))
            .child(Self::row(
                "窗口内边距",
                div()
                    .text_color(rgb(0xcccccc))
                    .text_sm()
                    .child(format!("{}px", window_padding)),
            ))
    }

    fn render_terminal(&mut self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let font_family = self.manager.settings().terminal.font_family.clone();
        let font_size = self.manager.settings().terminal.font_size;
        let scrollback = self.manager.settings().terminal.scrollback_lines;
        let cursor_shape = self.manager.settings().terminal.cursor_shape.clone();
        let cursor_blink = self.manager.settings().terminal.cursor_blink;
        let color_scheme = self.manager.settings().terminal.color_scheme.clone();

        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(Self::section_title("终端"))
            .child(Self::row(
                "字体",
                div()
                    .id("font-family-select")
                    .px(px(8.0))
                    .py(px(4.0))
                    .bg(rgb(0x252526))
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(rgb(0x3e3e42))
                    .text_color(rgb(0xcccccc))
                    .text_sm()
                    .cursor_pointer()
                    .child(font_family)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let next = match this.manager.settings().terminal.font_family.as_str() {
                            "Monospace" => "Menlo",
                            "Menlo" => "Monaco",
                            "Monaco" => "Courier New",
                            _ => "Monospace",
                        };
                        this.manager.settings_mut().terminal.font_family = next.to_string();
                        this.persist(cx);
                    })),
            ))
            .child(Self::row(
                "字号",
                div()
                    .text_color(rgb(0xcccccc))
                    .text_sm()
                    .child(format!("{:.0}px", font_size)),
            ))
            .child(Self::row(
                "回滚行数",
                div()
                    .text_color(rgb(0xcccccc))
                    .text_sm()
                    .child(format!("{}", scrollback)),
            ))
            .child(Self::row(
                "光标形状",
                div()
                    .id("cursor-shape-select")
                    .px(px(8.0))
                    .py(px(4.0))
                    .bg(rgb(0x252526))
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(rgb(0x3e3e42))
                    .text_color(rgb(0xcccccc))
                    .text_sm()
                    .cursor_pointer()
                    .child(cursor_shape)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let next = match this.manager.settings().terminal.cursor_shape.as_str() {
                            "block" => "underline",
                            "underline" => "bar",
                            _ => "block",
                        };
                        this.manager.settings_mut().terminal.cursor_shape = next.to_string();
                        this.persist(cx);
                    })),
            ))
            .child(Self::toggle_row(
                "光标闪烁",
                cursor_blink,
                cx.listener(move |this, _, _, cx| {
                    this.manager.settings_mut().terminal.cursor_blink =
                        !this.manager.settings().terminal.cursor_blink;
                    this.persist(cx);
                }),
            ))
            .child(Self::row(
                "配色方案",
                div()
                    .id("color-scheme-select")
                    .px(px(8.0))
                    .py(px(4.0))
                    .bg(rgb(0x252526))
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(rgb(0x3e3e42))
                    .text_color(rgb(0xcccccc))
                    .text_sm()
                    .cursor_pointer()
                    .child(color_scheme)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let next = match this.manager.settings().terminal.color_scheme.as_str() {
                            "default" => "monokai",
                            "monokai" => "dracula",
                            "dracula" => "solarized-dark",
                            _ => "default",
                        };
                        this.manager.settings_mut().terminal.color_scheme = next.to_string();
                        this.persist(cx);
                    })),
            ))
    }

    fn render_ssh(&mut self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let default_port = self.manager.settings().ssh.default_port;
        let default_username = self.manager.settings().ssh.default_username.clone();
        let known_hosts = self.manager.settings().ssh.known_hosts_path.clone();
        let private_key = self.manager.settings().ssh.private_key_path.clone();
        let compression = self.manager.settings().ssh.compression;

        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(Self::section_title("SSH"))
            .child(Self::row(
                "默认端口",
                div()
                    .text_color(rgb(0xcccccc))
                    .text_sm()
                    .child(format!("{}", default_port)),
            ))
            .child(Self::row(
                "默认用户名",
                div()
                    .text_color(rgb(0x858585))
                    .text_sm()
                    .child(if default_username.is_empty() {
                        "（未设置）".to_string()
                    } else {
                        default_username
                    }),
            ))
            .child(Self::row(
                "known_hosts",
                div()
                    .text_color(rgb(0x858585))
                    .text_sm()
                    .child(known_hosts),
            ))
            .child(Self::row(
                "私钥路径",
                div()
                    .text_color(rgb(0x858585))
                    .text_sm()
                    .child(private_key),
            ))
            .child(Self::toggle_row(
                "压缩",
                compression,
                cx.listener(move |this, _, _, cx| {
                    this.manager.settings_mut().ssh.compression =
                        !this.manager.settings().ssh.compression;
                    this.persist(cx);
                }),
            ))
    }

    fn render_general(&mut self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let language = self.manager.settings().general.language.clone();
        let auto_update = self.manager.settings().general.auto_update;
        let check_updates = self.manager.settings().general.check_updates_on_start;
        let telemetry = self.manager.settings().general.telemetry;

        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(Self::section_title("通用"))
            .child(Self::row(
                "语言",
                div()
                    .id("language-select")
                    .px(px(8.0))
                    .py(px(4.0))
                    .bg(rgb(0x252526))
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(rgb(0x3e3e42))
                    .text_color(rgb(0xcccccc))
                    .text_sm()
                    .cursor_pointer()
                    .child(language)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let next = match this.manager.settings().general.language.as_str() {
                            "en" => "zh",
                            _ => "en",
                        };
                        this.manager.settings_mut().general.language = next.to_string();
                        this.persist(cx);
                    })),
            ))
            .child(Self::toggle_row(
                "自动更新",
                auto_update,
                cx.listener(move |this, _, _, cx| {
                    this.manager.settings_mut().general.auto_update =
                        !this.manager.settings().general.auto_update;
                    this.persist(cx);
                }),
            ))
            .child(Self::toggle_row(
                "启动时检查更新",
                check_updates,
                cx.listener(move |this, _, _, cx| {
                    this.manager.settings_mut().general.check_updates_on_start =
                        !this.manager.settings().general.check_updates_on_start;
                    this.persist(cx);
                }),
            ))
            .child(Self::toggle_row(
                "遥测",
                telemetry,
                cx.listener(move |this, _, _, cx| {
                    this.manager.settings_mut().general.telemetry =
                        !this.manager.settings().general.telemetry;
                    this.persist(cx);
                }),
            ))
    }

    fn section_title(title: &str) -> impl gpui::IntoElement {
        div()
            .text_color(rgb(0xffffff))
            .text_lg()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(title.to_string())
    }

    fn row(label: &str, value: impl gpui::IntoElement) -> impl gpui::IntoElement {
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_color(rgb(0xcccccc))
                    .text_sm()
                    .child(label.to_string()),
            )
            .child(value)
    }

    fn toggle_row(
        label: &str,
        enabled: bool,
        listener: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> impl gpui::IntoElement {
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_color(rgb(0xcccccc))
                    .text_sm()
                    .child(label.to_string()),
            )
            .child({
                let toggle_id: SharedString = SharedString::new(format!("toggle-{}", label));
                div()
                    .id(toggle_id)
                    .w(px(36.0))
                    .h(px(20.0))
                    .rounded_full()
                    .cursor_pointer()
                    .bg(if enabled { rgb(0x007acc) } else { rgb(0x3e3e42) })
                    .flex()
                    .items_center()
                    .px(px(2.0))
                    .justify_end()
                    .on_click(listener)
                    .child(
                        div()
                            .w(px(16.0))
                            .h(px(16.0))
                            .rounded_full()
                            .bg(rgb(0xffffff)),
                    )
            })
    }
}

impl Focusable for SettingsView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EventEmitter<SettingsEvent> for SettingsView {}

impl Render for SettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        div()
            .size_full()
            .flex()
            .flex_row()
            .bg(rgb(0x1e1e1e))
            .track_focus(&self.focus_handle)
            .child(self.render_sidebar(cx))
            .child(
                div()
                    .flex_1()
                    .flex_col()
                    .p(px(20.0))
                    .gap(px(16.0))
                    .child(match self.active_section {
                        SettingsSection::Appearance => {
                            gpui::AnyElement::from(self.render_appearance(cx).into_any_element())
                        }
                        SettingsSection::Terminal => {
                            gpui::AnyElement::from(self.render_terminal(cx).into_any_element())
                        }
                        SettingsSection::Ssh => {
                            gpui::AnyElement::from(self.render_ssh(cx).into_any_element())
                        }
                        SettingsSection::General => {
                            gpui::AnyElement::from(self.render_general(cx).into_any_element())
                        }
                    }),
            )
    }
}