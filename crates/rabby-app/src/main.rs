use gpui_kit::application;
use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonVariants},
    dialog::DialogFooter,
    input::{Input, InputContentType, InputState},
    label::Label,
    v_flex, WindowExt,
};
use gpui_kit::{
    prelude::*, px, AnyWindowHandle, App, Bounds, Context, Entity, Focusable, Subscription, Window,
    WindowBounds, WindowOptions,
};
use rabby_core::config::{self, AppConfig};
use rabby_core::i18n;
use rabby_core::profile::{Profile, ProfileOptions};
use rabby_core::t;
use rabby_settings::SettingsManager;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use workspace::WorkspaceView;

use home::{HomeEvent, HomeView, SyncStatusInfo};
use settings::{SettingsEvent, SettingsSyncRequest, SettingsView};
use sync_service::{SyncAction, SyncCredentials};

/// What to open once a connection's saved account has been resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OpenKind {
    Connect,
    Sftp,
}

mod about;
mod account_service;
mod choice;
#[cfg(debug_assertions)]
mod dev_env;
mod dialog_ui;
mod home;
mod icons;
mod mcp_service;
mod notifications;
mod password_ime;
mod portable;
mod process_memory;
mod session;
mod settings;
mod sftp_session;
mod sftp_view;
mod sync_service;
mod theme;
mod tray;
mod updater;
mod url_handler;
mod workspace;

struct TabbyApp {
    #[allow(dead_code)]
    config: AppConfig,
    window_handle: AnyWindowHandle,
    config_path: PathBuf,
    home: Entity<HomeView>,
    workspace: Entity<WorkspaceView>,
    #[allow(dead_code)]
    settings_view: Entity<SettingsView>,
    /// Credentials from the last sync action (used for auto-sync).
    last_sync_credentials: Option<SyncCredentials>,
    /// Whether a background sync task is currently running.
    sync_in_flight: bool,
    /// System tray icon; must be kept alive while the app runs.
    #[allow(dead_code)]
    tray: Option<tray::TrayManager>,
    /// Embedded MCP server controller (off unless enabled in settings).
    mcp: mcp_service::McpController,
    /// Backend passed to the MCP server; created once and reused across restarts.
    mcp_backend: std::sync::Arc<mcp_service::UiBackend>,
    _subscriptions: Vec<Subscription>,
}

