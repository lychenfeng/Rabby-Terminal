use gpui_kit::{
    div, px, AnyElement, App, Bounds, Context, EntityInputHandler, EventEmitter, FocusHandle,
    Focusable, InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Pixels, Render,
    SharedString, StatefulInteractiveElement, Styled, UTF16Selection, Window,
};
use std::ops::Range;
use tabby_core::i18n;
use tabby_core::profile::{Profile, ProfileOptions};
use tabby_core::t;
use tabby_core::{Account, AccountAuthType};
use tabby_settings::{AppSettings, SettingsManager};

use crate::account_service::{self, AccountVault};
use crate::sync_service::{self, SyncAction, SyncCredentials};

/// A sync request emitted by the settings view for the app to execute.
#[derive(Debug, Clone)]
pub struct SettingsSyncRequest {
    pub action: SyncAction,
    pub settings: tabby_settings::SyncSettings,
    pub credentials: SyncCredentials,
}

/// Events emitted by the settings view.
#[derive(Debug, Clone)]
pub enum SettingsEvent {
    /// The user asked to leave the settings view.
    Close,
    /// The user requested a sync operation (test / sync / restore).
    Sync(Box<SettingsSyncRequest>),
    /// Saved accounts were added, edited or deleted.
    AccountsChanged,
    /// Any persisted setting changed.
    Changed,
}

/// Which settings section is currently displayed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsSection {
    Appearance,
    Terminal,
    Ssh,
    Accounts,
    Sync,
    General,
}

impl SettingsSection {
    pub fn title(&self) -> &'static str {
        match self {
            SettingsSection::Appearance => t!("settings.section.appearance"),
            SettingsSection::Terminal => t!("settings.section.terminal"),
            SettingsSection::Ssh => "SSH",
            SettingsSection::Accounts => t!("settings.section.accounts"),
            SettingsSection::Sync => t!("settings.section.sync"),
            SettingsSection::General => t!("settings.section.general"),
        }
    }
}

/// Inline form state for creating or editing a saved account.
#[derive(Debug, Clone)]
struct AccountForm {
    editing_id: Option<uuid::Uuid>,
    name: String,
    username: String,
    auth_type: AccountAuthType,
    private_key_path: String,
    /// Password (for Password auth) or key passphrase (for PrivateKey auth).
    secret: String,
    focused: usize,
    error: Option<String>,
}

impl AccountForm {
    fn new() -> Self {
        Self {
            editing_id: None,
            name: String::new(),
            username: String::new(),
            auth_type: AccountAuthType::Password,
            private_key_path: String::new(),
            secret: String::new(),
            focused: 0,
            error: None,
        }
    }

    fn field_count(&self) -> usize {
        match self.auth_type {
            AccountAuthType::Password => 4,
            AccountAuthType::PrivateKey => 5,
        }
    }

