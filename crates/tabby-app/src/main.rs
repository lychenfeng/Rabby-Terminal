use gpui::*;
use std::path::PathBuf;
use tabby_core::config::{self, AppConfig};
use tabby_core::profile::Profile;

struct TabbyApp {
    config: AppConfig,
    config_path: PathBuf,
    active_profile_id: Option<usize>,
}

impl TabbyApp {
    fn new(cx: &mut App) -> Self {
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

impl Entity for TabbyApp {}

impl Render for TabbyApp {
    fn render(&mut self, _cx: &mut crate::TabbyContext) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                div()
                    .h_8()
                    .bg(gpui::rgb(0x1e1e1e))
                    .flex()
                    .items_center()
                    .px_2()
                    .child(
                        div()
                            .text_color(gpui::white())
                            .text_sm()
                            .child("Tabby-Rust")
                    )
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .flex_col()
                    .p_4()
                    .child(
                        div()
                            .text_color(gpui::white())
                            .text_lg()
                            .mb_2()
                            .child(format!("Profiles: {}", self.config.profiles.len()))
                    )
            )
    }
}

fn main() {
    tracing_subscriber::fmt::init();

    let app = Application::new().with_assets(AssetSource:: Bundled(&["../assets"]));

    app.run(|cx| {
        cx.add_window(|window, cx| {
            let tabby = cx.new(|_| TabbyApp::new(cx));
            window.set_root(tabby.clone());
        });
    });
}