impl TabbyApp {
    fn new(window: &mut Window, startup_url: Option<String>, cx: &mut Context<Self>) -> Self {
        let window_handle = window.window_handle();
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

        let settings_path = portable::data_dir().join("settings.yaml");
        let settings_manager = SettingsManager::from_file(settings_path).unwrap_or_else(|error| {
            tracing::warn!("Failed to load settings: {error}");
            SettingsManager::new()
        });
        // Apply the saved language before constructing views so their
        // placeholders are localized from the first frame.
        i18n::set_language(&settings_manager.settings().general.language);
        theme::apply(cx, &settings_manager.settings().appearance.theme);

        let initial_profiles = config.profiles.clone();
        let initial_groups = config.groups.clone();
        let home = cx.new(|cx| {
            let mut view = HomeView::new(window, cx);
            for group in initial_groups.clone() {
                view.state_mut().add_group(group);
            }
            for profile in initial_profiles.clone() {
                view.state_mut().add_profile(profile);
            }
            view
        });
        let settings_view = cx.new(|cx| SettingsView::new(window, settings_manager, cx));
        home.update(cx, |home, _| {
            home.set_settings_view(settings_view.downgrade());
        });

        let initial_sync_enabled = settings_view.read(cx).settings().sync.enabled;
        home.update(cx, |home, cx| {
            let status = if initial_sync_enabled {
                SyncStatusInfo {
                    enabled: true,
                    last_sync: None,
                    message: t!("app.sync.enabled_waiting").to_string(),
                    is_error: false,
                }
            } else {
                SyncStatusInfo {
                    enabled: false,
                    last_sync: None,
                    message: t!("app.sync.configure_hint").to_string(),
                    is_error: false,
                }
            };
            home.set_sync_status(status, cx);
        });

        let workspace = cx.new({
            let home = home.clone();
            let settings_view = settings_view.clone();
            move |cx| WorkspaceView::new(home, settings_view, cx)
        });
        home.update(cx, |home, cx| home.focus(window, cx));

        let home_subscription =
            cx.subscribe(&home, |this, _home, event: &HomeEvent, cx| match event {
                HomeEvent::Connect(profile) => {
                    this.connect_with_account(profile, cx);
                }
                HomeEvent::OpenSftp(profile) => {
                    this.sftp_with_account(profile, cx);
                }
                HomeEvent::OpenSettings => {
                    this.workspace
                        .update(cx, |workspace, cx| workspace.open_settings(cx));
                }
                HomeEvent::OpenMcpSettings => {
                    this.settings_view.update(cx, |view, cx| {
                        view.set_section(settings::SettingsSection::Mcp, cx);
                    });
                    this.workspace
                        .update(cx, |workspace, cx| workspace.open_settings(cx));
                }
                HomeEvent::ToggleMcp => {
                    let enabled = !this.home.read(cx).mcp_enabled();
                    this.settings_view
                        .update(cx, |view, cx| view.set_mcp_enabled(enabled, cx));
                }
                HomeEvent::ProfilesChanged => {
                    let (profiles, groups): (Vec<Profile>, Vec<rabby_core::Group>) = {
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
                    let removed_profiles: Vec<uuid::Uuid> = this
                        .config
                        .profiles
                        .iter()
                        .map(|profile| profile.id)
                        .filter(|id| !profiles.iter().any(|profile| profile.id == *id))
                        .collect();
                    for id in removed_profiles {
                        this.config
                            .record_tombstone(rabby_core::TombstoneKind::Profile, id);
                    }
                    let removed_groups: Vec<uuid::Uuid> = this
                        .config
                        .groups
                        .iter()
                        .map(|group| group.id)
                        .filter(|id| !groups.iter().any(|group| group.id == *id))
                        .collect();
                    for id in removed_groups {
                        this.config
                            .record_tombstone(rabby_core::TombstoneKind::Group, id);
                    }
                    for profile in &profiles {
                        this.config
                            .clear_tombstone(rabby_core::TombstoneKind::Profile, profile.id);
                    }
                    for group in &groups {
                        this.config
                            .clear_tombstone(rabby_core::TombstoneKind::Group, group.id);
                    }
                    this.config.profiles = profiles;
                    this.config.groups = groups;
                    if let Err(error) = config::save_config(&this.config_path, &this.config) {
                        tracing::error!("Failed to save config: {error}");
                    }
                    this.maybe_auto_sync(cx);
                }
            });

        let settings_subscription = cx.subscribe(
            &settings_view,
            |this, _settings, event: &SettingsEvent, cx| match event {
                SettingsEvent::Sync(request) => {
                    this.handle_sync_request((**request).clone(), cx);
                }
                SettingsEvent::AccountsChanged => this.handle_accounts_changed(cx),
                SettingsEvent::MasterPasswordChanged {
                    old_password,
                    new_password,
                } => {
                    this.handle_master_password_changed(
                        old_password.clone(),
                        new_password.clone(),
                        cx,
                    );
                }
                SettingsEvent::McpTokenChanged(token) => {
                    this.mcp.set_token(token.clone());
                    this.apply_mcp_settings(cx);
                }
                SettingsEvent::Changed => {
                    this.apply_settings_change(cx);
                    this.maybe_auto_sync(cx);
                }
                SettingsEvent::Synced => {
                    this.apply_settings_change(cx);
                }
                SettingsEvent::Close => {}
            },
        );

        // Install the system tray icon and forward menu actions to the UI thread.
        let (tray_tx, mut tray_rx) = tokio::sync::mpsc::unbounded_channel::<tray::TrayAction>();
        let tray = match tray::TrayManager::install() {
            Ok(manager) => {
                tray::TrayManager::spawn_event_listener(move |action| {
                    let _ = tray_tx.send(action);
                });
                Some(manager)
            }
            Err(error) => {
                tracing::warn!("System tray unavailable: {error}");
                None
            }
        };
        if let Some(ref _manager) = tray {
            cx.spawn(async move |this, cx| {
                while let Some(action) = tray_rx.recv().await {
                    let _ = this.update(cx, |this, cx| match action {
                        tray::TrayAction::NewTab => {
                            this.workspace
                                .update(cx, |workspace, cx| workspace.new_tab(cx));
                        }
                        tray::TrayAction::Settings => {
                            this.workspace
                                .update(cx, |workspace, cx| workspace.open_settings(cx));
                        }
                        tray::TrayAction::Quit => cx.quit(),
                        tray::TrayAction::NewWindow => {
                            tracing::info!("New window requested from tray");
                        }
                    });
                }
            })
            .detach();
        }

        // Bridge MCP UI requests from the MCP server thread to the GPUI
        // foreground task. The channel lives for the whole app lifetime.
        let (mcp_ui_tx, mut mcp_ui_rx) =
            tokio::sync::mpsc::unbounded_channel::<mcp_service::McpUiRequest>();
        let mcp_backend = std::sync::Arc::new(mcp_service::UiBackend::new(mcp_ui_tx));
        cx.spawn(async move |this, cx| {
            while let Some(request) = mcp_ui_rx.recv().await {
                if this
                    .update(cx, |this, cx| {
                        this.handle_mcp_ui_request(request, cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        // Check for updates on startup when enabled.
        if settings_view
            .read(cx)
            .settings()
            .general
            .check_updates_on_start
        {
            std::thread::Builder::new()
                .name("tabby-updater".into())
                .spawn(|| {
                    let updater = updater::Updater::new();
                    match updater.check() {
                        updater::UpdateCheck::UpdateAvailable { latest } => {
                            let body = t!("app.update.available", latest = latest);
                            tracing::info!("{body}");
                            let _ =
                                notifications::Notifier::notify_info(t!("app.update.title"), &body);
                        }
                        updater::UpdateCheck::UpToDate => {
                            tracing::info!("Already running the latest version");
                        }
                        updater::UpdateCheck::Error(error) => {
                            tracing::warn!("Update check failed: {error}");
                        }
                    }
                })
                .ok();
        }

        let mut app = Self {
            config,
            window_handle,
            config_path,
            home,
            workspace,
            settings_view,
            last_sync_credentials: None,
            sync_in_flight: false,
            tray,
            mcp: mcp_service::McpController::new(),
            mcp_backend,
            _subscriptions: vec![home_subscription, settings_subscription],
        };
        if app.settings_view.read(cx).is_accounts_unlocked() {
            app.handle_accounts_changed(cx);
        }
        app.apply_mcp_settings(cx);
        if let Some(url) = startup_url {
            app.open_url(&url, cx);
        }
        app
    }

    /// Open a connection or view from a `rabby-terminal://` URL (FR-PL06).
    pub fn open_url(&mut self, url: &str, cx: &mut Context<Self>) {
        use url_handler::RabbyUrl;
        match url_handler::parse_rabby_url(url) {
            Ok(RabbyUrl::Ssh { user, host, port })
            | Ok(RabbyUrl::SshQuery { user, host, port }) => {
                let mut profile = Profile::new_ssh(host.clone(), host);
                if let ProfileOptions::Ssh(ref mut ssh) = profile.options {
                    ssh.user = user;
                    ssh.port = port;
                }
                self.workspace
                    .update(cx, |workspace, cx| workspace.open_profile(&profile, cx));
            }
            Ok(RabbyUrl::Local) => {
                self.workspace
                    .update(cx, |workspace, cx| workspace.new_tab(cx));
            }
            Ok(RabbyUrl::Serial { port, baud }) => {
                let mut profile = Profile::new_serial(port.clone(), port);
                if let ProfileOptions::Serial(ref mut serial) = profile.options {
                    if let Some(baud) = baud {
                        serial.baud_rate = baud;
                    }
                }
                self.workspace
                    .update(cx, |workspace, cx| workspace.open_profile(&profile, cx));
            }
            Ok(RabbyUrl::Telnet { host, port }) => {
                let mut profile = Profile::new_telnet(host.clone(), host);
                if let ProfileOptions::Telnet(ref mut telnet) = profile.options {
                    telnet.port = port;
                }
                self.workspace
                    .update(cx, |workspace, cx| workspace.open_profile(&profile, cx));
            }
            Ok(RabbyUrl::Settings) => {
                self.workspace
                    .update(cx, |workspace, cx| workspace.open_settings(cx));
            }
            Ok(RabbyUrl::Home) | Ok(RabbyUrl::Unknown(_)) => {}
            Err(error) => tracing::warn!("Invalid rabby-terminal URL: {error:#}"),
        }
    }

    /// Start, restart or stop the embedded MCP server to match the current
    /// settings and report the resulting status in the MCP settings section.
    fn apply_mcp_settings(&mut self, cx: &mut Context<Self>) {
        let settings = self.settings_view.read(cx).settings().mcp.clone();
        let enabled = settings.enabled;
        let status = self.mcp.apply(settings, self.mcp_backend.clone());
        if let mcp_service::McpServerStatus::Error { message } = &status {
            tracing::warn!("MCP server failed to start: {message}");
        }
        self.settings_view
            .update(cx, |view, cx| view.set_mcp_status(status, cx));
        self.home
            .update(cx, |home, cx| home.set_mcp_enabled(enabled, cx));
    }

    /// Execute one MCP backend request on the GPUI foreground task.
    fn handle_mcp_ui_request(
        &mut self,
        request: mcp_service::McpUiRequest,
        cx: &mut Context<Self>,
    ) {
        use mcp_service::McpUiRequest;
        match request {
            McpUiRequest::ListTabs(reply) => {
                let tabs = self.workspace.read(cx).mcp_tabs(cx);
                let _ = reply.send(Ok(tabs));
            }
            McpUiRequest::GetScreen {
                tab_id,
                max_lines,
                include_scrollback,
                reply,
            } => {
                let result = self
                    .workspace
                    .read(cx)
                    .mcp_screen_text(tab_id.as_deref(), max_lines, include_scrollback, cx)
                    .map_err(|error| error.to_string());
                let _ = reply.send(result);
            }
            McpUiRequest::OpenLocalTab(reply) => {
                let id = self
                    .workspace
                    .update(cx, |workspace, cx| workspace.new_tab(cx));
                let info = self
                    .workspace
                    .read(cx)
                    .mcp_tab_info(id, cx)
                    .ok_or_else(|| "tab was opened but could not be described".to_string());
                let _ = reply.send(info);
            }
            McpUiRequest::OpenProfile(id_or_name, reply) => {
                let result = self.open_profile_for_mcp(&id_or_name, cx);
                let _ = reply.send(result);
            }
            McpUiRequest::SelectTab(tab_id, reply) => {
                let result = self
                    .workspace
                    .update(cx, |workspace, cx| workspace.switch_tab_by_str(&tab_id, cx))
                    .map_err(|error| error.to_string());
                let _ = reply.send(result);
            }
            McpUiRequest::CloseTab(tab_id, reply) => {
                let result = self
                    .workspace
                    .update(cx, |workspace, cx| workspace.close_tab_by_str(&tab_id, cx))
                    .map_err(|error| error.to_string());
                let _ = reply.send(result);
            }
            McpUiRequest::ListProfiles(reply) => {
                let profiles = self.home.read(cx).state().connections.clone();
                let groups = self.home.read(cx).state().groups.clone();
                let infos = profiles
                    .iter()
                    .map(|item| {
                        let group_name = item
                            .profile
                            .group_id
                            .and_then(|group_id| groups.iter().find(|g| g.id == group_id))
                            .map(|group| group.name.clone());
                        mcp_service::profile_info(&item.profile, group_name)
                    })
                    .collect();
                let _ = reply.send(Ok(infos));
            }
            McpUiRequest::SshLaunch(tab_id, reply) => {
                let launch = uuid::Uuid::parse_str(tab_id.trim())
                    .ok()
                    .and_then(|id| self.workspace.read(cx).mcp_ssh_launch(id));
                let _ = reply.send(launch);
            }
        }
    }

    /// Resolve a profile's saved account and open it as a terminal tab.
    fn connect_with_account(&mut self, profile: &Profile, cx: &mut Context<Self>) {
        self.resolve_or_prompt(profile, OpenKind::Connect, cx);
    }

    /// Resolve a profile's saved account and open it as an SFTP tab.
    fn sftp_with_account(&mut self, profile: &Profile, cx: &mut Context<Self>) {
        self.resolve_or_prompt(profile, OpenKind::Sftp, cx);
    }

    /// Resolve a profile against the account vault, opening the resulting
    /// connection once the credentials are available. When the account vault
    /// is locked but a master password was already remembered in this run, it
    /// unlocks silently; otherwise it asks the user for the password first.
    /// Profiles that do not reference a saved account never need the vault.
    fn resolve_or_prompt(&mut self, profile: &Profile, kind: OpenKind, cx: &mut Context<Self>) {
        let uses_saved_account = matches!(
            &profile.options,
            ProfileOptions::Ssh(ssh) if ssh.account_id.is_some()
        );
        if !uses_saved_account || !self.settings_view.read(cx).needs_master_password() {
            self.open_resolved_profile(profile, kind, cx);
            return;
        }
        let remembered = self
            .settings_view
            .read(cx)
            .remembered_master_password()
            .to_string();
        if !remembered.is_empty() {
            let unlocked = self
                .settings_view
                .update(cx, |view, cx| view.unlock_and_remember(&remembered, cx))
                .is_ok();
            if unlocked {
                self.open_resolved_profile(profile, kind, cx);
                return;
            }
        }
        self.prompt_master_password(profile, kind, cx);
    }

    /// Open the profile after its saved account has been resolved.
    fn open_resolved_profile(&mut self, profile: &Profile, kind: OpenKind, cx: &mut Context<Self>) {
        match self.settings_view.read(cx).resolve_profile_account(profile) {
            Ok(resolved) => match kind {
                OpenKind::Connect => {
                    self.workspace
                        .update(cx, |workspace, cx| workspace.open_profile(&resolved, cx));
                }
                OpenKind::Sftp => {
                    self.workspace.update(cx, |workspace, cx| {
                        workspace.open_sftp_profile(&resolved, cx);
                    });
                }
            },
            Err(error) => {
                let message = t!(
                    "app.error.saved_account_unavailable",
                    error = format!("{error:#}")
                );
                tracing::warn!("{message}");
                self.home
                    .update(cx, |home, cx| home.set_status_message(message, cx));
            }
        }
    }

    /// Ask for the master password, then unlock and continue the connection.
    fn prompt_master_password(
        &mut self,
        profile: &Profile,
        kind: OpenKind,
        cx: &mut Context<Self>,
    ) {
        let initial_focus = Cell::new(true);
        let error: Rc<RefCell<Option<String>>> = Default::default();
        let app = cx.entity();
        let profile = profile.clone();

        let entity_id = cx.entity_id();
        cx.with_window(entity_id, |window, cx| {
            // A dedicated input for this prompt: reusing the settings page's
            // input would let its Enter subscription unlock and clear the field
            // before this dialog's confirm handler reads the password.
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(t!("settings.accounts.placeholder.master_password"))
                    .masked(true)
            });
            let ime_binding = password_ime::PasswordImeBinding::bind(&input, window, cx);
            let app = app.clone();
            let profile = profile.clone();
            let error = error.clone();
            window.open_dialog(cx, move |dialog, window, cx| {
                let _ime_binding = &ime_binding;
                if initial_focus.replace(false) {
                    let handle = input.focus_handle(cx);
                    handle.focus(window, cx);
                }
                let submit = app.clone();
                let submit_input = input.clone();
                let profile_for_click = profile.clone();
                let ok_submit = app.clone();
                let ok_input = input.clone();
                let ok_profile = profile.clone();
                let error_for_click = error.clone();
                let error_for_ok = error.clone();
                let message = error.borrow().clone();
                dialog
                    .title(t!("settings.accounts.title_locked"))
                    .w(px(340.0))
                    .child(
                        v_flex()
                            .gap_3()
                            .child(Label::new(t!("settings.accounts.hint_locked")))
                            .child(
                                Input::new(&input)
                                    .mask_toggle()
                                    .content_type(InputContentType::Password),
                            )
                            .when_some(message, |el, error| {
                                el.child(Alert::error("master-password-error", error))
                            }),
                    )
                    .footer(
                        DialogFooter::new()
                            .child(dialog_ui::close_button(
                                t!("home.common.cancel"),
                                dialog_ui::button_width(&[
                                    t!("home.common.cancel"),
                                    t!("settings.accounts.unlock_button"),
                                ]),
                            ))
                            .child(
                                Button::new("master-password-unlock")
                                    .w(dialog_ui::button_width(&[
                                        t!("home.common.cancel"),
                                        t!("settings.accounts.unlock_button"),
                                    ]))
                                    .label(t!("settings.accounts.unlock_button"))
                                    .primary()
                                    .on_click(move |_, window, cx| {
                                        let outcome = submit_master_password(
                                            &submit,
                                            &submit_input,
                                            kind,
                                            profile_for_click.clone(),
                                            cx,
                                        );
                                        if outcome.is_ok() {
                                            window.close_dialog(cx);
                                        } else {
                                            *error_for_click.borrow_mut() = outcome.err();
                                            window.refresh();
                                        }
                                    }),
                            ),
                    )
                    .on_ok(move |_, window, cx| {
                        let outcome = submit_master_password(
                            &ok_submit,
                            &ok_input,
                            kind,
                            ok_profile.clone(),
                            cx,
                        );
                        if let Err(message) = outcome {
                            *error_for_ok.borrow_mut() = Some(message);
                            window.refresh();
                            return false;
                        }
                        true
                    })
            });
        });
    }

    /// Unlock the vault with the entered master password and continue the
    /// connection that triggered the prompt. Returns the error to show in the
    /// dialog when unlocking fails, so the prompt stays open for a retry.
    fn finish_master_password(
        &mut self,
        password: String,
        kind: OpenKind,
        profile: Profile,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if password.is_empty() {
            return Err(t!("settings.error.master_password_required").to_string());
        }
        if let Err(error) = self
            .settings_view
            .update(cx, |view, cx| view.unlock_and_remember(&password, cx))
        {
            return Err(format!("{error:#}"));
        }
        self.open_resolved_profile(&profile, kind, cx);
        Ok(())
    }

    fn open_profile_for_mcp(
        &mut self,
        id_or_name: &str,
        cx: &mut Context<Self>,
    ) -> Result<rabby_mcp::TabInfo, String> {
        let profiles: Vec<Profile> = self
            .home
            .read(cx)
            .state()
            .connections
            .iter()
            .map(|item| item.profile.clone())
            .collect();
        let profile = mcp_service::find_profile(&profiles, id_or_name)
            .ok_or_else(|| format!("profile `{id_or_name}` not found"))?;
        let resolved = self
            .settings_view
            .read(cx)
            .resolve_profile_account(&profile)
            .map_err(|error| format!("{error:#}"))?;
        let id = self
            .workspace
            .update(cx, |workspace, cx| workspace.open_profile(&resolved, cx));
        self.workspace
            .read(cx)
            .mcp_tab_info(id, cx)
            .ok_or_else(|| "profile was opened but the tab could not be described".to_string())
    }

    fn handle_master_password_changed(
        &mut self,
        old_password: String,
        new_password: String,
        cx: &mut Context<Self>,
    ) {
        let previous_sync_password = self
            .last_sync_credentials
            .as_ref()
            .map(|credentials| credentials.master_password.clone())
            .filter(|password| !password.is_empty());
        if let Some(credentials) = self.last_sync_credentials.as_mut() {
            credentials.master_password = new_password.clone();
        }

        let sync_settings = self.settings_view.read(cx).settings().sync.clone();
        if !sync_settings.enabled {
            return;
        }
        if self.sync_in_flight {
            tracing::warn!("Skipping remote master password rekey: sync already in flight");
            self.settings_view.update(cx, |view, cx| {
                view.set_sync_result(t!("app.error.sync_busy_rekey_skipped"), true, cx);
            });
            return;
        }

        let mut credentials = match self.last_sync_credentials.clone() {
            Some(credentials) => credentials,
            None => match sync_service::load_stored_credentials() {
                Ok(credentials) => credentials,
                Err(error) => {
                    tracing::warn!("Failed to load sync credentials for rekey: {error:#}");
                    return;
                }
            },
        };
        let remote_old_password = previous_sync_password.unwrap_or(old_password);
        credentials.master_password = new_password;
        credentials.previous_master_password = remote_old_password;
        if sync_service::build_backend_config(&sync_settings, &credentials).is_err() {
            self.last_sync_credentials = Some(credentials);
            return;
        }
        self.last_sync_credentials = Some(credentials.clone());
        let payload = self.build_sync_payload(cx);
        self.spawn_sync(SyncAction::Rekey, sync_settings, credentials, payload, cx);
    }

    fn handle_sync_request(&mut self, request: SettingsSyncRequest, cx: &mut Context<Self>) {
        if self.sync_in_flight {
            self.settings_view.update(cx, |view, cx| {
                view.set_sync_result(t!("app.sync.busy"), true, cx);
            });
            return;
        }
        self.last_sync_credentials = Some(request.credentials.clone());
        let payload = if request.action == SyncAction::TestConnection {
            sync_service::payload_from_state(self.home.read(cx).state())
        } else if request.action == SyncAction::ResetLocal {
            rabby_sync::SyncPayload::new()
        } else {
            let master_password = request.credentials.master_password.clone();
            if let Err(error) = self.settings_view.update(cx, |view, cx| {
                view.ensure_accounts_unlocked(&master_password, cx)
            }) {
                let message = format!("{error:#}");
                let enabled = self.settings_view.read(cx).settings().sync.enabled;
                self.settings_view.update(cx, |view, cx| {
                    view.set_sync_result(&message, true, cx);
                });
                self.home.update(cx, |home, cx| {
                    home.set_sync_status(
                        SyncStatusInfo {
                            enabled,
                            last_sync: None,
                            message,
                            is_error: true,
                        },
                        cx,
                    );
                });
                return;
            }
            let accounts = self.settings_view.read(cx).account_sync_data().0;
            self.home
                .update(cx, |home, cx| home.set_accounts(accounts, cx));
            self.build_sync_payload(cx)
        };
        self.spawn_sync(
            request.action,
            request.settings,
            request.credentials,
            payload,
            cx,
        );
    }

    fn maybe_auto_sync(&mut self, cx: &mut Context<Self>) {
        let sync_settings = self.settings_view.read(cx).settings().sync.clone();
        if !sync_settings.enabled || !sync_settings.auto_sync || self.sync_in_flight {
            return;
        }
        let Some(credentials) = self.last_sync_credentials.clone() else {
            return;
        };
        if credentials.master_password.is_empty() {
            return;
        }
        if let Err(error) = self.settings_view.update(cx, |view, cx| {
            view.ensure_accounts_unlocked(&credentials.master_password, cx)
        }) {
            tracing::warn!("Auto sync skipped: {error:#}");
            return;
        }
        let accounts = self.settings_view.read(cx).account_sync_data().0;
        self.home
            .update(cx, |home, cx| home.set_accounts(accounts, cx));
        let payload = self.build_sync_payload(cx);
        self.spawn_sync(SyncAction::SyncNow, sync_settings, credentials, payload, cx);
    }

    fn apply_settings_change(&mut self, cx: &mut Context<Self>) {
        let theme_name = self
            .settings_view
            .read(cx)
            .settings()
            .appearance
            .theme
            .clone();
        let language = self
            .settings_view
            .read(cx)
            .settings()
            .general
            .language
            .clone();
        i18n::set_language(&language);
        theme::apply(cx, &theme_name);
        let home = self.home.clone();
        let settings_view = self.settings_view.clone();
        let entity_id = cx.entity_id();
        cx.with_window(entity_id, |window, cx| {
            home.update(cx, |home, cx| home.refresh_placeholders(window, cx));
            settings_view.update(cx, |view, cx| view.refresh_placeholders(window, cx));
        });
        self.workspace.update(cx, |workspace, cx| {
            workspace.apply_settings(cx);
        });
        self.apply_mcp_settings(cx);
        cx.refresh_windows();
    }

    fn build_sync_payload(&self, cx: &mut Context<Self>) -> rabby_sync::SyncPayload {
        let (accounts, secrets) = self.settings_view.read(cx).account_sync_data();
        let settings = self.settings_view.read(cx).settings().clone();
        let mut tombstones = self.config.tombstones.clone();
        tombstones.extend(self.settings_view.read(cx).account_sync_tombstones());
        sync_service::build_payload(
            self.home.read(cx).state(),
            &accounts,
            secrets,
            settings,
            tombstones,
        )
    }

    fn handle_accounts_changed(&mut self, cx: &mut Context<Self>) {
        if !self.settings_view.read(cx).is_accounts_unlocked() {
            self.home.update(cx, |home, cx| {
                home.set_accounts(Vec::new(), cx);
            });
            return;
        }
        let accounts = self.settings_view.read(cx).account_sync_data().0;
        let mut config_changed = false;
        for profile in &mut self.config.profiles {
            if let ProfileOptions::Ssh(ssh) = &mut profile.options {
                if let Some(account_id) = ssh.account_id {
                    match accounts.iter().find(|account| account.id == account_id) {
                        Some(account) => {
                            if ssh.user.as_deref() != Some(account.username.as_str()) {
                                ssh.user = Some(account.username.clone());
                                config_changed = true;
                            }
                        }
                        None => {
                            ssh.account_id = None;
                            config_changed = true;
                        }
                    }
                }
            }
        }
        if config_changed {
            if let Err(error) = config::save_config(&self.config_path, &self.config) {
                tracing::error!("Failed to save config after account change: {error}");
            }
        }
        self.home.update(cx, |home, cx| {
            home.set_accounts(accounts.clone(), cx);
            let state = home.state_mut();
            for item in &mut state.connections {
                if let ProfileOptions::Ssh(ssh) = &mut item.profile.options {
                    if let Some(account_id) = ssh.account_id {
                        match accounts.iter().find(|account| account.id == account_id) {
                            Some(account) => ssh.user = Some(account.username.clone()),
                            None => ssh.account_id = None,
                        }
                    }
                }
            }
            cx.notify();
        });
        self.maybe_auto_sync(cx);
    }

    fn spawn_sync(
        &mut self,
        action: SyncAction,
        settings: rabby_settings::SyncSettings,
        credentials: SyncCredentials,
        payload: rabby_sync::SyncPayload,
        cx: &mut Context<Self>,
    ) {
        self.sync_in_flight = true;
        let master_password = credentials.master_password.clone();
        let is_reset = action == SyncAction::ResetLocal;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let thread_result =
            std::thread::Builder::new()
                .name("rabby-sync".into())
                .spawn(move || {
                    let result = match tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                    {
                        Ok(runtime) => runtime.block_on(async move {
                            sync_service::execute_action(action, &settings, &credentials, payload)
                                .await
                        }),
                        Err(error) => (
                            Err(anyhow::anyhow!(t!(
                                "app.error.sync_runtime_start",
                                error = error
                            ))),
                            rabby_sync::SyncPayload::new(),
                        ),
                    };
                    let _ = tx.send(result);
                });

        if let Err(error) = thread_result {
            self.sync_in_flight = false;
            let message = t!("app.error.sync_thread_start", error = error);
            self.settings_view.update(cx, |view, cx| {
                view.set_sync_result(&message, true, cx);
            });
            self.home.update(cx, |home, cx| {
                home.set_sync_status(
                    SyncStatusInfo {
                        enabled: false,
                        last_sync: None,
                        message,
                        is_error: true,
                    },
                    cx,
                );
            });
            return;
        }

        let settings_weak = self.settings_view.downgrade();
        let home_weak = self.home.downgrade();
        cx.spawn(async move |this, cx| {
            let Some((result, payload)) = rx.recv().await else {
                let _ = this.update(cx, |this, cx| {
                    this.sync_in_flight = false;
                    cx.notify();
                });
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let (mut message, mut is_error) = match &result {
                    Ok(outcome) => (outcome.message.clone(), false),
                    Err(error) => (format!("{error:#}"), true),
                };
                let mut state_changed = matches!(&result, Ok(outcome) if outcome.state_changed);
                let mut settings_changed =
                    matches!(&result, Ok(outcome) if outcome.settings_changed);

                if is_reset && !is_error {
                    let reset_result =
                        settings_weak.update(cx, |view, cx| view.reset_local_account_data(cx));
                    match reset_result {
                        Ok(Ok(())) => {
                            this.config.profiles.clear();
                            this.config.groups.clear();
                            this.config.tombstones.clear();
                            if let Err(error) = config::save_config(&this.config_path, &this.config)
                            {
                                tracing::error!(
                                    "Failed to save config after local data reset: {error}"
                                );
                            }
                            let _ = home_weak.update(cx, |home, cx| home.clear_synced_data(cx));
                        }
                        Ok(Err(error)) => {
                            message = format!("{error:#}");
                            is_error = true;
                            state_changed = false;
                            settings_changed = false;
                        }
                        Err(_) => {
                            state_changed = false;
                            settings_changed = false;
                        }
                    }
                }

                let _ = settings_weak.update(cx, |view, cx| {
                    view.set_sync_result(&message, is_error, cx);
                });

                if state_changed {
                    let mut profiles = payload.profiles.clone();
                    let groups = payload.groups.clone();
                    let accounts = payload.accounts.clone();
                    for profile in &mut profiles {
                        if let ProfileOptions::Ssh(ssh) = &mut profile.options {
                            if let Some(account_id) = ssh.account_id {
                                match accounts.iter().find(|account| account.id == account_id) {
                                    Some(account) => ssh.user = Some(account.username.clone()),
                                    None => ssh.account_id = None,
                                }
                            }
                        }
                    }
                    let accounts_applied = match settings_weak.update(cx, |view, cx| {
                        view.apply_synced_accounts(
                            accounts.clone(),
                            &payload.secrets,
                            &payload.tombstones,
                            &master_password,
                            cx,
                        )
                    }) {
                        Ok(Ok(())) => true,
                        Ok(Err(error)) => {
                            message.push_str(&t!(
                                "app.error.vault_update_after_sync",
                                error = format!("{error:#}")
                            ));
                            false
                        }
                        Err(_) => false,
                    };
                    let accounts_for_home = accounts.clone();
                    let _ = home_weak.update(cx, |home, cx| {
                        if accounts_applied {
                            home.set_accounts(accounts_for_home, cx);
                        }
                        let state = home.state_mut();
                        state.connections = profiles
                            .iter()
                            .cloned()
                            .map(home::ConnectionItem::new)
                            .collect();
                        state.groups = groups.clone();
                        cx.notify();
                    });
                    this.config.profiles = profiles;
                    this.config.groups = groups;
                    this.config.tombstones = payload.tombstones.clone();
                    if let Err(error) = config::save_config(&this.config_path, &this.config) {
                        tracing::error!("Failed to save config after sync: {error}");
                    }
                }

                if settings_changed {
                    if let Some(settings) = payload.settings.clone() {
                        let window_handle = this.window_handle;
                        let applied = cx.update_window(window_handle, |_, window, cx| {
                            settings_weak
                                .update(cx, |view, cx| {
                                    view.apply_synced_settings(settings, window, cx);
                                })
                                .is_ok()
                        });
                        if let Err(error) = applied {
                            tracing::warn!("Failed to apply synced settings: {error:#}");
                        }
                    }
                }

                if is_reset && !is_error {
                    let window_handle = this.window_handle;
                    let password = master_password.clone();
                    let applied = cx.update_window(window_handle, |_, window, cx| {
                        settings_weak
                            .update(cx, |view, cx| {
                                view.set_master_password(&password, window, cx);
                            })
                            .is_ok()
                    });
                    if let Err(error) = applied {
                        tracing::warn!("Failed to refresh sync master password: {error:#}");
                    }
                }

                let enabled = this.settings_view.read(cx).settings().sync.enabled;
                let status = SyncStatusInfo {
                    enabled,
                    last_sync: if is_error {
                        None
                    } else {
                        Some(t!("app.time.just_now").to_string())
                    },
                    message: message.clone(),
                    is_error,
                };
                let _ = home_weak.update(cx, |home, cx| {
                    home.set_sync_status(status, cx);
                });
                this.sync_in_flight = false;
                cx.notify();
            });
        })
        .detach();
    }
}

/// Read the entered master password and hand it to [`TabbyApp::finish_master_password`].
/// Shared by the dialog's confirm button and its Enter-key handler.
fn submit_master_password(
    app: &Entity<TabbyApp>,
    input: &Entity<InputState>,
    kind: OpenKind,
    profile: Profile,
    cx: &mut App,
) -> Result<(), String> {
    let password = input.read(cx).value().to_string();
    app.update(cx, |this, cx| {
        this.finish_master_password(password, kind, profile, cx)
    })
}

fn default_ssh_profiles() -> Vec<Profile> {
    let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) else {
        return Vec::new();
    };
    let path = PathBuf::from(home).join(".ssh").join("config");
    if !path.exists() {
        return Vec::new();
    }
    match rabby_ssh::parse_openssh_config(&path) {
        Ok(hosts) => rabby_ssh::openssh_hosts_to_profiles(&hosts),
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
    #[cfg(debug_assertions)]
    dev_env::load();

    let app = application().with_assets(gpui_kit::assets::AllAssets);

    let startup_url = std::env::args()
        .skip(1)
        .find(|arg| arg.starts_with(&format!("{}://", url_handler::SCHEME)));

    app.run(move |cx: &mut App| {
        gpui_kit::init(cx);
        rabby_terminal::install_key_bindings(cx);

        let startup_for_window = startup_url.clone();
        let bounds = Bounds::centered(None, gpui_kit::size(px(1000.0), px(680.0)), cx);
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            cx,
            move |window, cx| {
                let startup_url = startup_for_window.clone();
                cx.new(|cx| TabbyApp::new(window, startup_url, cx))
            },
        )
        .detach_and_log_err(cx);

        cx.activate(true);
    });
}