    fn field_label(&self, index: usize) -> &'static str {
        match index {
            0 => t!("settings.account.field.name"),
            1 => t!("settings.account.field.username"),
            2 => t!("settings.account.field.auth_type"),
            3 => match self.auth_type {
                AccountAuthType::Password => t!("settings.account.field.password"),
                AccountAuthType::PrivateKey => t!("settings.account.field.private_key_path"),
            },
            _ => t!("settings.account.field.passphrase"),
        }
    }

    fn field_placeholder(&self, index: usize) -> &'static str {
        match index {
            0 => t!("settings.account.placeholder.name"),
            1 => t!("settings.account.placeholder.username"),
            2 => "",
            3 => match self.auth_type {
                AccountAuthType::Password => t!("settings.account.placeholder.password"),
                AccountAuthType::PrivateKey => "~/.ssh/id_ed25519",
            },
            _ => t!("settings.account.placeholder.passphrase"),
        }
    }

    fn field_text(&self, index: usize) -> String {
        match index {
            0 => self.name.clone(),
            1 => self.username.clone(),
            2 => self.auth_type.label().to_string(),
            3 => match self.auth_type {
                AccountAuthType::Password => self.secret.clone(),
                AccountAuthType::PrivateKey => self.private_key_path.clone(),
            },
            _ => self.secret.clone(),
        }
    }

    fn field_mut(&mut self, index: usize) -> Option<&mut String> {
        match index {
            0 => Some(&mut self.name),
            1 => Some(&mut self.username),
            3 => Some(match self.auth_type {
                AccountAuthType::Password => &mut self.secret,
                AccountAuthType::PrivateKey => &mut self.private_key_path,
            }),
            4 => Some(&mut self.secret),
            _ => None,
        }
    }

    fn is_secret(&self, index: usize) -> bool {
        match self.auth_type {
            AccountAuthType::Password => index == 3,
            AccountAuthType::PrivateKey => index == 4,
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
    /// Focused field index in the sync section.
    sync_focused: usize,
    /// In-memory backend credentials (persisted to keychain on action).
    webdav_password: String,
    webdav_token: String,
    s3_access_key: String,
    s3_secret_key: String,
    /// Master password (never persisted by default).
    master_password: String,
    /// Text buffer for the history snapshot limit field.
    sync_history_limit_input: String,
    /// Whether stored credentials have been loaded from the keychain.
    sync_credentials_loaded: bool,
    /// Last test/sync status shown in the sync section.
    sync_status: Option<(String, bool)>,
    /// Whether a sync operation is currently running.
    sync_busy: bool,
    /// Security warning (e.g. keychain fallback to file).
    sync_warning: Option<String>,
    /// Encrypted vault holding saved accounts and their passwords.
    account_vault: AccountVault,
    /// Master password input while the account vault is locked.
    account_vault_password: String,
    /// Inline account create/edit form.
    account_form: Option<AccountForm>,
    /// Last account management status message.
    account_status: Option<(String, bool)>,
    /// Currently open select dropdown, if any.
    open_dropdown: Option<crate::ui::DropdownState>,
    /// Cached UI palette for the current appearance theme.
    palette: crate::theme::Palette,
    /// UTF-8 byte range of the active IME composition in the focused input.
    ime_marked_range: Option<Range<usize>>,
}

impl SettingsView {
    pub fn new(manager: SettingsManager, cx: &mut Context<Self>) -> Self {
        let palette = crate::theme::Palette::from_theme_name(&manager.settings().appearance.theme);
        let history_limit = manager.settings().sync.history_limit.max(1).to_string();
        #[cfg(debug_assertions)]
        let dev_master_password = crate::dev_env::master_password();
        #[cfg(not(debug_assertions))]
        let dev_master_password: Option<String> = None;

        let mut view = Self {
            manager,
            active_section: SettingsSection::Appearance,
            focus_handle: cx.focus_handle(),
            on_change: None,
            sync_focused: 0,
            webdav_password: String::new(),
            webdav_token: String::new(),
            s3_access_key: String::new(),
            s3_secret_key: String::new(),
            master_password: dev_master_password.clone().unwrap_or_default(),
            sync_history_limit_input: history_limit,
            sync_credentials_loaded: false,
            sync_status: None,
            sync_busy: false,
            sync_warning: None,
            account_vault: AccountVault::new(account_service::default_vault_path()),
            account_vault_password: String::new(),
            account_form: None,
            account_status: None,
            open_dropdown: None,
            palette,
            ime_marked_range: None,
        };

        if let Some(password) = dev_master_password {
            if view.account_vault.file_exists() {
                if let Err(error) = view.account_vault.unlock(&password) {
                    tracing::warn!("开发模式主密码无法解锁账号保险箱: {error:#}");
                }
            } else {
                // Prefill so creating the vault in development is a single click.
                view.account_vault_password = password;
            }
        }
        view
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
        self.open_dropdown = None;
        cx.notify();
    }

    fn is_dropdown_open(&self, id: &str) -> bool {
        self.open_dropdown.is_some_and(|dropdown| dropdown.id == id)
    }

    fn toggle_dropdown(
        &mut self,
        id: &'static str,
        position: gpui_kit::Point<gpui_kit::Pixels>,
        cx: &mut Context<Self>,
    ) {
        let already_open = self.open_dropdown.is_some_and(|dropdown| dropdown.id == id);
        self.open_dropdown = if already_open {
            None
        } else {
            Some(crate::ui::DropdownState { id, position })
        };
        cx.notify();
    }

    fn persist(&mut self, cx: &mut Context<Self>) {
        if let Err(e) = self.manager.save() {
            tracing::error!("Failed to save settings: {}", e);
        }
        self.palette =
            crate::theme::Palette::from_theme_name(&self.manager.settings().appearance.theme);
        if let Some(ref f) = self.on_change {
            f(self.manager.settings());
        }
        cx.emit(SettingsEvent::Changed);
        cx.notify();
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl gpui_kit::IntoElement {
        let palette = self.palette;
        let sections = [
            SettingsSection::Appearance,
            SettingsSection::Terminal,
            SettingsSection::Ssh,
            SettingsSection::Accounts,
            SettingsSection::Sync,
            SettingsSection::General,
        ];

        div()
            .w(px(160.0))
            .h_full()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .p(px(8.0))
            .bg(palette.surface)
            .child(
                div()
                    .id("settings-back")
                    .px(px(10.0))
                    .py(px(6.0))
                    .mb(px(6.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .text_color(palette.accent_text)
                    .text_sm()
                    .hover(|style| style.bg(palette.border))
                    .child(t!("settings.sidebar.back"))
                    .on_click(cx.listener(|_this, _, _, cx| {
                        cx.emit(SettingsEvent::Close);
                    })),
            )
            .children(sections.into_iter().map(|section| {
                let is_active = self.active_section == section;
                let id_name: SharedString =
                    SharedString::new(format!("settings-section-{section:?}"));
                div()
                    .id(id_name)
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .bg(if is_active {
                        palette.accent
                    } else {
                        palette.surface
                    })
                    .text_color(if is_active {
                        palette.text_strong
                    } else {
                        palette.text_secondary
                    })
                    .text_sm()
                    .child(section.title())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if section != SettingsSection::Accounts {
                            this.account_form = None;
                        }
                        this.set_section(section, cx);
                        window.focus(&this.focus_handle, cx);
                        if section == SettingsSection::Sync && !this.sync_credentials_loaded {
                            this.load_sync_credentials(cx);
                        }
                    }))
            }))
    }

    fn render_appearance(&mut self, cx: &mut Context<Self>) -> impl gpui_kit::IntoElement {
        let palette = self.palette;
        let theme = self.manager.settings().appearance.theme.clone();
        let tab_position = self.manager.settings().appearance.tab_position.clone();
        let show_tab_bar = self.manager.settings().appearance.show_tab_bar;
        let window_padding = self.manager.settings().appearance.window_padding;

        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(self.section_title(t!("settings.section.appearance")))
            .child(
                self.row(
                    t!("settings.appearance.theme"),
                    self.select_box(
                        "theme-select",
                        theme_label(&theme),
                        self.is_dropdown_open("theme-select"),
                    )
                    .on_click(cx.listener(
                        |this, event: &gpui_kit::ClickEvent, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.toggle_dropdown("theme-select", event.position(), cx);
                        },
                    )),
                ),
            )
            .child(
                self.row(
                    t!("settings.appearance.tab_position"),
                    self.select_box(
                        "tab-position-select",
                        tab_position_label(&tab_position),
                        self.is_dropdown_open("tab-position-select"),
                    )
                    .on_click(cx.listener(
                        |this, event: &gpui_kit::ClickEvent, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.toggle_dropdown("tab-position-select", event.position(), cx);
                        },
                    )),
                ),
            )
            .child(self.toggle_row(
                t!("settings.appearance.show_tab_bar"),
                show_tab_bar,
                cx.listener(move |this, _, _, cx| {
                    this.manager.settings_mut().appearance.show_tab_bar =
                        !this.manager.settings().appearance.show_tab_bar;
                    this.persist(cx);
                }),
            ))
            .child(
                self.row(
                    t!("settings.appearance.window_padding"),
                    div()
                        .text_color(palette.text_secondary)
                        .text_sm()
                        .child(format!("{}px", window_padding)),
                ),
            )
    }

    fn render_terminal(&mut self, cx: &mut Context<Self>) -> impl gpui_kit::IntoElement {
        let palette = self.palette;
        let font_family = self.manager.settings().terminal.font_family.clone();
        let font_size = self.manager.settings().terminal.font_size;
        let line_height = self.manager.settings().terminal.line_height;
        let scrollback = self.manager.settings().terminal.scrollback_lines;
        let cursor_shape = self.manager.settings().terminal.cursor_shape.clone();
        let cursor_blink = self.manager.settings().terminal.cursor_blink;
        let color_scheme = self.manager.settings().terminal.color_scheme.clone();

        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(self.section_title(t!("settings.terminal.title")))
            .child(
                self.row(
                    t!("settings.terminal.font"),
                    self.select_box(
                        "font-family-select",
                        font_family,
                        self.is_dropdown_open("font-family-select"),
                    )
                    .on_click(cx.listener(
                        |this, event: &gpui_kit::ClickEvent, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.toggle_dropdown("font-family-select", event.position(), cx);
                        },
                    )),
                ),
            )
            .child(self.stepper_row(
                t!("settings.terminal.font_size"),
                format!("{:.0}px", font_size),
                "font-size-dec",
                "font-size-inc",
                cx.listener(move |this, _, _, cx| {
                    let size = &mut this.manager.settings_mut().terminal.font_size;
                    *size = (*size - 1.0).clamp(8.0, 32.0);
                    this.persist(cx);
                }),
                cx.listener(move |this, _, _, cx| {
                    let size = &mut this.manager.settings_mut().terminal.font_size;
                    *size = (*size + 1.0).clamp(8.0, 32.0);
                    this.persist(cx);
                }),
            ))
            .child(self.stepper_row(
                t!("settings.terminal.line_height"),
                format!("{:.1}×", line_height),
                "line-height-dec",
                "line-height-inc",
                cx.listener(move |this, _, _, cx| {
                    let value = &mut this.manager.settings_mut().terminal.line_height;
                    *value = (((*value - 0.1).clamp(1.0, 2.5)) * 10.0).round() / 10.0;
                    this.persist(cx);
                }),
                cx.listener(move |this, _, _, cx| {
                    let value = &mut this.manager.settings_mut().terminal.line_height;
                    *value = (((*value + 0.1).clamp(1.0, 2.5)) * 10.0).round() / 10.0;
                    this.persist(cx);
                }),
            ))
            .child(self.stepper_row(
                t!("settings.terminal.scrollback"),
                format!("{}", scrollback),
                "scrollback-dec",
                "scrollback-inc",
                cx.listener(move |this, _, _, cx| {
                    let lines = &mut this.manager.settings_mut().terminal.scrollback_lines;
                    *lines = lines.saturating_sub(1000).max(100);
                    this.persist(cx);
                }),
                cx.listener(move |this, _, _, cx| {
                    let lines = &mut this.manager.settings_mut().terminal.scrollback_lines;
                    *lines = (*lines + 1000).min(200_000);
                    this.persist(cx);
                }),
            ))
            .child(
                self.row(
                    t!("settings.terminal.cursor_shape"),
                    self.select_box(
                        "cursor-shape-select",
                        cursor_shape_label(&cursor_shape),
                        self.is_dropdown_open("cursor-shape-select"),
                    )
                    .on_click(cx.listener(
                        |this, event: &gpui_kit::ClickEvent, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.toggle_dropdown("cursor-shape-select", event.position(), cx);
                        },
                    )),
                ),
            )
            .child(self.toggle_row(
                t!("settings.terminal.cursor_blink"),
                cursor_blink,
                cx.listener(move |this, _, _, cx| {
                    this.manager.settings_mut().terminal.cursor_blink =
                        !this.manager.settings().terminal.cursor_blink;
                    this.persist(cx);
                }),
            ))
            .child(
                self.row(
                    t!("settings.terminal.color_scheme"),
                    self.select_box(
                        "color-scheme-select",
                        color_scheme_label(&color_scheme),
                        self.is_dropdown_open("color-scheme-select"),
                    )
                    .on_click(cx.listener(
                        |this, event: &gpui_kit::ClickEvent, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.toggle_dropdown("color-scheme-select", event.position(), cx);
                        },
                    )),
                ),
            )
            .child(
                div()
                    .text_color(palette.text_dim)
                    .text_xs()
                    .child(t!("settings.terminal.hint")),
            )
    }

    fn render_ssh(&mut self, cx: &mut Context<Self>) -> impl gpui_kit::IntoElement {
        let palette = self.palette;
        let default_port = self.manager.settings().ssh.default_port;
        let default_username = self.manager.settings().ssh.default_username.clone();
        let known_hosts = self.manager.settings().ssh.known_hosts_path.clone();
        let private_key = self.manager.settings().ssh.private_key_path.clone();
        let compression = self.manager.settings().ssh.compression;

        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(self.section_title("SSH"))
            .child(
                self.row(
                    t!("settings.ssh.default_port"),
                    div()
                        .text_color(palette.text_secondary)
                        .text_sm()
                        .child(format!("{}", default_port)),
                ),
            )
            .child(self.row(
                t!("settings.ssh.default_username"),
                div().text_color(palette.text_muted).text_sm().child(
                    if default_username.is_empty() {
                        t!("settings.ssh.default_username_unset").to_string()
                    } else {
                        default_username
                    },
                ),
            ))
            .child(
                self.row(
                    "known_hosts",
                    div()
                        .text_color(palette.text_muted)
                        .text_sm()
                        .child(known_hosts),
                ),
            )
            .child(
                self.row(
                    t!("settings.ssh.private_key_path"),
                    div()
                        .text_color(palette.text_muted)
                        .text_sm()
                        .child(private_key),
                ),
            )
            .child(self.toggle_row(
                t!("settings.ssh.compression"),
                compression,
                cx.listener(move |this, _, _, cx| {
                    this.manager.settings_mut().ssh.compression =
                        !this.manager.settings().ssh.compression;
                    this.persist(cx);
                }),
            ))
    }

    fn render_general(&mut self, cx: &mut Context<Self>) -> impl gpui_kit::IntoElement {
        let language = self.manager.settings().general.language.clone();
        let auto_update = self.manager.settings().general.auto_update;
        let check_updates = self.manager.settings().general.check_updates_on_start;
        let telemetry = self.manager.settings().general.telemetry;

        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(self.section_title(t!("settings.general.title")))
            .child(
                self.row(
                    t!("settings.general.language"),
                    self.select_box(
                        "language-select",
                        i18n::language_label(&language),
                        self.is_dropdown_open("language-select"),
                    )
                    .on_click(cx.listener(
                        |this, event: &gpui_kit::ClickEvent, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.toggle_dropdown("language-select", event.position(), cx);
                        },
                    )),
                ),
            )
            .child(self.toggle_row(
                t!("settings.general.auto_update"),
                auto_update,
                cx.listener(move |this, _, _, cx| {
                    this.manager.settings_mut().general.auto_update =
                        !this.manager.settings().general.auto_update;
                    this.persist(cx);
                }),
            ))
            .child(self.toggle_row(
                t!("settings.general.check_updates_on_start"),
                check_updates,
                cx.listener(move |this, _, _, cx| {
                    this.manager.settings_mut().general.check_updates_on_start =
                        !this.manager.settings().general.check_updates_on_start;
                    this.persist(cx);
                }),
            ))
            .child(self.toggle_row(
                t!("settings.general.telemetry"),
                telemetry,
                cx.listener(move |this, _, _, cx| {
                    this.manager.settings_mut().general.telemetry =
                        !this.manager.settings().general.telemetry;
                    this.persist(cx);
                }),
            ))
    }

    /// Whether the encrypted account vault is unlocked.
    pub fn is_accounts_unlocked(&self) -> bool {
        self.account_vault.is_unlocked()
    }

    /// Accounts + secret records for the sync payload (empty while locked).
    pub fn account_sync_data(&self) -> (Vec<Account>, Vec<tabby_sync::SecretRecord>) {
        self.account_vault.sync_snapshot()
    }

    /// Unlock an existing account vault before syncing with the master password.
    pub fn ensure_accounts_unlocked(
        &mut self,
        master_password: &str,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        if self.account_vault.is_unlocked() || !self.account_vault.file_exists() {
            return Ok(());
        }
        if master_password.is_empty() {
            anyhow::bail!(t!("settings.error.master_password_required"));
        }
        self.account_vault.unlock(master_password)?;
        cx.notify();
        Ok(())
    }

    /// Resolve a profile's selected account using the unlocked vault.
    pub fn resolve_profile_account(&self, profile: &Profile) -> anyhow::Result<Profile> {
        if !self.account_vault.is_unlocked() {
            let has_account =
                matches!(&profile.options, ProfileOptions::Ssh(ssh) if ssh.account_id.is_some());
            if has_account {
                anyhow::bail!(t!("settings.error.vault_locked"));
            }
            return Ok(profile.clone());
        }
        account_service::resolve_profile_with_account(profile, &self.account_vault)
    }

    fn unlock_account_vault(&mut self, cx: &mut Context<Self>) {
        let password = std::mem::take(&mut self.account_vault_password);
        if password.is_empty() {
            self.account_status = Some((
                t!("settings.status.enter_master_password").to_string(),
                true,
            ));
            cx.notify();
            return;
        }
        let existed = self.account_vault.file_exists();
        match self.account_vault.unlock(&password) {
            Ok(()) => {
                self.account_vault_password.clear();
                self.account_form = None;
                self.account_status = Some((
                    if existed {
                        t!("settings.status.vault_unlocked").to_string()
                    } else {
                        t!("settings.status.vault_created").to_string()
                    },
                    false,
                ));
                cx.emit(SettingsEvent::AccountsChanged);
                cx.notify();
            }
            Err(error) => {
                self.account_vault_password = password;
                self.account_status = Some((format!("{error:#}"), true));
                cx.notify();
            }
        }
    }

    fn lock_account_vault(&mut self, cx: &mut Context<Self>) {
        self.account_vault.lock();
        self.account_vault_password.clear();
        self.account_form = None;
        self.account_status = Some((t!("settings.status.vault_locked").to_string(), false));
        cx.emit(SettingsEvent::AccountsChanged);
        cx.notify();
    }

    fn begin_new_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.account_vault.is_unlocked() {
            self.account_status = Some((t!("settings.status.unlock_first").to_string(), true));
            cx.notify();
            return;
        }
        self.account_form = Some(AccountForm::new());
        self.account_status = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn begin_edit_account(
        &mut self,
        account_id: uuid::Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((account, secret)) = self.account_vault.account_with_secret(account_id) else {
            self.account_status = Some((
                t!("settings.status.account_missing_or_locked").to_string(),
                true,
            ));
            cx.notify();
            return;
        };
        self.account_form = Some(AccountForm {
            editing_id: Some(account.id),
            name: account.name.clone(),
            username: account.username.clone(),
            auth_type: account.auth_type,
            private_key_path: account.private_key_path.clone().unwrap_or_default(),
            secret: secret.unwrap_or_default().to_string(),
            focused: 0,
            error: None,
        });
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn toggle_account_auth_type(&mut self, cx: &mut Context<Self>) {
        if let Some(form) = self.account_form.as_mut() {
            form.auth_type = form.auth_type.next();
            // Password and key passphrase are different credentials; do not
            // carry one over into the other when switching auth type.
            form.secret.clear();
            let count = form.field_count();
            if form.focused >= count {
                form.focused = count - 1;
            }
            form.error = None;
        }
        cx.notify();
    }

    fn save_account_form(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.account_form.clone() else {
            return;
        };
        let name = form.name.trim().to_string();
        if name.is_empty() {
            if let Some(active) = self.account_form.as_mut() {
                active.error = Some(t!("settings.error.account_name_required").to_string());
                active.focused = 0;
            }
            cx.notify();
            return;
        }
        let username = form.username.trim().to_string();
        if username.is_empty() {
            if let Some(active) = self.account_form.as_mut() {
                active.error = Some(t!("settings.error.username_required").to_string());
                active.focused = 1;
            }
            cx.notify();
            return;
        }
        if form.auth_type == AccountAuthType::Password && form.secret.is_empty() {
            if let Some(active) = self.account_form.as_mut() {
                active.error = Some(t!("settings.error.password_required").to_string());
                active.focused = 3;
            }
            cx.notify();
            return;
        }
        let private_key_path = form.private_key_path.trim().to_string();
        if form.auth_type == AccountAuthType::PrivateKey && private_key_path.is_empty() {
            if let Some(active) = self.account_form.as_mut() {
                active.error = Some(t!("settings.error.private_key_required").to_string());
                active.focused = 3;
            }
            cx.notify();
            return;
        }
        let id = form.editing_id.unwrap_or_else(uuid::Uuid::new_v4);
        let account = Account {
            id,
            name: name.clone(),
            username,
            auth_type: form.auth_type,
            private_key_path: if form.auth_type == AccountAuthType::PrivateKey {
                Some(private_key_path)
            } else {
                None
            },
        };
        if let Err(error) = self.account_vault.upsert(account, &form.secret) {
            if let Some(active) = self.account_form.as_mut() {
                active.error = Some(t!(
                    "settings.error.vault_save_failed",
                    error = format!("{error:#}")
                ));
            }
            cx.notify();
            return;
        }
        self.account_form = None;
        self.account_status = Some((t!("settings.status.account_saved", name = name), false));
        cx.emit(SettingsEvent::AccountsChanged);
        cx.notify();
    }

    fn delete_account(&mut self, account_id: uuid::Uuid, cx: &mut Context<Self>) {
        let name = self
            .account_vault
            .accounts()
            .iter()
            .find(|account| account.id == account_id)
            .map(|account| account.name.clone())
            .unwrap_or_default();
        let message = match self.account_vault.delete(account_id) {
            Ok(()) => t!("settings.status.account_deleted", name = name),
            Err(error) => t!(
                "settings.error.account_delete_failed",
                error = format!("{error:#}")
            ),
        };
        if self.account_form.as_ref().and_then(|form| form.editing_id) == Some(account_id) {
            self.account_form = None;
        }
        self.account_status = Some((message, false));
        cx.emit(SettingsEvent::AccountsChanged);
        cx.notify();
    }

    /// Replace saved accounts after restoring/merging a sync payload.
    pub fn apply_synced_accounts(
        &mut self,
        accounts: Vec<Account>,
        secrets: &[tabby_sync::SecretRecord],
        master_password: &str,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        self.account_vault
            .apply_synced(accounts, secrets, master_password)?;
        if let Some(editing_id) = self.account_form.as_ref().and_then(|form| form.editing_id) {
            if !self
                .account_vault
                .accounts()
                .iter()
                .any(|account| account.id == editing_id)
            {
                self.account_form = None;
            }
        }
        cx.notify();
        Ok(())
    }

    /// Text of the field currently accepting keyboard input, used to answer IME queries.
    fn ime_active_text(&self, window: &Window) -> Option<String> {
        if !self.focus_handle.is_focused(window) {
            return None;
        }
        match self.active_section {
            SettingsSection::Accounts => {
                if let Some(form) = &self.account_form {
                    let count = form.field_count();
                    let focused = form.focused.min(count - 1);
                    if focused == 2 {
                        None
                    } else {
                        Some(form.field_text(focused))
                    }
                } else if !self.account_vault.is_unlocked() {
                    Some(self.account_vault_password.clone())
                } else {
                    None
                }
            }
            SettingsSection::Sync => {
                let count = self.sync_field_count();
                if count == 0 {
                    return None;
                }
                let index = self.sync_focused.min(count - 1);
                Some(self.sync_field_text(index))
            }
            _ => None,
        }
    }

    /// Mutable access to the field currently accepting keyboard input.
    fn ime_active_text_mut(&mut self, window: &Window) -> Option<&mut String> {
        if !self.focus_handle.is_focused(window) {
            return None;
        }
        match self.active_section {
            SettingsSection::Accounts => {
                if self.account_form.is_some() {
                    let form = self.account_form.as_mut()?;
                    let count = form.field_count();
                    let focused = form.focused.min(count - 1);
                    if focused == 2 {
                        return None;
                    }
                    return form.field_mut(focused);
                }
                if !self.account_vault.is_unlocked() {
                    return Some(&mut self.account_vault_password);
                }
                None
            }
            SettingsSection::Sync => {
                let count = self.sync_field_count();
                if count == 0 {
                    return None;
                }
                let index = self.sync_focused.min(count - 1);
                self.sync_field_mut(index)
            }
            _ => None,
        }
    }

    /// Apply an IME-driven edit (commit or marked composition) to the focused field.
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
        let section = self.active_section;
        let account_form_editing =
            section == SettingsSection::Accounts && self.account_form.is_some();
        let vault_unlocking = section == SettingsSection::Accounts
            && self.account_form.is_none()
            && !self.account_vault.is_unlocked();

        let sync_index = if section == SettingsSection::Sync {
            let count = self.sync_field_count();
            if count == 0 {
                return;
            }
            let index = self.sync_focused.min(count - 1);
            // Mirror the key-down validation: the history limit field only accepts ASCII digits.
            if index == self.sync_history_field_index()
                && !new_text.chars().all(|ch| ch.is_ascii_digit())
            {
                return;
            }
            Some(index)
        } else {
            None
        };

        let mut marked = self.ime_marked_range.take();
        let Some(text) = self.ime_active_text_mut(window) else {
            self.ime_marked_range = marked;
            return;
        };
        if mark {
            crate::ui::ime_replace_and_mark_text(text, &mut marked, range_utf16, new_text);
        } else {
            crate::ui::ime_replace_text(text, &mut marked, range_utf16, new_text);
        }
        self.ime_marked_range = marked;
        if account_form_editing {
            if let Some(form) = self.account_form.as_mut() {
                form.error = None;
            }
        } else if vault_unlocking {
            self.account_status = None;
        }
        window.notify_text_input_changed(&self.focus_handle);
        if let Some(index) = sync_index {
            self.after_sync_field_edit(index, cx);
        } else {
            cx.notify();
        }
    }

    fn handle_vault_unlock_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "enter" => {
                self.unlock_account_vault(cx);
                return;
            }
            "backspace" => {
                self.ime_marked_range = None;
                self.account_vault_password.pop();
                self.account_status = None;
                cx.notify();
                return;
            }
            _ => {}
        }
        if event.keystroke.modifiers.platform || event.keystroke.modifiers.control {
            return;
        }
        let Some(text) = event.keystroke.key_char.as_ref() else {
            return;
        };
        if text.is_empty() || text.chars().any(|c| c.is_control()) {
            return;
        }
        self.account_vault_password.push_str(text);
        self.account_status = None;
        cx.notify();
    }

    fn render_accounts(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        let palette = self.palette;
        let unlocked = self.account_vault.is_unlocked();
        let vault_exists = self.account_vault.file_exists();
        let accounts = self.account_vault.accounts().to_vec();
        let status_view = self.account_status.as_ref().map(|(message, is_error)| {
            let color = if *is_error {
                palette.error
            } else {
                palette.success
            };
            let message = message.clone();
            div()
                .text_color(color)
                .text_sm()
                .child(message)
                .into_any_element()
        });

        if !unlocked {
            let vault_empty = self.account_vault_password.is_empty();
            let masked = if vault_empty {
                t!("settings.accounts.placeholder.master_password").to_string()
            } else {
                "•".repeat(self.account_vault_password.chars().count().min(24))
            };
            let vault_field_focused = self.focus_handle.is_focused(window);
            let button_label = if vault_exists {
                t!("settings.accounts.unlock_button")
            } else {
                t!("settings.accounts.create_button")
            };
            let title = if vault_exists {
                t!("settings.accounts.title_locked")
            } else {
                t!("settings.accounts.title_missing")
            };
            let hint = if vault_exists {
                t!("settings.accounts.hint_locked")
            } else {
                t!("settings.accounts.hint_missing")
            };
            return div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(self.section_title(t!("settings.section.accounts")))
                .child(
                    div()
                        .text_color(palette.text_muted)
                        .text_xs()
                        .child(t!("settings.accounts.security_note")),
                )
                .children(status_view)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .p(px(12.0))
                        .bg(palette.surface)
                        .rounded(px(6.0))
                        .border_1()
                        .border_color(palette.border)
                        .child(
                            div()
                                .text_color(palette.text_strong)
                                .text_base()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .child(title),
                        )
                        .child(div().text_color(palette.text_muted).text_xs().child(hint))
                        .child(
                            div()
                                .id("account-vault-password")
                                .relative()
                                .w_full()
                                .px(px(8.0))
                                .py(px(6.0))
                                .bg(palette.background)
                                .rounded(px(4.0))
                                .border_1()
                                .border_color(if vault_field_focused {
                                    palette.accent
                                } else {
                                    palette.border
                                })
                                .text_color(palette.text)
                                .text_sm()
                                .cursor_text()
                                .child(crate::ui::input_text(
                                    masked,
                                    vault_empty,
                                    vault_field_focused,
                                    None,
                                    "vault-password-caret",
                                    palette.text,
                                ))
                                .children(vault_field_focused.then(|| {
                                    crate::ui::ime_input_handler(
                                        cx.entity(),
                                        self.focus_handle.clone(),
                                    )
                                }))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    window.focus(&this.focus_handle, cx);
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .id("account-vault-unlock")
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(4.0))
                                .cursor_pointer()
                                .bg(palette.accent)
                                .text_color(palette.on_accent)
                                .text_sm()
                                .hover(|style| style.bg(palette.accent_hover))
                                .child(button_label)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.unlock_account_vault(cx);
                                })),
                        )
                        .child(
                            div()
                                .text_color(palette.text_dim)
                                .text_xs()
                                .child(t!("settings.accounts.unlock_hint")),
                        ),
                );
        }

        let list_view: gpui_kit::AnyElement = if accounts.is_empty() {
            div()
                .text_color(palette.text_muted)
                .text_sm()
                .child(t!("settings.accounts.empty"))
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .children(accounts.into_iter().map(|account| {
                    let account_id = account.id;
                    let summary = account.summary();
                    div()
                        .id(SharedString::new(format!("account-row-{account_id}")))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(10.0))
                        .px(px(10.0))
                        .py(px(8.0))
                        .bg(palette.surface)
                        .rounded(px(4.0))
                        .border_1()
                        .border_color(palette.border)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_color(palette.text)
                                        .text_sm()
                                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                        .child(account.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_color(palette.text_muted)
                                        .text_xs()
                                        .child(summary),
                                ),
                        )
                        .child(
                            div()
                                .id(SharedString::new(format!("account-edit-{account_id}")))
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(3.0))
                                .cursor_pointer()
                                .text_color(palette.accent_text)
                                .text_xs()
                                .hover(|style| style.bg(palette.border))
                                .child(t!("settings.common.edit"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.begin_edit_account(account_id, window, cx);
                                })),
                        )
                        .child(
                            div()
                                .id(SharedString::new(format!("account-delete-{account_id}")))
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(3.0))
                                .cursor_pointer()
                                .text_color(palette.error)
                                .text_xs()
                                .hover(|style| style.bg(palette.danger_bg))
                                .child(t!("settings.common.delete"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.delete_account(account_id, cx);
                                })),
                        )
                }))
                .into_any_element()
        };

        let view_focused = self.focus_handle.is_focused(window);
        let ime_marked_range = self.ime_marked_range.clone();
        let ime_focus_handle = self.focus_handle.clone();
        let form_view: Option<gpui_kit::AnyElement> = self.account_form.clone().map(|form| {
            let count = form.field_count();
            let focused = form.focused.min(count - 1);
            let title = if form.editing_id.is_some() {
                t!("settings.accounts.form_title_edit")
            } else {
                t!("settings.accounts.form_title_new")
            };
            let fields = (0..count).map(|idx| {
                let label = form.field_label(idx);
                let raw = form.field_text(idx);
                let placeholder = form.field_placeholder(idx);
                let is_secret = form.is_secret(idx);
                let is_focused = focused == idx;
                let is_auth_type = idx == 2;
                let display = if is_secret && !raw.is_empty() {
                    "•".repeat(raw.chars().count().min(16))
                } else if raw.is_empty() {
                    placeholder.to_string()
                } else {
                    raw.clone()
                };
                let text_color = if raw.is_empty() && !is_auth_type {
                    palette.text_dim
                } else {
                    palette.text
                };
                let show_caret = is_focused && !is_auth_type && view_focused;
                let masked_secret = is_secret && !raw.is_empty();
                let marked = if show_caret && !masked_secret {
                    ime_marked_range.clone()
                } else {
                    None
                };
                let content = if is_auth_type {
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .w_full()
                        .child(display)
                        .child(div().text_color(palette.text_muted).child("▾"))
                } else {
                    crate::ui::input_text(
                        display,
                        raw.is_empty(),
                        show_caret,
                        marked,
                        ("account-form-caret", idx),
                        palette.text,
                    )
                };
                let select_open = is_auth_type && self.is_dropdown_open("account-auth-type-select");
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(div().text_color(palette.text_muted).text_xs().child(label))
                    .child(
                        div()
                            .id(SharedString::new(format!("account-field-{idx}")))
                            .relative()
                            .w_full()
                            .px(px(8.0))
                            .py(px(5.0))
                            .bg(palette.background)
                            .rounded(px(4.0))
                            .border_1()
                            .border_color(if is_focused || select_open {
                                palette.accent
                            } else {
                                palette.border
                            })
                            .text_color(text_color)
                            .text_sm()
                            .cursor_pointer()
                            .child(content)
                            .children(show_caret.then(|| {
                                crate::ui::ime_input_handler(cx.entity(), ime_focus_handle.clone())
                            }))
                            .on_click(cx.listener(
                                move |this, event: &gpui_kit::ClickEvent, window, cx| {
                                    if let Some(active) = this.account_form.as_mut() {
                                        active.focused = idx;
                                        active.error = None;
                                    }
                                    window.focus(&this.focus_handle, cx);
                                    if idx == 2 {
                                        this.toggle_dropdown(
                                            "account-auth-type-select",
                                            event.position(),
                                            cx,
                                        );
                                    } else {
                                        this.open_dropdown = None;
                                        cx.notify();
                                    }
                                },
                            )),
                    )
            });
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .p(px(12.0))
                .bg(palette.surface)
                .rounded(px(6.0))
                .border_1()
                .border_color(palette.border_strong)
                .child(
                    div()
                        .text_color(palette.text_strong)
                        .text_base()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .child(title),
                )
                .children(fields)
                .children(form.error.as_ref().map(|error| {
                    div()
                        .text_color(palette.error)
                        .text_xs()
                        .child(error.clone())
                }))
                .child(
                    div()
                        .text_color(palette.text_muted)
                        .text_xs()
                        .child(t!("settings.accounts.form_hint")),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .justify_end()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id("account-form-cancel")
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(4.0))
                                .cursor_pointer()
                                .bg(palette.button)
                                .text_color(palette.text_secondary)
                                .text_sm()
                                .hover(|style| style.bg(palette.hover))
                                .child(t!("settings.common.cancel"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.account_form = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .id("account-form-save")
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(4.0))
                                .cursor_pointer()
                                .bg(palette.accent)
                                .text_color(palette.on_accent)
                                .text_sm()
                                .hover(|style| style.bg(palette.accent_hover))
                                .child(t!("settings.common.save"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.save_account_form(cx);
                                })),
                        ),
                )
                .into_any_element()
        });

        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(self.section_title(t!("settings.section.accounts")))
            .child(
                div()
                    .text_color(palette.text_muted)
                    .text_xs()
                    .child(t!("settings.accounts.note_unlocked")),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id("account-new")
                            .px(px(12.0))
                            .py(px(6.0))
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .bg(palette.accent)
                            .text_color(palette.on_accent)
                            .text_sm()
                            .hover(|style| style.bg(palette.accent_hover))
                            .child(t!("settings.accounts.new_button"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.begin_new_account(window, cx);
                            })),
                    )
                    .child(
                        div()
                            .id("account-lock")
                            .px(px(12.0))
                            .py(px(6.0))
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .bg(palette.button)
                            .text_color(palette.text_secondary)
                            .text_sm()
                            .hover(|style| style.bg(palette.hover))
                            .child(t!("settings.accounts.lock_button"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.lock_account_vault(cx);
                            })),
                    ),
            )
            .children(status_view)
            .child(list_view)
            .children(form_view)
    }

    /// Load stored backend credentials from the keychain (user-initiated).
    fn load_sync_credentials(&mut self, cx: &mut Context<Self>) {
        self.sync_credentials_loaded = true;
        match sync_service::load_stored_credentials() {
            Ok(credentials) => {
                if self.webdav_password.is_empty() {
                    self.webdav_password = credentials.webdav_password;
                }
                if self.webdav_token.is_empty() {
                    self.webdav_token = credentials.webdav_token;
                }
                if self.s3_access_key.is_empty() {
                    self.s3_access_key = credentials.s3_access_key;
                }
                if self.s3_secret_key.is_empty() {
                    self.s3_secret_key = credentials.s3_secret_key;
                }
            }
            Err(error) => {
                self.sync_warning =
                    Some(t!("settings.sync.load_credentials_failed", error = error));
            }
        }
        cx.notify();
    }

    /// Report the result of a sync action back to the settings view.
    pub fn set_sync_result(&mut self, message: &str, is_error: bool, cx: &mut Context<Self>) {
        self.sync_busy = false;
        self.sync_status = Some((message.to_string(), is_error));
        cx.notify();
    }

    fn sync_field_count(&self) -> usize {
        match self.manager.settings().sync.backend.as_str() {
            "webdav" => 7,
            "s3" => 8,
            _ => 4,
        }
    }

    fn sync_field_label(&self, index: usize) -> &'static str {
        match self.manager.settings().sync.backend.as_str() {
            "webdav" => match index {
                0 => t!("settings.sync.field.webdav_url"),
                1 => t!("settings.sync.field.webdav_username"),
                2 => t!("settings.sync.field.webdav_password"),
                3 => t!("settings.sync.field.webdav_token"),
                4 => t!("settings.sync.field.namespace"),
                5 => t!("settings.sync.field.history_limit"),
                _ => t!("settings.sync.field.master_password"),
            },
            "s3" => match index {
                0 => t!("settings.sync.field.s3_endpoint"),
                1 => t!("settings.sync.field.s3_region"),
                2 => "Bucket",
                3 => "Access Key",
                4 => "Secret Key",
                5 => t!("settings.sync.field.namespace"),
                6 => t!("settings.sync.field.history_limit"),
                _ => t!("settings.sync.field.master_password"),
            },
            _ => match index {
                0 => t!("settings.sync.field.local_path"),
                1 => t!("settings.sync.field.namespace"),
                2 => t!("settings.sync.field.history_limit"),
                _ => t!("settings.sync.field.master_password"),
            },
        }
    }

    fn sync_field_placeholder(&self, index: usize) -> &'static str {
        match self.manager.settings().sync.backend.as_str() {
            "webdav" => match index {
                0 => "https://dav.example.com/remote.php/dav",
                1 => "alice",
                2 => t!("settings.sync.placeholder.basic_password"),
                3 => "Bearer Token",
                4 => "tabby",
                5 => "10",
                _ => t!("settings.sync.placeholder.master_password"),
            },
            "s3" => match index {
                0 => t!("settings.sync.placeholder.s3_endpoint"),
                1 => "us-east-1",
                2 => "my-bucket",
                3 => "Access Key ID",
                4 => "Secret Access Key",
                5 => "tabby",
                6 => "10",
                _ => t!("settings.sync.placeholder.master_password"),
            },
            _ => match index {
                0 => "~/TabbySync",
                1 => "tabby",
                2 => "10",
                _ => t!("settings.sync.placeholder.master_password"),
            },
        }
    }

    fn sync_field_is_secret(&self, index: usize) -> bool {
        match self.manager.settings().sync.backend.as_str() {
            "webdav" => matches!(index, 2 | 3 | 6),
            "s3" => matches!(index, 4 | 7),
            _ => index == 3,
        }
    }

    fn sync_field_text(&self, index: usize) -> String {
        match self.manager.settings().sync.backend.as_str() {
            "webdav" => match index {
                0 => self.manager.settings().sync.webdav_url.clone(),
                1 => self.manager.settings().sync.webdav_username.clone(),
                2 => self.webdav_password.clone(),
                3 => self.webdav_token.clone(),
                4 => self.manager.settings().sync.namespace.clone(),
                5 => self.sync_history_limit_input.clone(),
                _ => self.master_password.clone(),
            },
            "s3" => match index {
                0 => self.manager.settings().sync.s3_endpoint.clone(),
                1 => self.manager.settings().sync.s3_region.clone(),
                2 => self.manager.settings().sync.s3_bucket.clone(),
                3 => self.s3_access_key.clone(),
                4 => self.s3_secret_key.clone(),
                5 => self.manager.settings().sync.namespace.clone(),
                6 => self.sync_history_limit_input.clone(),
                _ => self.master_password.clone(),
            },
            _ => match index {
                0 => self.manager.settings().sync.local_path.clone(),
                1 => self.manager.settings().sync.namespace.clone(),
                2 => self.sync_history_limit_input.clone(),
                _ => self.master_password.clone(),
            },
        }
    }

    fn sync_field_mut(&mut self, index: usize) -> Option<&mut String> {
        let backend = self.manager.settings().sync.backend.clone();
        match backend.as_str() {
            "webdav" => match index {
                0 => Some(&mut self.manager.settings_mut().sync.webdav_url),
                1 => Some(&mut self.manager.settings_mut().sync.webdav_username),
                2 => Some(&mut self.webdav_password),
                3 => Some(&mut self.webdav_token),
                4 => Some(&mut self.manager.settings_mut().sync.namespace),
                5 => Some(&mut self.sync_history_limit_input),
                6 => Some(&mut self.master_password),
                _ => None,
            },
            "s3" => match index {
                0 => Some(&mut self.manager.settings_mut().sync.s3_endpoint),
                1 => Some(&mut self.manager.settings_mut().sync.s3_region),
                2 => Some(&mut self.manager.settings_mut().sync.s3_bucket),
                3 => Some(&mut self.s3_access_key),
                4 => Some(&mut self.s3_secret_key),
                5 => Some(&mut self.manager.settings_mut().sync.namespace),
                6 => Some(&mut self.sync_history_limit_input),
                7 => Some(&mut self.master_password),
                _ => None,
            },
            _ => match index {
                0 => Some(&mut self.manager.settings_mut().sync.local_path),
                1 => Some(&mut self.manager.settings_mut().sync.namespace),
                2 => Some(&mut self.sync_history_limit_input),
                3 => Some(&mut self.master_password),
                _ => None,
            },
        }
    }

    fn sync_history_field_index(&self) -> usize {
        match self.manager.settings().sync.backend.as_str() {
            "webdav" => 5,
            "s3" => 6,
            _ => 2,
        }
    }

    fn handle_account_form_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Some(form) = self.account_form.as_ref() else {
            return;
        };
        let count = form.field_count();
        let focused = form.focused.min(count - 1);
        match event.keystroke.key.as_str() {
            "escape" => {
                self.account_form = None;
                self.ime_marked_range = None;
                cx.notify();
                return;
            }
            "enter" => {
                self.save_account_form(cx);
                return;
            }
            "tab" => {
                let delta = if event.keystroke.modifiers.shift {
                    count as isize - 1
                } else {
                    1
                };
                self.ime_marked_range = None;
                if let Some(form) = self.account_form.as_mut() {
                    form.focused = ((focused as isize + delta) % count as isize) as usize;
                    form.error = None;
                }
                cx.notify();
                return;
            }
            "up" => {
                self.ime_marked_range = None;
                if let Some(form) = self.account_form.as_mut() {
                    form.focused = (focused + count - 1) % count;
                    form.error = None;
                }
                cx.notify();
                return;
            }
            "down" => {
                self.ime_marked_range = None;
                if let Some(form) = self.account_form.as_mut() {
                    form.focused = (focused + 1) % count;
                    form.error = None;
                }
                cx.notify();
                return;
            }
            "left" | "right" => {
                if focused == 2 {
                    self.toggle_account_auth_type(cx);
                }
                return;
            }
            "backspace" => {
                if focused != 2 {
                    self.ime_marked_range = None;
                    if let Some(form) = self.account_form.as_mut() {
                        if let Some(field) = form.field_mut(focused) {
                            field.pop();
                        }
                        form.error = None;
                    }
                    cx.notify();
                }
                return;
            }
            _ => {}
        }
        if focused == 2 {
            return;
        }
        if event.keystroke.modifiers.platform || event.keystroke.modifiers.control {
            return;
        }
        let Some(text) = event.keystroke.key_char.as_ref() else {
            return;
        };
        if text.is_empty() || text.chars().any(|c| c.is_control()) {
            return;
        }
        if let Some(form) = self.account_form.as_mut() {
            if let Some(field) = form.field_mut(focused) {
                field.push_str(text);
            }
            form.error = None;
        }
        cx.notify();
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.open_dropdown.is_some() {
            if event.keystroke.key == "escape" {
                self.open_dropdown = None;
                cx.notify();
            }
            return;
        }
        if self.active_section == SettingsSection::Accounts {
            if self.account_form.is_some() {
                self.handle_account_form_key_down(event, cx);
            } else if !self.account_vault.is_unlocked() {
                self.handle_vault_unlock_key_down(event, cx);
            }
            return;
        }
        if self.active_section != SettingsSection::Sync {
            return;
        }
        let count = self.sync_field_count();
        if count == 0 {
            return;
        }
        match event.keystroke.key.as_str() {
            "tab" => {
                self.ime_marked_range = None;
                let delta = if event.keystroke.modifiers.shift {
                    count as isize - 1
                } else {
                    1
                };
                self.sync_focused =
                    ((self.sync_focused as isize + delta) % count as isize) as usize;
                cx.notify();
                return;
            }
            "up" => {
                self.ime_marked_range = None;
                self.sync_focused = (self.sync_focused + count - 1) % count;
                cx.notify();
                return;
            }
            "down" => {
                self.ime_marked_range = None;
                self.sync_focused = (self.sync_focused + 1) % count;
                cx.notify();
                return;
            }
            "backspace" => {
                self.ime_marked_range = None;
                let index = self.sync_focused.min(count - 1);
                if let Some(field) = self.sync_field_mut(index) {
                    field.pop();
                }
                self.after_sync_field_edit(index, cx);
                return;
            }
            _ => {}
        }
        if event.keystroke.modifiers.platform || event.keystroke.modifiers.control {
            return;
        }
        let Some(text) = event.keystroke.key_char.as_ref() else {
            return;
        };
        if text.is_empty() || text.chars().any(|c| c.is_control()) {
            return;
        }
        let index = self.sync_focused.min(count - 1);
        let history_index = self.sync_history_field_index();
        if index == history_index && !text.chars().all(|c| c.is_ascii_digit()) {
            return;
        }
        if let Some(field) = self.sync_field_mut(index) {
            field.push_str(text);
        }
        self.after_sync_field_edit(index, cx);
    }

    fn after_sync_field_edit(&mut self, index: usize, cx: &mut Context<Self>) {
        if index == self.sync_history_field_index() {
            if let Ok(limit) = self.sync_history_limit_input.trim().parse::<usize>() {
                if limit > 0 {
                    self.manager.settings_mut().sync.history_limit = limit;
                }
            }
        }
        self.sync_status = None;
        self.persist(cx);
    }

    fn emit_sync_request(&mut self, action: SyncAction, cx: &mut Context<Self>) {
        if self.sync_busy {
            return;
        }
        if index_check_history(&self.sync_history_limit_input).is_err() {
            self.sync_status = Some((
                t!("settings.sync.error.history_limit_invalid").to_string(),
                true,
            ));
            cx.notify();
            return;
        }
        if self.master_password.is_empty() {
            if let Some(password) = self.account_vault.master_password() {
                self.master_password = password.to_string();
            }
        }
        let credentials = SyncCredentials {
            webdav_password: self.webdav_password.clone(),
            webdav_token: self.webdav_token.clone(),
            s3_access_key: self.s3_access_key.clone(),
            s3_secret_key: self.s3_secret_key.clone(),
            master_password: self.master_password.clone(),
        };
        match sync_service::save_stored_credentials(&credentials) {
            Ok(used_file_fallback) => {
                self.sync_warning = if used_file_fallback {
                    Some(t!("settings.sync.warning.keychain_fallback").to_string())
                } else {
                    None
                };
            }
            Err(error) => {
                self.sync_warning = Some(t!(
                    "settings.sync.warning.save_credentials_failed",
                    error = error
                ));
            }
        }
        self.persist(cx);
        self.sync_busy = true;
        self.sync_status = Some((
            match action {
                SyncAction::TestConnection => t!("settings.sync.status.testing"),
                SyncAction::SyncNow => t!("settings.sync.status.syncing"),
                SyncAction::Restore => t!("settings.sync.status.restoring"),
            }
            .to_string(),
            false,
        ));
        cx.emit(SettingsEvent::Sync(Box::new(SettingsSyncRequest {
            action,
            settings: self.manager.settings().sync.clone(),
            credentials,
        })));
        cx.notify();
    }

    fn render_sync(&mut self, window: &Window, cx: &mut Context<Self>) -> impl gpui_kit::IntoElement {
        let palette = self.palette;
        let backend = self.manager.settings().sync.backend.clone();
        let enabled = self.manager.settings().sync.enabled;
        let auto_sync = self.manager.settings().sync.auto_sync;
        let s3_path_style = self.manager.settings().sync.s3_path_style;
        let field_count = self.sync_field_count();
        let focused = self.sync_focused.min(field_count.saturating_sub(1));
        let busy = self.sync_busy;
        let view_focused = self.focus_handle.is_focused(window);

        let backend_button = |value: &'static str, label: &'static str| {
            let active = backend == value;
            div()
                .id(SharedString::new(format!("sync-backend-{value}")))
                .px(px(10.0))
                .py(px(5.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .bg(if active {
                    palette.accent
                } else {
                    palette.button
                })
                .text_color(if active {
                    palette.on_accent
                } else {
                    palette.text
                })
                .text_sm()
                .hover(|style| style.bg(palette.accent_hover))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.manager.settings_mut().sync.backend = value.to_string();
                    this.sync_focused = 0;
                    this.sync_status = None;
                    this.persist(cx);
                }))
        };

        let ime_marked_range = self.ime_marked_range.clone();
        let ime_focus_handle = self.focus_handle.clone();
        let fields = (0..field_count).map(|index| {
            let label = self.sync_field_label(index);
            let value = self.sync_field_text(index);
            let placeholder = self.sync_field_placeholder(index);
            let is_secret = self.sync_field_is_secret(index);
            let is_focused = index == focused;
            let masked = if is_secret && !value.is_empty() {
                "•".repeat(value.chars().count().min(16))
            } else {
                value.clone()
            };
            let is_empty = masked.is_empty();
            let display = if is_empty {
                placeholder.to_string()
            } else {
                masked
            };
            let text_color = if is_empty {
                palette.text_dim
            } else {
                palette.text
            };
            let show_caret = is_focused && view_focused;
            let masked_secret = is_secret && !value.is_empty();
            let marked = if show_caret && !masked_secret {
                ime_marked_range.clone()
            } else {
                None
            };
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(div().text_color(palette.text_muted).text_xs().child(label))
                .child(
                    div()
                        .id(SharedString::new(format!("sync-field-{index}")))
                        .relative()
                        .w_full()
                        .px(px(8.0))
                        .py(px(5.0))
                        .bg(palette.surface)
                        .rounded(px(4.0))
                        .border_1()
                        .border_color(if is_focused {
                            palette.accent
                        } else {
                            palette.border
                        })
                        .text_color(text_color)
                        .text_sm()
                        .cursor_text()
                        .child(crate::ui::input_text(
                            display,
                            is_empty,
                            show_caret,
                            marked,
                            ("sync-field-caret", index),
                            palette.text,
                        ))
                        .children(show_caret.then(|| {
                            crate::ui::ime_input_handler(cx.entity(), ime_focus_handle.clone())
                        }))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.sync_focused = index;
                            cx.notify();
                        })),
                )
        });

        let action_button = |action: SyncAction, label: &'static str, id: &'static str| {
            let enabled_style = !busy;
            div()
                .id(id)
                .px(px(12.0))
                .py(px(6.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .bg(if enabled_style {
                    palette.accent
                } else {
                    palette.border
                })
                .text_color(palette.on_accent)
                .text_sm()
                .hover(move |style| {
                    if enabled_style {
                        style.bg(palette.accent_hover)
                    } else {
                        style
                    }
                })
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.emit_sync_request(action, cx);
                }))
        };

        let status_view = self.sync_status.as_ref().map(|(message, is_error)| {
            let color = if *is_error {
                palette.error
            } else {
                palette.success
            };
            let message = message.clone();
            div()
                .text_color(color)
                .text_sm()
                .child(message)
                .into_any_element()
        });

        let warning_view = self.sync_warning.as_ref().map(|warning| {
            let warning = warning.clone();
            div()
                .text_color(palette.warning)
                .text_xs()
                .child(warning)
                .into_any_element()
        });

        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(self.section_title(t!("settings.sync.title")))
            .child(
                div()
                    .text_color(palette.text_muted)
                    .text_xs()
                    .child(t!("settings.sync.hint")),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(6.0))
                    .child(backend_button("webdav", "WebDAV"))
                    .child(backend_button("s3", t!("settings.sync.backend.s3")))
                    .child(backend_button("local", t!("settings.sync.backend.local"))),
            )
            .child(div().flex().flex_col().gap(px(8.0)).children(fields))
            .children(if backend == "s3" {
                Some(self.toggle_row(
                    t!("settings.sync.s3_path_style"),
                    s3_path_style,
                    cx.listener(move |this, _, _, cx| {
                        this.manager.settings_mut().sync.s3_path_style =
                            !this.manager.settings().sync.s3_path_style;
                        this.persist(cx);
                    }),
                ))
            } else {
                None
            })
            .child(self.toggle_row(
                t!("settings.sync.enable"),
                enabled,
                cx.listener(move |this, _, _, cx| {
                    this.manager.settings_mut().sync.enabled =
                        !this.manager.settings().sync.enabled;
                    this.persist(cx);
                }),
            ))
            .child(self.toggle_row(
                t!("settings.sync.auto_sync"),
                auto_sync,
                cx.listener(move |this, _, _, cx| {
                    this.manager.settings_mut().sync.auto_sync =
                        !this.manager.settings().sync.auto_sync;
                    this.persist(cx);
                }),
            ))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(action_button(
                        SyncAction::TestConnection,
                        t!("settings.sync.action.test"),
                        "sync-test-connection",
                    ))
                    .child(action_button(
                        SyncAction::SyncNow,
                        t!("settings.sync.action.sync_now"),
                        "sync-now",
                    ))
                    .child(action_button(
                        SyncAction::Restore,
                        t!("settings.sync.action.restore"),
                        "sync-restore",
                    ))
                    .child(if busy {
                        div()
                            .text_color(palette.accent_text)
                            .text_xs()
                            .child(t!("settings.sync.busy"))
                            .into_any_element()
                    } else {
                        div().into_any_element()
                    }),
            )
            .children(status_view)
            .children(warning_view)
            .child(
                div()
                    .text_color(palette.text_dim)
                    .text_xs()
                    .child(t!("settings.sync.footer_note")),
            )
    }

    fn close_dropdown(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.open_dropdown = None;
        cx.notify();
    }

    fn render_dropdown_menu(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if self
            .open_dropdown
            .is_some_and(|_| !self.focus_handle.is_focused(window))
        {
            self.open_dropdown = None;
        }
        let Some(state) = self.open_dropdown else {
            return div().into_any_element();
        };
        match state.id {
            "theme-select" => {
                let current = self.manager.settings().appearance.theme.clone();
                let values = ["dark", "light", "high-contrast"];
                let options = values
                    .iter()
                    .map(|value| (theme_label(value).to_string(), current == *value))
                    .collect();
                crate::ui::render_dropdown(
                    cx,
                    state,
                    180.0,
                    options,
                    move |this, index, _window, cx| {
                        this.manager.settings_mut().appearance.theme = values[index].to_string();
                        this.open_dropdown = None;
                        this.persist(cx);
                    },
                    Self::close_dropdown,
                )
            }
            "tab-position-select" => {
                let current = self.manager.settings().appearance.tab_position.clone();
                let values = ["top", "bottom", "left", "right"];
                let options = values
                    .iter()
                    .map(|value| (tab_position_label(value).to_string(), current == *value))
                    .collect();
                crate::ui::render_dropdown(
                    cx,
                    state,
                    180.0,
                    options,
                    move |this, index, _window, cx| {
                        this.manager.settings_mut().appearance.tab_position =
                            values[index].to_string();
                        this.open_dropdown = None;
                        this.persist(cx);
                    },
                    Self::close_dropdown,
                )
            }
            "font-family-select" => {
                let current = self.manager.settings().terminal.font_family.clone();
                let values = ["Monospace", "Menlo", "Monaco", "Courier New"];
                let options = values
                    .iter()
                    .map(|value| (value.to_string(), current == *value))
                    .collect();
                crate::ui::render_dropdown(
                    cx,
                    state,
                    200.0,
                    options,
                    move |this, index, _window, cx| {
                        this.manager.settings_mut().terminal.font_family =
                            values[index].to_string();
                        this.open_dropdown = None;
                        this.persist(cx);
                    },
                    Self::close_dropdown,
                )
            }
            "cursor-shape-select" => {
                let current = self.manager.settings().terminal.cursor_shape.clone();
                let values = ["block", "underline", "bar"];
                let options = values
                    .iter()
                    .map(|value| (cursor_shape_label(value).to_string(), current == *value))
                    .collect();
                crate::ui::render_dropdown(
                    cx,
                    state,
                    180.0,
                    options,
                    move |this, index, _window, cx| {
                        this.manager.settings_mut().terminal.cursor_shape =
                            values[index].to_string();
                        this.open_dropdown = None;
                        this.persist(cx);
                    },
                    Self::close_dropdown,
                )
            }
            "color-scheme-select" => {
                let current = self.manager.settings().terminal.color_scheme.clone();
                let values = ["default", "monokai", "dracula", "solarized-dark"];
                let options = values
                    .iter()
                    .map(|value| (color_scheme_label(value).to_string(), current == *value))
                    .collect();
                crate::ui::render_dropdown(
                    cx,
                    state,
                    200.0,
                    options,
                    move |this, index, _window, cx| {
                        this.manager.settings_mut().terminal.color_scheme =
                            values[index].to_string();
                        this.open_dropdown = None;
                        this.persist(cx);
                    },
                    Self::close_dropdown,
                )
            }
            "language-select" => {
                let current = self.manager.settings().general.language.clone();
                let languages = i18n::available_languages();
                let options = languages
                    .iter()
                    .map(|(code, label)| (label.to_string(), current == *code))
                    .collect();
                crate::ui::render_dropdown(
                    cx,
                    state,
                    160.0,
                    options,
                    move |this, index, _window, cx| {
                        this.manager.settings_mut().general.language =
                            languages[index].0.to_string();
                        this.open_dropdown = None;
                        this.persist(cx);
                    },
                    Self::close_dropdown,
                )
            }
            "account-auth-type-select" => {
                let selected = self
                    .account_form
                    .as_ref()
                    .map(|form| form.auth_type)
                    .unwrap_or(AccountAuthType::Password);
                let options = vec![
                    (
                        t!("settings.auth.password").to_string(),
                        selected == AccountAuthType::Password,
                    ),
                    (
                        t!("settings.auth.private_key").to_string(),
                        selected == AccountAuthType::PrivateKey,
                    ),
                ];
                crate::ui::render_dropdown(
                    cx,
                    state,
                    180.0,
                    options,
                    |this, index, _window, cx| {
                        let next = if index == 0 {
                            AccountAuthType::Password
                        } else {
                            AccountAuthType::PrivateKey
                        };
                        if let Some(form) = this.account_form.as_mut() {
                            if form.auth_type != next {
                                form.auth_type = next;
                                // Password and key passphrase are different credentials;
                                // do not carry one over when switching auth type.
                                form.secret.clear();
                                let count = form.field_count();
                                if form.focused >= count {
                                    form.focused = count - 1;
                                }
                                form.error = None;
                            }
                        }
                        this.open_dropdown = None;
                        cx.notify();
                    },
                    Self::close_dropdown,
                )
            }
            _ => div().into_any_element(),
        }
    }

    fn section_title(&self, title: &str) -> impl gpui_kit::IntoElement {
        div()
            .text_color(self.palette.text_strong)
            .text_lg()
            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
            .child(title.to_string())
    }

    fn row(&self, label: &str, value: impl gpui_kit::IntoElement) -> impl gpui_kit::IntoElement {
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_color(self.palette.text_secondary)
                    .text_sm()
                    .child(label.to_string()),
            )
            .child(value)
    }

    fn toggle_row(
        &self,
        label: &str,
        enabled: bool,
        listener: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> impl gpui_kit::IntoElement {
        let palette = self.palette;
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_color(palette.text_secondary)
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
                    .bg(if enabled {
                        palette.accent
                    } else {
                        palette.border
                    })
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
                            .bg(palette.on_accent),
                    )
            })
    }

    fn stepper_row(
        &self,
        label: &str,
        value: String,
        dec_id: &'static str,
        inc_id: &'static str,
        on_dec: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
        on_inc: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> impl gpui_kit::IntoElement {
        let palette = self.palette;
        let step_button =
            |id: &'static str,
             glyph: &'static str,
             listener: Box<dyn Fn(&gpui_kit::ClickEvent, &mut Window, &mut App)>| {
                div()
                    .id(id)
                    .w(px(24.0))
                    .h(px(24.0))
                    .rounded(px(4.0))
                    .bg(palette.button)
                    .text_color(palette.text)
                    .text_sm()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|style| style.bg(palette.hover))
                    .on_click(listener)
                    .child(glyph)
            };
        self.row(
            label,
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(step_button(dec_id, "−", Box::new(on_dec)))
                .child(
                    div()
                        .min_w(px(56.0))
                        .text_center()
                        .text_color(palette.text_secondary)
                        .text_sm()
                        .child(value),
                )
                .child(step_button(inc_id, "+", Box::new(on_inc))),
        )
    }

    /// Render a select control box (value + chevron). Clicking it opens a dropdown.
    fn select_box(
        &self,
        id: &'static str,
        value: impl Into<SharedString>,
        open: bool,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        let palette = self.palette;
        div()
            .id(id)
            .min_w(px(150.0))
            .px(px(8.0))
            .py(px(4.0))
            .bg(palette.surface)
            .rounded(px(4.0))
            .border_1()
            .border_color(if open { palette.accent } else { palette.border })
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .text_color(palette.text_secondary)
            .text_sm()
            .cursor_pointer()
            .child(value.into())
            .child(div().text_color(palette.text_muted).child("▾"))
    }
}

