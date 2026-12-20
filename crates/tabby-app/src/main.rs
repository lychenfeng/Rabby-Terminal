use gpui::{
    App, Bounds, Context, Entity, Window, WindowBounds, WindowOptions, div, px, prelude::*,
};
use gpui_platform::application;
use std::path::PathBuf;
use tabby_core::config::{self, AppConfig};
use tabby_settings::SettingsManager;
use workspace::WorkspaceView;

mod home;
mod notifications;
mod portable;
mod settings;
mod tray;
mod updater;
mod url_handler;
mod workspace;

/// The top-level views the app can display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppView {
    Home,
    Workspace,
    Settings,
}

struct TabbyApp {
    #[allow(dead_code)]
    config: AppConfig,
    #[allow(dead_code)]
    config_path: PathBuf,
    active_view: AppView,
    workspace: Entity<WorkspaceView>,
    settings_view: Entity<settings::SettingsView>,
}

impl TabbyApp {
    fn new(cx: &mut Context<Self>) -> Self {
        let config_path = config::get_config_path();
        let config = config::load_config(&config_path).unwrap_or_default();
        let workspace = cx.new(|cx| WorkspaceView::new(cx));

        let settings_manager = SettingsManager::new();
        let settings_view = cx.new(|cx| settings::SettingsView::new(settings_manager, cx));

        Self {
            config,
            config_path,
            active_view: AppView::Workspace,
            workspace,
            settings_view,
        }
    }

    fn set_view(&mut self, view: AppView, cx: &mut Context<Self>) {
        self.active_view = view;
        cx.notify();
    }
}

impl Render for TabbyApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.active_view {
            AppView::Home => gpui::AnyElement::from(
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(12.0))
                    .child(
                        gpui::div()
                            .text_color(gpui::rgb(0xcccccc))
                            .text_lg()
                            .child("Home 首页（开发中）"),
                    )
                    .child(
                        gpui::div()
                            .id("go-workspace")
                            .cursor_pointer()
                            .text_color(gpui::rgb(0x007acc))
                            .child("→ 打开终端工作区")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_view(AppView::Workspace, cx);
                            })),
                    )
                    .into_any_element(),
            ),
            AppView::Workspace => self.workspace.clone().into_any_element(),
            AppView::Settings => self.settings_view.clone().into_any_element(),
        }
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