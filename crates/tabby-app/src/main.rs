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
            .child(
                div()
                    .h(px(32.0))
                    .bg(rgb(0x252526))
                    .flex()
                    .items_center()
                    .px(px(8.0))
                    .child(
                        div()
                            .text_color(rgb(0xffffff))
                            .text_sm()
                            .child("Tabby-Rust")
                    )
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .flex_col()
                    .p(px(16.0))
                    .child(
                        div()
                            .text_color(rgb(0xffffff))
                            .text_lg()
                            .mb(px(8.0))
                            .child(format!("Profiles: {}", self.config.profiles.len()))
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