fn theme_label(value: &str) -> &'static str {
    match value {
        "light" => t!("settings.label.theme.light"),
        "high-contrast" => t!("settings.label.theme.high_contrast"),
        _ => t!("settings.label.theme.dark"),
    }
}

fn tab_position_label(value: &str) -> &'static str {
    match value {
        "bottom" => t!("settings.label.tab_position.bottom"),
        "left" => t!("settings.label.tab_position.left"),
        "right" => t!("settings.label.tab_position.right"),
        _ => t!("settings.label.tab_position.top"),
    }
}

fn cursor_shape_label(value: &str) -> &'static str {
    match value {
        "underline" => t!("settings.label.cursor_shape.underline"),
        "bar" => t!("settings.label.cursor_shape.bar"),
        _ => t!("settings.label.cursor_shape.block"),
    }
}

fn color_scheme_label(value: &str) -> &str {
    match value {
        "monokai" => "Monokai",
        "dracula" => "Dracula",
        "solarized-dark" => "Solarized Dark",
        _ => "Default",
    }
}

fn index_check_history(value: &str) -> Result<usize, ()> {
    value
        .trim()
        .parse::<usize>()
        .ok()
        .filter(|limit| *limit > 0)
        .ok_or(())
}

impl EntityInputHandler for SettingsView {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let text = self.ime_active_text(window)?;
        crate::ui::ime_text_for_range(&text, range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let text = self.ime_active_text(window)?;
        Some(crate::ui::ime_selected_text_range(&text))
    }

