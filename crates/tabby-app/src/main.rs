use gpui::{
    App, Bounds, Context, Window, WindowBounds, WindowOptions, px, prelude::*,
};
use gpui_platform::application;
use std::path::PathBuf;
use tabby_core::config::{self, AppConfig};
use workspace::WorkspaceView;

mod home;
mod workspace;

struct TabbyApp {
    #[allow(dead_code)]
    config: AppConfig,
    #[allow(dead_code)]
    config_path: PathBuf,
    workspace: gpui::Entity<WorkspaceView>,
}

impl TabbyApp {
    fn new(cx: &mut Context<Self>) -> Self {
        let config_path = config::get_config_path();
        let config = config::load_config(&config_path).unwrap_or_default();
        let workspace = cx.new(|cx| WorkspaceView::new(cx));
        Self {
            config,
            config_path,
            workspace,
        }
    }
}

impl Render for TabbyApp {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.workspace.clone()
    }
}

fn main() {
    tracing_subscriber::fmt::init();

    let app = application();

    app.run(|cx: &mut App| {
        let bounds = Bounds::centered(None, gpui::size(px(900.0), px(600.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |_window, cx| cx.new(|cx| TabbyApp::new(cx)),
        )
        .detach_and_log_err(cx);

        cx.activate(true);
    });
}