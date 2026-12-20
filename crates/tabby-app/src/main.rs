use gpui::{
    App, Bounds, Context, Entity, Subscription, Window, WindowBounds, WindowOptions, px,
    prelude::*,
};
use gpui_platform::application;
use std::path::PathBuf;
use tabby_core::config::{self, AppConfig};
use tabby_core::profile::Profile;
use tabby_settings::SettingsManager;
use workspace::WorkspaceView;

use home::{HomeEvent, HomeView};

mod home;
mod notifications;
mod portable;
mod session;
mod settings;
mod tray;
mod updater;
mod url_handler;
mod workspace;

struct TabbyApp {
    #[allow(dead_code)]
    config: AppConfig,
    config_path: PathBuf,
    home: Entity<HomeView>,
    workspace: Entity<WorkspaceView>,
    #[allow(dead_code)]
    settings_view: Entity<settings::SettingsView>,
    _subscriptions: Vec<Subscription>,
}

impl TabbyApp {
    fn new(cx: &mut Context<Self>) -> Self {
        let config_path = portable::config_path();
        let first_run = !config_path.exists();
        let mut config = config::load_config(&config_path).unwrap_or_default();

        // On first launch, discover hosts from ~/.ssh/config so the Home page
        // immediately shows the user's SSH connections.
        if first_run && config.profiles.is_empty() {
            let imported = default_ssh_profiles();
            if !imported.is_empty() {
                config.profiles = imported;
                if let Err(error) = config::save_config(&config_path, &config) {
                    tracing::warn!("Failed to save imported SSH profiles: {error}");
                }
            }
        }

        let initial_profiles = config.profiles.clone();
        let initial_groups = config.groups.clone();
        let home = cx.new(move |cx| {
            let mut view = HomeView::new(cx);
            for group in initial_groups {
                view.state_mut().add_group(group);
            }
            for profile in initial_profiles {
                view.state_mut().add_profile(profile);
            }
            view
        });

        let settings_path = portable::data_dir().join("settings.yaml");
        let settings_manager = SettingsManager::from_file(settings_path)
            .unwrap_or_else(|error| {
                tracing::warn!("Failed to load settings: {error}");
                SettingsManager::new()
            });
        let settings_view = cx.new(|cx| settings::SettingsView::new(settings_manager, cx));

        let workspace = cx.new({
            let home = home.clone();
            let settings_view = settings_view.clone();
            move |cx| WorkspaceView::new(home, settings_view, cx)
        });

        let home_subscription = cx.subscribe(&home, |this, _home, event: &HomeEvent, cx| {
            match event {
                HomeEvent::Connect(profile) => {
                    this.workspace
                        .update(cx, |workspace, cx| workspace.open_profile(profile, cx));
                }
                HomeEvent::OpenSettings => {
                    this.workspace
                        .update(cx, |workspace, cx| workspace.open_settings(cx));
                }
                HomeEvent::ProfilesChanged => {
                    let (profiles, groups): (Vec<Profile>, Vec<tabby_core::Group>) = {
                        let home = this.home.read(cx);
                        let state = home.state();
                        (
                            state
                                .connections
                                .iter()
                                .map(|item| item.profile.clone())
                                .collect(),
                            state.groups.clone(),
                        )
                    };
                    this.config.profiles = profiles;
                    this.config.groups = groups;
                    if let Err(error) = config::save_config(&this.config_path, &this.config) {
                        tracing::error!("Failed to save config: {error}");
                    }
                }
            }
        });

        Self {
            config,
            config_path,
            home,
            workspace,
            settings_view,
            _subscriptions: vec![home_subscription],
        }
    }
}

fn default_ssh_profiles() -> Vec<Profile> {
    let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
    else {
        return Vec::new();
    };
    let path = PathBuf::from(home).join(".ssh").join("config");
    if !path.exists() {
        return Vec::new();
    }
    match tabby_ssh::parse_openssh_config(&path) {
        Ok(hosts) => tabby_ssh::openssh_hosts_to_profiles(&hosts),
        Err(error) => {
            tracing::warn!("Failed to import ~/.ssh/config: {error}");
            Vec::new()
        }
    }
}

impl Render for TabbyApp {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.workspace.clone().into_any_element()
    }
}

fn main() {
    tracing_subscriber::fmt::init();

    let app = application();

    app.run(|cx: &mut App| {
        let bounds = Bounds::centered(None, gpui::size(px(1000.0), px(680.0)), cx);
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