    fn marked_text_range(
        &self,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        let text = self.ime_active_text(window)?;
        crate::ui::ime_marked_text_range(&text, &self.ime_marked_range)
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
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let text = self.ime_active_text(window)?;
        Some(crate::ui::text_len_utf16(&text))
    }
}

impl Focusable for SettingsView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EventEmitter<SettingsEvent> for SettingsView {}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl gpui_kit::IntoElement {
        let palette = self.palette;
        div()
            .relative()
            .size_full()
            .flex()
            .flex_row()
            .bg(palette.background)
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .child(self.render_sidebar(cx))
            .child(
                div()
                    .id("settings-content")
                    .flex_1()
                    .flex_col()
                    .p(px(20.0))
                    .gap(px(16.0))
                    .overflow_y_scroll()
                    .child(match self.active_section {
                        SettingsSection::Appearance => {
                            self.render_appearance(cx).into_any_element()
                        }
                        SettingsSection::Terminal => self.render_terminal(cx).into_any_element(),
                        SettingsSection::Ssh => self.render_ssh(cx).into_any_element(),
                        SettingsSection::Accounts => {
                            self.render_accounts(window, cx).into_any_element()
                        }
                        SettingsSection::Sync => self.render_sync(window, cx).into_any_element(),
                        SettingsSection::General => self.render_general(cx).into_any_element(),
                    }),
            )
            .child(self.render_dropdown_menu(window, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_account_form_fields_switch_with_auth_type() {
        let mut form = AccountForm::new();
        assert_eq!(form.field_count(), 4);
        assert_eq!(form.field_text(3), "");
        assert!(form.is_secret(3));

        form.field_mut(3).unwrap().push_str("password");
        assert_eq!(form.field_text(3), "password");

        form.auth_type = form.auth_type.next();
        form.secret.clear();
        assert_eq!(form.field_count(), 5);
        assert!(!form.is_secret(3));
        assert!(form.is_secret(4));
        form.field_mut(3).unwrap().push_str("~/.ssh/id_ed25519");
        form.field_mut(4).unwrap().push_str("passphrase");
        assert_eq!(form.field_text(3), "~/.ssh/id_ed25519");
        assert_eq!(form.field_text(4), "passphrase");
    }
}
