use gpui::{prelude::*, App, AppContext, Bounds, Context, Window, WindowBounds, WindowOptions, div, px, rgb};
use std::path::PathBuf;
use tabby_core::config::{self, AppConfig};
use tabby_core::profile::Profile;

struct TabbyApp {
    config: AppConfig,
    config_path: PathBuf,
    active_profile_id: Option<usize>,
}

impl TabbyApp {
    fn new() -> Self {
        let config_path = config::get_config_path();
        let config = config::load_config(&config_path).unwrap_or_default();
        Self {
            config,
            config_path,
            active_profile_id: None,
        }
    }

    fn add_local_profile(&mut self, name: &str) {
        let profile = Profile::new_local(name.to_string());
        self.config.add_profile(profile);
        self.save();
    }

    fn save(&self) {
        if let Err(e) = config::save_config(&self.config_path, &self.config) {
            tracing::error!("Failed to save config: {}", e);
        }
    }
}

impl Render for TabbyApp {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(0x1e1e1e))
            // 标题栏
            .child(
                div()
                    .h(px(40.0))
                    .bg(rgb(0x2d2d30))
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(12.0))
                    .border_b_1()
                    .border_color(rgb(0x3e3e42))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_color(rgb(0x007acc))
                                    .text_lg()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .child("⚡ Tabby-Rust")
                            )
                    )
                    .child(
                        div()
                            .text_color(rgb(0x858585))
                            .text_sm()
                            .child(format!("v{}", env!("CARGO_PKG_VERSION")))
                    )
            )
            // 主内容区
            .child(
                div()
                    .flex()
                    .flex_1()
                    .flex_col()
                    .p(px(20.0))
                    .gap(px(16.0))
                    // 欢迎信息
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_color(rgb(0xffffff))
                                    .text_xl()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .child("欢迎使用 Tabby-Rust")
                            )
                            .child(
                                div()
                                    .text_color(rgb(0xcccccc))
                                    .text_base()
                                    .child("高性能终端模拟器和 SSH 客户端")
                            )
                    )
                    // 统计信息卡片
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(12.0))
                            // Profiles 卡片
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .p(px(16.0))
                                    .bg(rgb(0x252526))
                                    .rounded(px(6.0))
                                    .border_1()
                                    .border_color(rgb(0x3e3e42))
                                    .child(
                                        div()
                                            .text_color(rgb(0x858585))
                                            .text_sm()
                                            .child("Profiles")
                                    )
                                    .child(
                                        div()
                                            .text_color(rgb(0x007acc))
                                            .text_2xl()
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .child(format!("{}", self.config.profiles.len()))
                                    )
                            )
                            // 状态卡片
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .p(px(16.0))
                                    .bg(rgb(0x252526))
                                    .rounded(px(6.0))
                                    .border_1()
                                    .border_color(rgb(0x3e3e42))
                                    .child(
                                        div()
                                            .text_color(rgb(0x858585))
                                            .text_sm()
                                            .child("状态")
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .w(px(8.0))
                                                    .h(px(8.0))
                                                    .rounded_full()
                                                    .bg(rgb(0x4ec9b0))
                                            )
                                            .child(
                                                div()
                                                    .text_color(rgb(0x4ec9b0))
                                                    .text_base()
                                                    .child("运行中")
                                            )
                                    )
                            )
                    )
                    // 功能列表
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_color(rgb(0xffffff))
                                    .text_lg()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child("功能特性")
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .text_color(rgb(0xcccccc))
                                    .text_base()
                                    .child("✓ 终端模拟器核心")
                                    .child("✓ 多标签页支持")
                                    .child("✓ 分屏功能")
                                    .child("✓ SSH 客户端")
                                    .child("✓ 配置管理")
                                    .child("✓ 主题和配色")
                            )
                    )
                    // 底部信息
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .items_end()
                            .child(
                                div()
                                    .text_color(rgb(0x858585))
                                    .text_xs()
                                    .child("使用 Rust + GPUI 构建 | MIT 许可证")
                            )
                    )
            )
    }
}

fn main() {
    tracing_subscriber::fmt::init();

    let app = gpui_platform::application();

    app.run(|cx: &mut App| {
        let bounds = Bounds::centered(None, gpui::size(px(800.0), px(600.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |_window, cx| cx.new(|_cx| TabbyApp::new()),
        )
        .detach_and_log_err(cx);

        cx.activate(true);
    });
}