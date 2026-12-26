use gpui_kit::assets::IconName;
use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonVariants},
    combobox::{Combobox, ComboboxEvent, ComboboxState},
    dialog::DialogFooter,
    form::{Field, Form},
    group_box::GroupBox,
    h_flex,
    input::{Input, InputContentType, InputEvent, InputState, Textarea, TextareaState},
    label::Label,
    scroll::ScrollableElement,
    searchable_list::SearchableVec,
    select::{Select, SelectEvent, SelectState},
    sidebar::{Sidebar, SidebarCollapsible, SidebarHeader, SidebarMenu, SidebarMenuItem},
    switch::Switch,
    v_flex, ActiveTheme, Disableable, IndexPath, Sizable, Size, WindowExt,
};
use gpui_kit::{
    div, prelude::*, px, App, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable,
    IntoElement, ParentElement, Render, SharedString, Styled, Subscription, Window,
};
use rabby_core::i18n;
use rabby_core::mcp::parse_rule_lines;
use rabby_core::profile::{Profile, ProfileOptions};
use rabby_core::t;
use rabby_core::{Account, AccountAuthType};
use rabby_settings::{AppSettings, SettingsManager};

use crate::account_service::{self, AccountVault};
use crate::choice::Choice;
use crate::password_ime::{PasswordImeBinding, PasswordImeSwitch};
use crate::sync_service::{self, SyncAction, SyncCredentials};

/// A sync request emitted by the settings view for the app to execute.
#[derive(Debug, Clone)]
pub struct SettingsSyncRequest {
    pub action: SyncAction,
    pub settings: rabby_settings::SyncSettings,
    pub credentials: SyncCredentials,
}

/// Events emitted by the settings view.
#[derive(Debug, Clone)]
pub enum SettingsEvent {
    /// The user asked to leave the settings view.
    Close,
    /// The user requested a sync operation (test / sync / restore).
    Sync(Box<SettingsSyncRequest>),
    /// The MCP bearer token was regenerated and stored in the keychain.
    McpTokenChanged(String),
    /// Saved accounts were added, edited or deleted.
    AccountsChanged,
    /// The master password was changed; remote sync packages must be rekeyed.
    MasterPasswordChanged {
        old_password: String,
        new_password: String,
    },
    /// Any persisted setting changed.
    Changed,
    /// Settings were replaced by a synced copy (applied in the background).
    Synced,
}

/// Which settings section is currently displayed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsSection {
    Appearance,
    Terminal,
    Ssh,
    Accounts,
    Sync,
    Mcp,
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
            SettingsSection::Mcp => t!("settings.section.mcp"),
            SettingsSection::General => t!("settings.section.general"),
        }
    }

    fn icon(&self) -> IconName {
        match self {
            SettingsSection::Appearance => IconName::Sun,
            SettingsSection::Terminal => IconName::Terminal,
            SettingsSection::Ssh => IconName::Shield,
            SettingsSection::Accounts => IconName::Lock,
            SettingsSection::Sync => IconName::Cloud,
            SettingsSection::Mcp => IconName::Bot,
            SettingsSection::General => IconName::Settings,
        }
    }
}

type StringSelect = SelectState<Vec<Choice<String>>>;
type AlgorithmList = SearchableVec<Choice<String>>;
type AlgorithmCombobox = ComboboxState<AlgorithmList>;

/// Selectable SSH algorithm names, roughly ordered from modern to legacy.
const SSH_KEX_ALGORITHMS: &[&str] = &[
    "curve25519-sha256",
    "curve25519-sha256@libssh.org",
    "diffie-hellman-group16-sha512",
    "diffie-hellman-group14-sha256",
    "ecdh-sha2-nistp256",
    "ecdh-sha2-nistp384",
    "ecdh-sha2-nistp521",
    "diffie-hellman-group14-sha1",
    "diffie-hellman-group1-sha1",
];

const SSH_CIPHERS: &[&str] = &[
    "chacha20-poly1305@openssh.com",
    "aes256-gcm@openssh.com",
    "aes256-ctr",
    "aes192-ctr",
    "aes128-ctr",
    "aes256-cbc",
    "aes192-cbc",
    "aes128-cbc",
    "3des-cbc",
];

const SSH_MAC_ALGORITHMS: &[&str] = &[
    "hmac-sha2-512-etm@openssh.com",
    "hmac-sha2-256-etm@openssh.com",
    "hmac-sha2-512",
    "hmac-sha2-256",
    "hmac-sha1-etm@openssh.com",
    "hmac-sha1",
];

const SSH_HOST_KEY_ALGORITHMS: &[&str] = &[
    "ssh-ed25519",
    "rsa-sha2-512",
    "rsa-sha2-256",
    "ecdsa-sha2-nistp256",
    "ecdsa-sha2-nistp384",
    "ecdsa-sha2-nistp521",
    "ssh-rsa",
    "ssh-dss",
    "sk-ssh-ed25519@openssh.com",
    "sk-ecdsa-sha2-nistp256@openssh.com",
];

/// Build selectable algorithm choices, keeping any configured values that are
/// not in the built-in candidate list so they remain visible and editable.
fn algorithm_choices(candidates: &[&str], selected: &[String]) -> Vec<Choice<String>> {
    let mut values: Vec<String> = candidates.iter().map(|s| s.to_string()).collect();
    for value in selected {
        if !values.contains(value) {
            values.push(value.clone());
        }
    }
    values
        .into_iter()
        .map(|value| Choice::new(value.clone(), value))
        .collect()
}

fn algorithm_selected_indices(options: &[Choice<String>], selected: &[String]) -> Vec<IndexPath> {
    selected
        .iter()
        .filter_map(|value| {
            options
                .iter()
                .position(|choice| &choice.value == value)
                .map(|row| IndexPath::default().row(row))
        })
        .collect()
}

fn select_options(values: Vec<(String, String)>) -> Vec<Choice<String>> {
    values
        .into_iter()
        .map(|(value, label)| Choice::new(label, value))
        .collect()
}

fn selected_row(options: &[Choice<String>], value: &str) -> Option<IndexPath> {
    options
        .iter()
        .position(|choice| choice.value == value)
        .map(|row| IndexPath::default().row(row))
}

fn select_index_for(options: &[&str], value: &str) -> Option<IndexPath> {
    options
        .iter()
        .position(|option| *option == value)
        .map(|row| IndexPath::default().row(row))
}

type SettingsChangeCallback = Box<dyn Fn(&AppSettings) + 'static>;

/// The settings view (T-C03 / FR-CF02).
///
/// Provides a sectioned settings UI bound to [`AppSettings`], persisted
/// through [`SettingsManager`].
pub struct SettingsView {
    manager: SettingsManager,
    active_section: SettingsSection,
    focus_handle: FocusHandle,
    /// Callback invoked after any change is persisted.
    on_change: Option<SettingsChangeCallback>,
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
    /// Backend credentials last loaded from or persisted to the keychain.
    sync_saved_credentials: Option<sync_service::StoredSyncCredentials>,
    /// Last test/sync status shown in the sync section.
    sync_status: Option<(String, bool)>,
    /// Whether a sync operation is currently running.
    sync_busy: bool,
    /// Security warning (e.g. keychain fallback to file).
    sync_warning: Option<String>,
    /// Sync form fields, one input per possible backend field.
    sync_inputs: Vec<Entity<InputState>>,
    /// Whether each sync input currently holds a secret value (drives the IME lock).
    sync_secret_switches: Vec<PasswordImeSwitch>,
    loading_sync_fields: bool,
    /// Master password confirmation input for resetting local data.
    reset_password_input: Entity<InputState>,
    reset_error: Option<String>,
    /// Select controls for the simple preference rows.
    theme_select: Entity<StringSelect>,
    tab_position_select: Entity<StringSelect>,
    font_family_select: Entity<StringSelect>,
    cursor_shape_select: Entity<StringSelect>,
    color_scheme_select: Entity<StringSelect>,
    language_select: Entity<StringSelect>,
    backend_select: Entity<StringSelect>,
    /// Terminal numeric fields.
    font_size_input: Entity<InputState>,
    line_height_input: Entity<InputState>,
    scrollback_input: Entity<InputState>,
    /// SSH keepalive numeric fields.
    ssh_keepalive_input: Entity<InputState>,
    ssh_inactivity_input: Entity<InputState>,
    /// SSH algorithm preference multi-selects.
    ssh_kex_select: Entity<AlgorithmCombobox>,
    ssh_cipher_select: Entity<AlgorithmCombobox>,
    ssh_mac_select: Entity<AlgorithmCombobox>,
    ssh_host_key_select: Entity<AlgorithmCombobox>,
    /// Encrypted vault holding saved accounts and their passwords.
    account_vault: AccountVault,
    /// Master password input while the account vault is locked.
    vault_password_input: Entity<InputState>,
    /// Inputs for the change-master-password dialog.
    vault_current_password_input: Entity<InputState>,
    vault_new_password_input: Entity<InputState>,
    vault_confirm_password_input: Entity<InputState>,
    vault_rekey_error: Option<String>,
    /// Last account management status message.
    account_status: Option<(String, bool)>,
    /// Account being edited in the account dialog, if any.
    account_editing_id: Option<uuid::Uuid>,
    account_auth_type: AccountAuthType,
    account_error: Option<String>,
    account_name_input: Entity<InputState>,
    account_username_input: Entity<InputState>,
    account_key_path_input: Entity<InputState>,
    account_secret_input: Entity<InputState>,
    account_auth_select: Entity<StringSelect>,
    /// MCP policy select (denylist / allowlist / read_only).
    mcp_policy_select: Entity<StringSelect>,
    /// MCP listen port input.
    mcp_port_input: Entity<InputState>,
    /// MCP bearer token (loaded from keychain; never persisted in settings.yaml).
    mcp_token: String,
    mcp_token_loaded: bool,
    /// Multi-line allow / deny rule editors.
    mcp_allow_input: Entity<TextareaState>,
    mcp_deny_input: Entity<TextareaState>,
    loading_mcp_fields: bool,
    /// Last MCP status shown in the section.
    mcp_status: Option<(String, bool)>,
    /// Whether controls are being refreshed from synced settings.
    loading_controls: bool,
    /// Keeps IME composition off while password inputs are focused (Windows).
    #[allow(dead_code)]
    password_ime: Vec<PasswordImeBinding>,
    _subscriptions: Vec<Subscription>,
}

impl SettingsView {
    pub fn new(window: &mut Window, manager: SettingsManager, cx: &mut Context<Self>) -> Self {
        let history_limit = manager.settings().sync.history_limit.max(1).to_string();
        #[cfg(debug_assertions)]
        let dev_master_password = crate::dev_env::master_password();
        #[cfg(not(debug_assertions))]
        let dev_master_password: Option<String> = None;

        let theme_value = manager.settings().appearance.theme.clone();
        let tab_position_value = manager.settings().appearance.tab_position.clone();
        let font_family_value = manager.settings().terminal.font_family.clone();
        let cursor_shape_value = manager.settings().terminal.cursor_shape.clone();
        let color_scheme_value = manager.settings().terminal.color_scheme.clone();
        let language_value = manager.settings().general.language.clone();
        let backend_value = manager.settings().sync.backend.clone();

        let make_select = |window: &mut Window,
                           cx: &mut Context<Self>,
                           options: Vec<Choice<String>>,
                           selected: Option<IndexPath>| {
            cx.new(|cx| SelectState::new(options, selected, window, cx))
        };

        let theme_options = select_options(vec![
            ("dark".to_string(), theme_label("dark").to_string()),
            ("light".to_string(), theme_label("light").to_string()),
            (
                "high-contrast".to_string(),
                theme_label("high-contrast").to_string(),
            ),
        ]);
        let theme_select = make_select(
            window,
            cx,
            theme_options.clone(),
            selected_row(&theme_options, &theme_value),
        );

        let tab_position_options = select_options(vec![
            ("top".to_string(), tab_position_label("top").to_string()),
            (
                "bottom".to_string(),
                tab_position_label("bottom").to_string(),
            ),
            ("left".to_string(), tab_position_label("left").to_string()),
            ("right".to_string(), tab_position_label("right").to_string()),
        ]);
        let tab_position_select = make_select(
            window,
            cx,
            tab_position_options.clone(),
            selected_row(&tab_position_options, &tab_position_value),
        );

        let font_family_options = select_options(
            ["Monospace", "Menlo", "Monaco", "Courier New"]
                .into_iter()
                .map(|value| (value.to_string(), value.to_string()))
                .collect(),
        );
        let font_family_select = make_select(
            window,
            cx,
            font_family_options.clone(),
            selected_row(&font_family_options, &font_family_value),
        );

        let cursor_shape_options = select_options(vec![
            ("block".to_string(), cursor_shape_label("block").to_string()),
            (
                "underline".to_string(),
                cursor_shape_label("underline").to_string(),
            ),
            ("bar".to_string(), cursor_shape_label("bar").to_string()),
        ]);
        let cursor_shape_select = make_select(
            window,
            cx,
            cursor_shape_options.clone(),
            selected_row(&cursor_shape_options, &cursor_shape_value),
        );

        let color_scheme_options = select_options(vec![
            (
                "default".to_string(),
                color_scheme_label("default").to_string(),
            ),
            (
                "monokai".to_string(),
                color_scheme_label("monokai").to_string(),
            ),
            (
                "dracula".to_string(),
                color_scheme_label("dracula").to_string(),
            ),
            (
                "solarized-dark".to_string(),
                color_scheme_label("solarized-dark").to_string(),
            ),
        ]);
        let color_scheme_select = make_select(
            window,
            cx,
            color_scheme_options.clone(),
            selected_row(&color_scheme_options, &color_scheme_value),
        );

        let language_options = select_options(
            i18n::available_languages()
                .iter()
                .map(|(code, label)| ((*code).to_string(), (*label).to_string()))
                .collect(),
        );
        let language_select = make_select(
            window,
            cx,
            language_options.clone(),
            selected_row(&language_options, &language_value),
        );

        let backend_options = select_options(vec![
            ("webdav".to_string(), "WebDAV".to_string()),
            ("s3".to_string(), t!("settings.sync.backend.s3").to_string()),
            (
                "local".to_string(),
                t!("settings.sync.backend.local").to_string(),
            ),
        ]);
        let backend_select = make_select(
            window,
            cx,
            backend_options.clone(),
            selected_row(&backend_options, &backend_value),
        );

        let font_size_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(format!("{:.0}", manager.settings().terminal.font_size))
        });
        let line_height_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(format!("{:.1}", manager.settings().terminal.line_height))
        });
        let scrollback_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(format!("{}", manager.settings().terminal.scrollback_lines))
        });
        let digits_only = |value: &str, _: &mut App| value.chars().all(|ch| ch.is_ascii_digit());
        let ssh_keepalive_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(format!(
                    "{}",
                    manager.settings().ssh.keepalive_interval_secs
                ))
                .validate(digits_only)
        });
        let ssh_inactivity_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(format!(
                    "{}",
                    manager.settings().ssh.inactivity_timeout_secs
                ))
                .validate(digits_only)
        });
        let mut make_algorithm_select = |candidates: &[&str], selected: &[String]| {
            let options = algorithm_choices(candidates, selected);
            let indices = algorithm_selected_indices(&options, selected);
            cx.new(|cx| {
                ComboboxState::new(SearchableVec::new(options), indices, window, cx).multiple(true)
            })
        };
        let ssh_kex_select =
            make_algorithm_select(SSH_KEX_ALGORITHMS, &manager.settings().ssh.kex_algorithms);
        let ssh_cipher_select =
            make_algorithm_select(SSH_CIPHERS, &manager.settings().ssh.cipher_algorithms);
        let ssh_mac_select =
            make_algorithm_select(SSH_MAC_ALGORITHMS, &manager.settings().ssh.mac_algorithms);
        let ssh_host_key_select = make_algorithm_select(
            SSH_HOST_KEY_ALGORITHMS,
            &manager.settings().ssh.host_key_algorithms,
        );

        let mut sync_inputs = Vec::new();
        let mut sync_secret_switches = Vec::new();
        for _ in 0..8 {
            sync_inputs.push(cx.new(|cx| InputState::new(window, cx)));
            sync_secret_switches.push(PasswordImeSwitch::new(false));
        }

        let vault_password_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("settings.accounts.placeholder.master_password"))
                .masked(true)
        });
        let vault_current_password_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("settings.accounts.placeholder.current_master_password"))
                .masked(true)
        });
        let vault_new_password_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("settings.accounts.placeholder.new_master_password"))
                .masked(true)
        });
        let vault_confirm_password_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("settings.accounts.placeholder.confirm_master_password"))
                .masked(true)
        });
        let reset_password_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("settings.accounts.placeholder.master_password"))
                .masked(true)
        });

        let account_name_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t!("settings.account.placeholder.name"))
        });
        let account_username_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t!("settings.account.placeholder.username"))
        });
        let account_key_path_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("~/.ssh/id_ed25519"));
        let account_secret_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("settings.account.placeholder.password"))
                .masked(true)
        });
        let account_auth_options = select_options(vec![
            (
                "password".to_string(),
                t!("settings.auth.password").to_string(),
            ),
            (
                "private_key".to_string(),
                t!("settings.auth.private_key").to_string(),
            ),
        ]);
        let account_auth_select = make_select(
            window,
            cx,
            account_auth_options.clone(),
            selected_row(&account_auth_options, "password"),
        );

        let mcp_policy_value = manager.settings().mcp.policy.clone();
        let mcp_policy_options = select_options(vec![
            (
                "denylist".to_string(),
                t!("settings.mcp.policy.denylist").to_string(),
            ),
            (
                "allowlist".to_string(),
                t!("settings.mcp.policy.allowlist").to_string(),
            ),
            (
                "read_only".to_string(),
                t!("settings.mcp.policy.read_only").to_string(),
            ),
        ]);
        let mcp_policy_select = make_select(
            window,
            cx,
            mcp_policy_options.clone(),
            selected_row(&mcp_policy_options, &mcp_policy_value),
        );
        let mcp_port_input = cx.new(|cx| {
            InputState::new(window, cx).default_value(format!("{}", manager.settings().mcp.port))
        });
        let mcp_allow_text = manager.settings().mcp.allow.join("\n");
        let mcp_deny_text = manager.settings().mcp.deny.join("\n");
        let mcp_allow_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(5)
                .placeholder(t!("settings.mcp.allow_placeholder"))
                .default_value(mcp_allow_text)
        });
        let mcp_deny_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(5)
                .placeholder(t!("settings.mcp.deny_placeholder"))
                .default_value(mcp_deny_text)
        });

        let mut view = Self {
            manager,
            active_section: SettingsSection::Appearance,
            focus_handle: cx.focus_handle(),
            on_change: None,
            webdav_password: String::new(),
            webdav_token: String::new(),
            s3_access_key: String::new(),
            s3_secret_key: String::new(),
            master_password: dev_master_password.clone().unwrap_or_default(),
            sync_history_limit_input: history_limit,
            sync_credentials_loaded: false,
            sync_saved_credentials: None,
            sync_status: None,
            sync_busy: false,
            sync_warning: None,
            sync_inputs,
            sync_secret_switches,
            loading_sync_fields: false,
            reset_password_input,
            reset_error: None,
            theme_select,
            tab_position_select,
            font_family_select,
            cursor_shape_select,
            color_scheme_select,
            language_select,
            backend_select,
            font_size_input,
            line_height_input,
            scrollback_input,
            ssh_keepalive_input,
            ssh_inactivity_input,
            ssh_kex_select,
            ssh_cipher_select,
            ssh_mac_select,
            ssh_host_key_select,
            account_vault: AccountVault::new(account_service::default_vault_path()),
            vault_password_input,
            vault_current_password_input,
            vault_new_password_input,
            vault_confirm_password_input,
            vault_rekey_error: None,
            account_status: None,
            account_editing_id: None,
            account_auth_type: AccountAuthType::Password,
            account_error: None,
            account_name_input,
            account_username_input,
            account_key_path_input,
            account_secret_input,
            account_auth_select,
            mcp_policy_select,
            mcp_port_input,
            mcp_token: String::new(),
            mcp_token_loaded: false,
            mcp_allow_input,
            mcp_deny_input,
            loading_mcp_fields: false,
            mcp_status: None,
            loading_controls: false,
            password_ime: Vec::new(),
            _subscriptions: Vec::new(),
        };

        let vault_ime = PasswordImeBinding::bind(&view.vault_password_input, window, cx);
        let vault_current_ime =
            PasswordImeBinding::bind(&view.vault_current_password_input, window, cx);
        let vault_new_ime = PasswordImeBinding::bind(&view.vault_new_password_input, window, cx);
        let vault_confirm_ime =
            PasswordImeBinding::bind(&view.vault_confirm_password_input, window, cx);
        let reset_ime = PasswordImeBinding::bind(&view.reset_password_input, window, cx);
        let secret_ime = PasswordImeBinding::bind(&view.account_secret_input, window, cx);
        let mut password_ime = vec![
            vault_ime,
            vault_current_ime,
            vault_new_ime,
            vault_confirm_ime,
            reset_ime,
            secret_ime,
        ];
        for (input, switch) in view.sync_inputs.iter().zip(&view.sync_secret_switches) {
            password_ime.push(PasswordImeBinding::bind_with_switch(
                input,
                window,
                cx,
                switch.clone(),
            ));
        }
        view.password_ime = password_ime;

        if let Some(password) = dev_master_password.clone() {
            if view.account_vault.file_exists() {
                if let Err(error) = view.account_vault.unlock(&password) {
                    tracing::warn!("开发模式主密码无法解锁账号保险箱: {error:#}");
                }
            } else {
                view.vault_password_input.update(cx, |state, cx| {
                    state.set_value(password, window, cx);
                });
            }
        }

        let mut subscriptions = Vec::new();

        subscriptions.push(cx.subscribe_in(
            &view.theme_select,
            window,
            |this, select, event: &SelectEvent<Vec<Choice<String>>>, _window, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    if select.read(cx).selected_value().is_some() {
                        this.manager.settings_mut().appearance.theme = value.clone();
                        this.persist(cx);
                    }
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &view.tab_position_select,
            window,
            |this, _select, event: &SelectEvent<Vec<Choice<String>>>, _window, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    this.manager.settings_mut().appearance.tab_position = value.clone();
                    this.persist(cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &view.font_family_select,
            window,
            |this, _select, event: &SelectEvent<Vec<Choice<String>>>, _window, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    this.manager.settings_mut().terminal.font_family = value.clone();
                    this.persist(cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &view.cursor_shape_select,
            window,
            |this, _select, event: &SelectEvent<Vec<Choice<String>>>, _window, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    this.manager.settings_mut().terminal.cursor_shape = value.clone();
                    this.persist(cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &view.color_scheme_select,
            window,
            |this, _select, event: &SelectEvent<Vec<Choice<String>>>, _window, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    this.manager.settings_mut().terminal.color_scheme = value.clone();
                    this.persist(cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &view.language_select,
            window,
            |this, _select, event: &SelectEvent<Vec<Choice<String>>>, _window, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    this.manager.settings_mut().general.language = value.clone();
                    this.persist(cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &view.backend_select,
            window,
            |this, _select, event: &SelectEvent<Vec<Choice<String>>>, window, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    this.manager.settings_mut().sync.backend = value.clone();
                    this.sync_status = None;
                    this.load_sync_fields(window, cx);
                    this.persist(cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &view.font_size_input,
            window,
            |this, input, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) && !this.loading_controls {
                    if let Ok(value) = input.read(cx).value().trim().parse::<f32>() {
                        let value = value.clamp(8.0, 32.0);
                        if (this.manager.settings().terminal.font_size - value).abs() > f32::EPSILON
                        {
                            this.manager.settings_mut().terminal.font_size = value;
                            this.persist(cx);
                        }
                    }
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &view.line_height_input,
            window,
            |this, input, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) && !this.loading_controls {
                    if let Ok(value) = input.read(cx).value().trim().parse::<f32>() {
                        let value = ((value.clamp(1.0, 2.5)) * 10.0).round() / 10.0;
                        if (this.manager.settings().terminal.line_height - value).abs()
                            > f32::EPSILON
                        {
                            this.manager.settings_mut().terminal.line_height = value;
                            this.persist(cx);
                        }
                    }
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &view.scrollback_input,
            window,
            |this, input, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) && !this.loading_controls {
                    if let Ok(value) = input.read(cx).value().trim().parse::<usize>() {
                        let value = value.clamp(100, 200_000);
                        if this.manager.settings().terminal.scrollback_lines != value {
                            this.manager.settings_mut().terminal.scrollback_lines = value;
                            this.persist(cx);
                        }
                    }
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &view.ssh_keepalive_input,
            window,
            |this, input, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) && !this.loading_controls {
                    if let Ok(value) = input.read(cx).value().trim().parse::<u64>() {
                        let value = value.min(86_400);
                        if this.manager.settings().ssh.keepalive_interval_secs != value {
                            this.manager.settings_mut().ssh.keepalive_interval_secs = value;
                            this.persist(cx);
                        }
                    }
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &view.ssh_inactivity_input,
            window,
            |this, input, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) && !this.loading_controls {
                    if let Ok(value) = input.read(cx).value().trim().parse::<u64>() {
                        let value = value.min(604_800);
                        if this.manager.settings().ssh.inactivity_timeout_secs != value {
                            this.manager.settings_mut().ssh.inactivity_timeout_secs = value;
                            this.persist(cx);
                        }
                    }
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &view.ssh_kex_select,
            window,
            |this, _state, event: &ComboboxEvent<AlgorithmList>, _window, cx| {
                if let ComboboxEvent::Change(values) = event {
                    if !this.loading_controls
                        && this.manager.settings().ssh.kex_algorithms != *values
                    {
                        this.manager.settings_mut().ssh.kex_algorithms = values.clone();
                        this.persist(cx);
                    }
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &view.ssh_cipher_select,
            window,
            |this, _state, event: &ComboboxEvent<AlgorithmList>, _window, cx| {
                if let ComboboxEvent::Change(values) = event {
                    if !this.loading_controls
                        && this.manager.settings().ssh.cipher_algorithms != *values
                    {
                        this.manager.settings_mut().ssh.cipher_algorithms = values.clone();
                        this.persist(cx);
                    }
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &view.ssh_mac_select,
            window,
            |this, _state, event: &ComboboxEvent<AlgorithmList>, _window, cx| {
                if let ComboboxEvent::Change(values) = event {
                    if !this.loading_controls
                        && this.manager.settings().ssh.mac_algorithms != *values
                    {
                        this.manager.settings_mut().ssh.mac_algorithms = values.clone();
                        this.persist(cx);
                    }
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &view.ssh_host_key_select,
            window,
            |this, _state, event: &ComboboxEvent<AlgorithmList>, _window, cx| {
                if let ComboboxEvent::Change(values) = event {
                    if !this.loading_controls
                        && this.manager.settings().ssh.host_key_algorithms != *values
                    {
                        this.manager.settings_mut().ssh.host_key_algorithms = values.clone();
                        this.persist(cx);
                    }
                }
            },
        ));
        for (index, input) in view.sync_inputs.clone().into_iter().enumerate() {
            subscriptions.push(cx.subscribe_in(
                &input,
                window,
                move |this, input, event: &InputEvent, _window, cx| {
                    if !matches!(event, InputEvent::Change)
                        || this.loading_sync_fields
                        || this.loading_controls
                    {
                        return;
                    }
                    let count = this.sync_field_count();
                    if index >= count {
                        return;
                    }
                    let value = input.read(cx).value().to_string();
                    if index == this.sync_history_field_index()
                        && !value.chars().all(|c| c.is_ascii_digit())
                    {
                        return;
                    }
                    if let Some(field) = this.sync_field_mut(index) {
                        *field = value;
                    }
                    this.after_sync_field_edit(index, cx);
                },
            ));
        }
        subscriptions.push(cx.subscribe_in(
            &view.vault_password_input,
            window,
            |this, _input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.unlock_account_vault(window, cx);
                } else if matches!(event, InputEvent::Change) {
                    this.account_status = None;
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &view.account_auth_select,
            window,
            |this, _select, event: &SelectEvent<Vec<Choice<String>>>, window, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    let next = if value == "private_key" {
                        AccountAuthType::PrivateKey
                    } else {
                        AccountAuthType::Password
                    };
                    if this.account_auth_type != next {
                        this.account_auth_type = next;
                        this.account_secret_input.update(cx, |state, cx| {
                            state.set_value("", window, cx);
                        });
                        this.account_error = None;
                        cx.notify();
                    }
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &view.mcp_policy_select,
            window,
            |this, _select, event: &SelectEvent<Vec<Choice<String>>>, window, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    this.manager.settings_mut().mcp.policy = value.clone();
                    this.mcp_status = None;
                    this.load_mcp_fields(window, cx);
                    this.persist(cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &view.mcp_port_input,
            window,
            |this, input, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) && !this.loading_controls {
                    if let Ok(port) = input.read(cx).value().trim().parse::<u16>() {
                        if port > 0 && this.manager.settings().mcp.port != port {
                            this.manager.settings_mut().mcp.port = port;
                            this.mcp_status = None;
                            this.persist(cx);
                        }
                    }
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &view.mcp_allow_input,
            window,
            |this, input, event: &InputEvent, _window, cx| {
                if !matches!(event, InputEvent::Change)
                    || this.loading_mcp_fields
                    || this.loading_controls
                {
                    return;
                }
                let rules = parse_rule_lines(input.read(cx).value().as_ref());
                if this.manager.settings().mcp.allow != rules {
                    this.manager.settings_mut().mcp.allow = rules;
                    this.mcp_status = None;
                    this.persist(cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &view.mcp_deny_input,
            window,
            |this, input, event: &InputEvent, _window, cx| {
                if !matches!(event, InputEvent::Change)
                    || this.loading_mcp_fields
                    || this.loading_controls
                {
                    return;
                }
                let rules = parse_rule_lines(input.read(cx).value().as_ref());
                if this.manager.settings().mcp.deny != rules {
                    this.manager.settings_mut().mcp.deny = rules;
                    this.mcp_status = None;
                    this.persist(cx);
                }
            },
        ));
        view._subscriptions = subscriptions;

        view
    }

    #[allow(dead_code)]
    pub fn with_on_change(mut self, f: impl Fn(&AppSettings) + 'static) -> Self {
        self.on_change = Some(Box::new(f));
        self
    }

    pub fn settings(&self) -> &AppSettings {
        self.manager.settings()
    }

    pub fn set_section(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        self.active_section = section;
        if section == SettingsSection::Mcp {
            self.load_mcp_token(cx);
        }
        cx.notify();
    }

    fn persist(&mut self, cx: &mut Context<Self>) {
        self.manager.touch();
        if let Err(e) = self.manager.save() {
            tracing::error!("Failed to save settings: {}", e);
        }
        if let Some(ref f) = self.on_change {
            f(self.manager.settings());
        }
        cx.emit(SettingsEvent::Changed);
        cx.notify();
    }

    fn section_summary(&self, section: SettingsSection) -> String {
        match section {
            SettingsSection::Appearance => self.manager.settings().appearance.theme.clone(),
            SettingsSection::Terminal => self.manager.settings().terminal.font_family.clone(),
            SettingsSection::Ssh => format!(":{}", self.manager.settings().ssh.default_port),
            SettingsSection::Accounts => {
                format!("{}", self.account_vault.accounts().len())
            }
            SettingsSection::Sync => self.manager.settings().sync.backend.clone(),
            SettingsSection::Mcp => {
                if self.manager.settings().mcp.enabled {
                    self.manager.settings().mcp.policy.clone()
                } else {
                    "off".to_string()
                }
            }
            SettingsSection::General => self.manager.settings().general.language.clone(),
        }
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let sections = [
            SettingsSection::Appearance,
            SettingsSection::Terminal,
            SettingsSection::Ssh,
            SettingsSection::Accounts,
            SettingsSection::Sync,
            SettingsSection::Mcp,
            SettingsSection::General,
        ];

        let items: Vec<SidebarMenuItem> = sections
            .into_iter()
            .map(|section| {
                let view = view.clone();
                let active = self.active_section == section;
                let summary = self.section_summary(section);
                SidebarMenuItem::new(section.title())
                    .id(SharedString::new(format!("settings-section-{section:?}")))
                    .icon(section.icon())
                    .active(active)
                    .suffix(move |_, cx| {
                        Label::new(summary.clone())
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                    })
                    .on_click(move |_, window, cx| {
                        view.update(cx, |this, cx| {
                            if section != SettingsSection::Accounts {
                                this.account_editing_id = None;
                            }
                            this.set_section(section, cx);
                            window.focus(&this.focus_handle, cx);
                            if section == SettingsSection::Sync && !this.sync_credentials_loaded {
                                this.load_sync_credentials(window, cx);
                            }
                        });
                    })
            })
            .collect();

        let back_view = cx.entity();
        Sidebar::new("settings-sidebar")
            .collapsible(SidebarCollapsible::None)
            .w(px(200.0))
            .h_full()
            .header(
                SidebarHeader::new().child(
                    Button::new("settings-back")
                        .ghost()
                        .small()
                        .label(t!("settings.sidebar.back"))
                        .on_click(move |_, _, cx| {
                            back_view.update(cx, |_this, cx| {
                                cx.emit(SettingsEvent::Close);
                            });
                        }),
                ),
            )
            .child(SidebarMenu::new().children(items))
    }

    fn select_control(&self, state: &Entity<StringSelect>) -> impl IntoElement {
        div().w(px(200.0)).child(Select::new(state))
    }

    fn algorithm_control(&self, state: &Entity<AlgorithmCombobox>) -> impl IntoElement {
        div().w(px(360.0)).child(
            Combobox::new(state)
                .placeholder(t!("settings.ssh.algorithms_default").to_string())
                .cleanable(true)
                .menu_width(px(360.0)),
        )
    }

    fn setting_row(&self, label: &str, control: impl IntoElement, cx: &App) -> impl IntoElement {
        h_flex()
            .justify_between()
            .items_center()
            .gap_4()
            .child(
                Label::new(label.to_string())
                    .id(SharedString::new(format!("setting-label-{label}")))
                    .text_sm()
                    .text_color(cx.theme().foreground),
            )
            .child(control)
    }

    fn toggle_row(
        &self,
        id: &'static str,
        label: &str,
        enabled: bool,
        listener: impl Fn(&bool, &mut Window, &mut App) + 'static,
        cx: &App,
    ) -> impl IntoElement {
        h_flex()
            .justify_between()
            .items_center()
            .gap_4()
            .child(
                Label::new(label.to_string())
                    .id(SharedString::new(format!("toggle-label-{id}")))
                    .text_sm()
                    .text_color(cx.theme().foreground),
            )
            .child(Switch::new(id).checked(enabled).on_change(listener))
    }

    fn render_appearance(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let show_tab_bar = self.manager.settings().appearance.show_tab_bar;
        let window_padding = self.manager.settings().appearance.window_padding;

        GroupBox::new()
            .title(t!("settings.section.appearance"))
            .child(
                v_flex()
                    .gap_4()
                    .child(self.setting_row(
                        t!("settings.appearance.theme"),
                        self.select_control(&self.theme_select),
                        cx,
                    ))
                    .child(self.setting_row(
                        t!("settings.appearance.tab_position"),
                        self.select_control(&self.tab_position_select),
                        cx,
                    ))
                    .child(self.toggle_row(
                        "toggle-show-tab-bar",
                        t!("settings.appearance.show_tab_bar"),
                        show_tab_bar,
                        cx.listener(|this, checked, _, cx| {
                            this.manager.settings_mut().appearance.show_tab_bar = *checked;
                            this.persist(cx);
                        }),
                        cx,
                    ))
                    .child(self.setting_row(
                        t!("settings.appearance.window_padding"),
                        Label::new(format!("{}px", window_padding)).text_sm(),
                        cx,
                    )),
            )
    }

    fn render_terminal(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let cursor_blink = self.manager.settings().terminal.cursor_blink;

        GroupBox::new().title(t!("settings.terminal.title")).child(
            v_flex()
                .gap_4()
                .child(self.setting_row(
                    t!("settings.terminal.font"),
                    self.select_control(&self.font_family_select),
                    cx,
                ))
                .child(self.setting_row(
                    t!("settings.terminal.font_size"),
                    Input::new(&self.font_size_input).w(px(120.0)),
                    cx,
                ))
                .child(self.setting_row(
                    t!("settings.terminal.line_height"),
                    Input::new(&self.line_height_input).w(px(120.0)),
                    cx,
                ))
                .child(self.setting_row(
                    t!("settings.terminal.scrollback"),
                    Input::new(&self.scrollback_input).w(px(120.0)),
                    cx,
                ))
                .child(self.setting_row(
                    t!("settings.terminal.cursor_shape"),
                    self.select_control(&self.cursor_shape_select),
                    cx,
                ))
                .child(self.toggle_row(
                    "toggle-cursor-blink",
                    t!("settings.terminal.cursor_blink"),
                    cursor_blink,
                    cx.listener(|this, checked, _, cx| {
                        this.manager.settings_mut().terminal.cursor_blink = *checked;
                        this.persist(cx);
                    }),
                    cx,
                ))
                .child(self.setting_row(
                    t!("settings.terminal.color_scheme"),
                    self.select_control(&self.color_scheme_select),
                    cx,
                ))
                .child(
                    Label::new(t!("settings.terminal.hint"))
                        .text_xs()
                        .text_color(cx.theme().muted_foreground),
                ),
        )
    }

    fn render_ssh(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let default_port = self.manager.settings().ssh.default_port;
        let default_username = self.manager.settings().ssh.default_username.clone();
        let known_hosts = self.manager.settings().ssh.known_hosts_path.clone();
        let private_key = self.manager.settings().ssh.private_key_path.clone();
        let compression = self.manager.settings().ssh.compression;
        let agent_forward = self.manager.settings().ssh.agent_forward;

        GroupBox::new().title("SSH").child(
            v_flex()
                .gap_4()
                .child(self.setting_row(
                    t!("settings.ssh.default_port"),
                    Label::new(format!("{}", default_port)).text_sm(),
                    cx,
                ))
                .child(
                    self.setting_row(
                        t!("settings.ssh.default_username"),
                        Label::new(if default_username.is_empty() {
                            t!("settings.ssh.default_username_unset").to_string()
                        } else {
                            default_username
                        })
                        .text_sm(),
                        cx,
                    ),
                )
                .child(self.setting_row(
                    t!("settings.ssh.keepalive"),
                    Input::new(&self.ssh_keepalive_input).w(px(120.0)),
                    cx,
                ))
                .child(self.setting_row(
                    t!("settings.ssh.inactivity_timeout"),
                    Input::new(&self.ssh_inactivity_input).w(px(120.0)),
                    cx,
                ))
                .child(
                    Label::new(t!("settings.ssh.keepalive_hint"))
                        .text_xs()
                        .text_color(cx.theme().muted_foreground),
                )
                .child(self.setting_row(
                    t!("settings.ssh.kex"),
                    self.algorithm_control(&self.ssh_kex_select),
                    cx,
                ))
                .child(self.setting_row(
                    t!("settings.ssh.cipher"),
                    self.algorithm_control(&self.ssh_cipher_select),
                    cx,
                ))
                .child(self.setting_row(
                    t!("settings.ssh.mac"),
                    self.algorithm_control(&self.ssh_mac_select),
                    cx,
                ))
                .child(self.setting_row(
                    t!("settings.ssh.host_key"),
                    self.algorithm_control(&self.ssh_host_key_select),
                    cx,
                ))
                .child(
                    Label::new(t!("settings.ssh.algorithms_hint"))
                        .text_xs()
                        .text_color(cx.theme().muted_foreground),
                )
                .child(self.setting_row("known_hosts", Label::new(known_hosts).text_sm(), cx))
                .child(self.setting_row(
                    t!("settings.ssh.private_key_path"),
                    Label::new(private_key).text_sm(),
                    cx,
                ))
                .child(self.toggle_row(
                    "toggle-ssh-compression",
                    t!("settings.ssh.compression"),
                    compression,
                    cx.listener(|this, checked, _, cx| {
                        this.manager.settings_mut().ssh.compression = *checked;
                        this.persist(cx);
                    }),
                    cx,
                ))
                .child(self.toggle_row(
                    "toggle-ssh-agent-forward",
                    t!("settings.ssh.agent_forward"),
                    agent_forward,
                    cx.listener(|this, checked, _, cx| {
                        this.manager.settings_mut().ssh.agent_forward = *checked;
                        this.persist(cx);
                    }),
                    cx,
                )),
        )
    }

    /// Load the MCP bearer token from the keychain (generating one on first use).
    fn load_mcp_token(&mut self, cx: &mut Context<Self>) {
        if self.mcp_token_loaded {
            return;
        }
        self.mcp_token_loaded = true;
        match crate::mcp_service::load_or_create_token() {
            Ok(token) => self.mcp_token = token,
            Err(error) => {
                self.mcp_status = Some((
                    t!("settings.mcp.status.error", error = format!("{error:#}")),
                    true,
                ));
            }
        }
        cx.notify();
    }

    /// Flip the MCP enabled flag (used by the Home MCP menu) and persist it.
    pub fn set_mcp_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.manager.settings().mcp.enabled != enabled {
            self.manager.settings_mut().mcp.enabled = enabled;
            self.mcp_status = None;
            self.persist(cx);
        }
    }

    /// Replace the MCP server status shown in the MCP section.
    /// Refresh localized placeholders after a language change.
    pub fn refresh_placeholders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.vault_password_input.update(cx, |state, cx| {
            state.set_placeholder(
                t!("settings.accounts.placeholder.master_password"),
                window,
                cx,
            );
        });
        self.account_name_input.update(cx, |state, cx| {
            state.set_placeholder(t!("settings.account.placeholder.name"), window, cx);
        });
        self.account_username_input.update(cx, |state, cx| {
            state.set_placeholder(t!("settings.account.placeholder.username"), window, cx);
        });
        self.account_secret_input.update(cx, |state, cx| {
            state.set_placeholder(t!("settings.account.placeholder.password"), window, cx);
        });
        self.mcp_allow_input.update(cx, |state, cx| {
            state.set_placeholder(t!("settings.mcp.allow_placeholder"), window, cx);
        });
        self.mcp_deny_input.update(cx, |state, cx| {
            state.set_placeholder(t!("settings.mcp.deny_placeholder"), window, cx);
        });
        self.load_sync_fields(window, cx);
    }

    pub fn set_mcp_status(
        &mut self,
        status: crate::mcp_service::McpServerStatus,
        cx: &mut Context<Self>,
    ) {
        self.mcp_status = Some(match status {
            crate::mcp_service::McpServerStatus::Disabled => {
                (t!("settings.mcp.status.disabled").to_string(), false)
            }
            crate::mcp_service::McpServerStatus::Running { endpoint } => (
                t!("settings.mcp.status.running", endpoint = endpoint),
                false,
            ),
            crate::mcp_service::McpServerStatus::Error { message } => {
                (t!("settings.mcp.status.error", error = message), true)
            }
        });
        cx.notify();
    }

    /// Reload the allow/deny text areas from settings.
    fn load_mcp_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let allow = self.manager.settings().mcp.allow.join("\n");
        let deny = self.manager.settings().mcp.deny.join("\n");
        self.loading_mcp_fields = true;
        let allow_input = self.mcp_allow_input.clone();
        allow_input.update(cx, |state, cx| state.set_value(allow, window, cx));
        let deny_input = self.mcp_deny_input.clone();
        deny_input.update(cx, |state, cx| state.set_value(deny, window, cx));
        self.loading_mcp_fields = false;
    }

    fn regenerate_mcp_token(&mut self, cx: &mut Context<Self>) {
        match crate::mcp_service::regenerate_token() {
            Ok(token) => {
                self.mcp_token = token.clone();
                self.mcp_token_loaded = true;
                self.mcp_status = Some((t!("settings.mcp.token_regenerated").to_string(), false));
                cx.emit(SettingsEvent::McpTokenChanged(token));
            }
            Err(error) => {
                self.mcp_status = Some((
                    t!("settings.mcp.status.error", error = format!("{error:#}")),
                    true,
                ));
            }
        }
        cx.notify();
    }

    fn render_mcp(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let mcp = self.manager.settings().mcp.clone();
        let endpoint = format!("http://127.0.0.1:{}/mcp", mcp.port);
        let token_display = if self.mcp_token.is_empty() {
            t!("settings.mcp.token_placeholder").to_string()
        } else {
            self.mcp_token.clone()
        };
        let status_view = self.mcp_status.as_ref().map(|(message, is_error)| {
            if *is_error {
                Alert::error("mcp-status", message.clone())
            } else {
                Alert::success("mcp-status", message.clone())
            }
            .into_any_element()
        });
        let client_command = format!(
            "claude mcp add --transport http rabby {endpoint} --header \"Authorization: Bearer <token>\""
        );

        v_flex()
            .gap_4()
            .child(
                Label::new(t!("settings.mcp.hint"))
                    .text_xs()
                    .text_color(cx.theme().muted_foreground),
            )
            .child(
                GroupBox::new().title(t!("settings.mcp.title")).child(
                    v_flex()
                        .gap_4()
                        .child(self.toggle_row(
                            "toggle-mcp-enabled",
                            t!("settings.mcp.enable"),
                            mcp.enabled,
                            cx.listener(|this, checked, _, cx| {
                                this.manager.settings_mut().mcp.enabled = *checked;
                                this.mcp_status = None;
                                this.persist(cx);
                            }),
                            cx,
                        ))
                        .child(self.setting_row(
                            t!("settings.mcp.transport"),
                            Label::new(t!("settings.mcp.transport_streamable_http")).text_sm(),
                            cx,
                        ))
                        .child(self.setting_row(
                            t!("settings.mcp.port"),
                            Input::new(&self.mcp_port_input).w(px(120.0)),
                            cx,
                        ))
                        .child(self.setting_row(
                            t!("settings.mcp.endpoint"),
                            Label::new(endpoint.clone()).text_sm(),
                            cx,
                        ))
                        .child(
                            v_flex()
                                .gap_1()
                                .child(
                                    Label::new(t!("settings.mcp.token"))
                                        .id("mcp-token-label")
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground),
                                )
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .px_2()
                                                .py_1()
                                                .rounded_md()
                                                .border_1()
                                                .border_color(cx.theme().border)
                                                .bg(cx.theme().muted)
                                                .font_family("monospace")
                                                .text_xs()
                                                .child(token_display.clone()),
                                        )
                                        .child(
                                            Button::new("mcp-token-copy")
                                                .outline()
                                                .small()
                                                .label(t!("settings.mcp.token_copy"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    cx.write_to_clipboard(
                                                        ClipboardItem::new_string(
                                                            this.mcp_token.clone(),
                                                        ),
                                                    );
                                                    this.mcp_status = Some((
                                                        t!("settings.mcp.token_copied").to_string(),
                                                        false,
                                                    ));
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new("mcp-token-regenerate")
                                                .outline()
                                                .small()
                                                .label(t!("settings.mcp.token_regenerate"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.regenerate_mcp_token(cx);
                                                })),
                                        ),
                                ),
                        )
                        .child(self.setting_row(
                            t!("settings.mcp.policy.label"),
                            self.select_control(&self.mcp_policy_select),
                            cx,
                        ))
                        .child(self.toggle_row(
                            "toggle-mcp-allow-commands",
                            t!("settings.mcp.allow_commands"),
                            mcp.allow_commands,
                            cx.listener(|this, checked, _, cx| {
                                this.manager.settings_mut().mcp.allow_commands = *checked;
                                this.mcp_status = None;
                                this.persist(cx);
                            }),
                            cx,
                        ))
                        .child(self.toggle_row(
                            "toggle-mcp-allow-session",
                            t!("settings.mcp.allow_session_control"),
                            mcp.allow_session_control,
                            cx.listener(|this, checked, _, cx| {
                                this.manager.settings_mut().mcp.allow_session_control = *checked;
                                this.mcp_status = None;
                                this.persist(cx);
                            }),
                            cx,
                        ))
                        .child(
                            v_flex()
                                .gap_1()
                                .child(
                                    Label::new(t!("settings.mcp.allow_list"))
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground),
                                )
                                .child(
                                    Textarea::new(&self.mcp_allow_input)
                                        .with_size(Size::Small)
                                        .h(px(120.0)),
                                ),
                        )
                        .child(
                            v_flex()
                                .gap_1()
                                .child(
                                    Label::new(t!("settings.mcp.deny_list"))
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground),
                                )
                                .child(
                                    Textarea::new(&self.mcp_deny_input)
                                        .with_size(Size::Small)
                                        .h(px(120.0)),
                                ),
                        )
                        .children(status_view)
                        .child(
                            v_flex()
                                .gap_1()
                                .child(
                                    Label::new(t!("settings.mcp.client_hint"))
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground),
                                )
                                .child(
                                    div()
                                        .px_2()
                                        .py_1()
                                        .rounded_md()
                                        .border_1()
                                        .border_color(cx.theme().border)
                                        .bg(cx.theme().muted)
                                        .font_family("monospace")
                                        .text_xs()
                                        .child(client_command),
                                ),
                        )
                        .child(
                            Label::new(t!("settings.mcp.footer_note"))
                                .text_xs()
                                .text_color(cx.theme().muted_foreground),
                        ),
                ),
            )
    }

    fn render_general(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let auto_update = self.manager.settings().general.auto_update;
        let check_updates = self.manager.settings().general.check_updates_on_start;
        let telemetry = self.manager.settings().general.telemetry;

        GroupBox::new().title(t!("settings.general.title")).child(
            v_flex()
                .gap_4()
                .child(self.setting_row(
                    t!("settings.general.language"),
                    self.select_control(&self.language_select),
                    cx,
                ))
                .child(self.toggle_row(
                    "toggle-auto-update",
                    t!("settings.general.auto_update"),
                    auto_update,
                    cx.listener(|this, checked, _, cx| {
                        this.manager.settings_mut().general.auto_update = *checked;
                        this.persist(cx);
                    }),
                    cx,
                ))
                .child(self.toggle_row(
                    "toggle-check-updates",
                    t!("settings.general.check_updates_on_start"),
                    check_updates,
                    cx.listener(|this, checked, _, cx| {
                        this.manager.settings_mut().general.check_updates_on_start = *checked;
                        this.persist(cx);
                    }),
                    cx,
                ))
                .child(self.toggle_row(
                    "toggle-telemetry",
                    t!("settings.general.telemetry"),
                    telemetry,
                    cx.listener(|this, checked, _, cx| {
                        this.manager.settings_mut().general.telemetry = *checked;
                        this.persist(cx);
                    }),
                    cx,
                )),
        )
    }

    /// Whether the encrypted account vault is unlocked.
    pub fn is_accounts_unlocked(&self) -> bool {
        self.account_vault.is_unlocked()
    }

    /// Accounts + secret records for the sync payload (empty while locked).
    pub fn account_sync_data(&self) -> (Vec<Account>, Vec<rabby_sync::SecretRecord>) {
        self.account_vault.sync_snapshot()
    }

    /// Deleted account tombstones for the sync payload.
    pub fn account_sync_tombstones(&self) -> Vec<rabby_core::Tombstone> {
        self.account_vault.sync_tombstones()
    }

    /// Unlock an existing account vault before syncing with the master password.
    pub fn ensure_accounts_unlocked(
        &mut self,
        master_password: &str,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        if !self.account_vault.file_exists() {
            return Ok(());
        }
        if master_password.is_empty() {
            anyhow::bail!(t!("settings.error.master_password_required"));
        }
        if self.account_vault.is_unlocked() {
            if let Some(vault_password) = self.account_vault.master_password() {
                if vault_password != master_password {
                    anyhow::bail!(t!("settings.error.master_password_vault_mismatch"));
                }
            }
            return Ok(());
        }
        if self.account_vault.unlock(master_password).is_err() {
            anyhow::bail!(t!("settings.error.sync_password_vault_mismatch_unlock"));
        }
        cx.notify();
        Ok(())
    }

    /// Whether the in-memory sync master password differs from the unlocked
    /// local account vault password.
    pub fn master_password_mismatch(&self) -> bool {
        self.account_vault.is_unlocked()
            && !self.master_password.is_empty()
            && self
                .account_vault
                .master_password()
                .is_some_and(|vault_password| vault_password != self.master_password)
    }

    /// Unlock the account vault and remember the master password in memory for
    /// this run, so later connects and syncs reuse it without prompting again.
    pub fn unlock_and_remember(
        &mut self,
        master_password: &str,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        self.account_vault.unlock(master_password)?;
        self.master_password = master_password.to_string();
        cx.emit(SettingsEvent::AccountsChanged);
        cx.notify();
        Ok(())
    }

    /// Whether the account vault exists and is still locked.
    pub fn needs_master_password(&self) -> bool {
        self.account_vault.file_exists() && !self.account_vault.is_unlocked()
    }

    /// Verify the master password against the existing vault and unlock it.
    ///
    /// Unlike [`Self::unlock_and_remember`], this never creates a new vault:
    /// when no vault exists there is nothing to verify and the call succeeds.
    pub fn verify_master_password(
        &mut self,
        password: &str,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        if !self.account_vault.file_exists() || self.account_vault.is_unlocked() {
            return Ok(());
        }
        self.unlock_and_remember(password, cx)
    }

    /// Keep the master password for this run and refresh the sync form field.
    pub fn set_master_password(
        &mut self,
        password: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.master_password = password.to_string();
        self.load_sync_fields(window, cx);
        cx.notify();
    }

    /// Delete local account vault data (keeps app settings and sync config).
    pub fn reset_local_account_data(&mut self, cx: &mut Context<Self>) -> anyhow::Result<()> {
        self.account_vault.delete_local_file()?;
        self.account_editing_id = None;
        self.account_error = None;
        self.vault_rekey_error = None;
        self.account_status = Some((t!("settings.status.local_data_cleared").to_string(), false));
        cx.notify();
        Ok(())
    }

    /// The master password kept in memory for this run, if any.
    pub fn remembered_master_password(&self) -> &str {
        &self.master_password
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

    fn unlock_account_vault(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let password = self.vault_password_input.read(cx).value().to_string();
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
                self.master_password = password.clone();
                self.vault_password_input
                    .update(cx, |state, cx| state.set_value("", window, cx));
                self.account_editing_id = None;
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
                self.account_status = Some((format!("{error:#}"), true));
                cx.notify();
            }
        }
    }

    fn lock_account_vault(&mut self, cx: &mut Context<Self>) {
        self.account_vault.lock();
        // An explicit lock also revokes the remembered master password, so a
        // later connect does not silently unlock the vault again.
        self.master_password.clear();
        self.account_editing_id = None;
        self.account_status = Some((t!("settings.status.vault_locked").to_string(), false));
        cx.emit(SettingsEvent::AccountsChanged);
        cx.notify();
    }

    fn open_change_master_password_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.account_vault.is_unlocked() {
            self.account_status = Some((t!("settings.status.unlock_first").to_string(), true));
            cx.notify();
            return;
        }
        self.vault_rekey_error = None;
        for input in [
            &self.vault_current_password_input,
            &self.vault_new_password_input,
            &self.vault_confirm_password_input,
        ] {
            input.update(cx, |state, cx| state.set_value("", window, cx));
        }

        let view = cx.entity();
        let current_input = self.vault_current_password_input.clone();
        let new_input = self.vault_new_password_input.clone();
        let confirm_input = self.vault_confirm_password_input.clone();
        let initial_focus = std::cell::Cell::new(true);

        window.open_dialog(cx, move |dialog, window, cx| {
            if initial_focus.replace(false) {
                current_input.focus_handle(cx).focus(window, cx);
            }
            let error = view.read(cx).vault_rekey_error.clone();
            let save_view = view.clone();
            let ok_view = view.clone();
            let close_view = view.clone();

            let form = Form::new()
                .child(
                    Field::new()
                        .label(t!("settings.accounts.rekey_current"))
                        .child(
                            Input::new(&current_input)
                                .mask_toggle()
                                .content_type(InputContentType::Password),
                        ),
                )
                .child(
                    Field::new().label(t!("settings.accounts.rekey_new")).child(
                        Input::new(&new_input)
                            .mask_toggle()
                            .content_type(InputContentType::Password),
                    ),
                )
                .child(
                    Field::new()
                        .label(t!("settings.accounts.rekey_confirm"))
                        .child(
                            Input::new(&confirm_input)
                                .mask_toggle()
                                .content_type(InputContentType::Password),
                        ),
                );

            dialog
                .title(t!("settings.accounts.rekey_title"))
                .w(px(420.0))
                .child(
                    v_flex()
                        .gap_3()
                        .child(form)
                        .when_some(error, |el, error| {
                            el.child(Alert::error("master-password-form-error", error))
                        })
                        .child(
                            Label::new(t!("settings.accounts.rekey_hint"))
                                .text_xs()
                                .text_color(cx.theme().muted_foreground),
                        ),
                )
                .footer(
                    DialogFooter::new()
                        .child(crate::dialog_ui::close_button(
                            t!("settings.common.cancel"),
                            crate::dialog_ui::button_width(&[
                                t!("settings.common.cancel"),
                                t!("settings.common.save"),
                            ]),
                        ))
                        .child(
                            Button::new("master-password-save")
                                .w(crate::dialog_ui::button_width(&[
                                    t!("settings.common.cancel"),
                                    t!("settings.common.save"),
                                ]))
                                .label(t!("settings.common.save"))
                                .primary()
                                .on_click(move |_, window, cx| {
                                    let saved = save_view.update(cx, |this, cx| {
                                        this.save_master_password_dialog(window, cx)
                                    });
                                    if saved {
                                        window.close_dialog(cx);
                                    }
                                }),
                        ),
                )
                .on_ok(move |_, window, cx| {
                    ok_view.update(cx, |this, cx| this.save_master_password_dialog(window, cx))
                })
                .on_close(move |_, _, cx| {
                    close_view.update(cx, |this, cx| {
                        this.vault_rekey_error = None;
                        cx.notify();
                    });
                })
        });
    }

    fn save_master_password_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let current = self
            .vault_current_password_input
            .read(cx)
            .value()
            .to_string();
        let new_password = self.vault_new_password_input.read(cx).value().to_string();
        let confirm = self
            .vault_confirm_password_input
            .read(cx)
            .value()
            .to_string();
        if current.is_empty() {
            self.vault_rekey_error =
                Some(t!("settings.error.master_password_required").to_string());
            cx.notify();
            return false;
        }
        if new_password.is_empty() {
            self.vault_rekey_error =
                Some(t!("settings.error.new_master_password_required").to_string());
            cx.notify();
            return false;
        }
        if new_password != confirm {
            self.vault_rekey_error =
                Some(t!("settings.error.master_password_mismatch").to_string());
            cx.notify();
            return false;
        }
        if new_password == current {
            self.vault_rekey_error = Some(t!("settings.error.master_password_same").to_string());
            cx.notify();
            return false;
        }
        if let Err(error) = self.account_vault.rekey(&current, &new_password) {
            self.vault_rekey_error = Some(t!(
                "settings.error.master_password_change_failed",
                error = format!("{error:#}")
            ));
            cx.notify();
            return false;
        }

        self.master_password = new_password.clone();
        for input in [
            &self.vault_current_password_input,
            &self.vault_new_password_input,
            &self.vault_confirm_password_input,
        ] {
            input.update(cx, |state, cx| state.set_value("", window, cx));
        }
        self.vault_rekey_error = None;
        self.account_status = Some((
            t!("settings.status.master_password_changed").to_string(),
            false,
        ));
        self.load_sync_fields(window, cx);
        cx.emit(SettingsEvent::MasterPasswordChanged {
            old_password: current,
            new_password,
        });
        cx.emit(SettingsEvent::AccountsChanged);
        cx.notify();
        true
    }

    fn open_account_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.account_vault.is_unlocked() {
            self.account_status = Some((t!("settings.status.unlock_first").to_string(), true));
            cx.notify();
            return;
        }
        let view = cx.entity();
        let name_input = self.account_name_input.clone();
        let username_input = self.account_username_input.clone();
        let key_input = self.account_key_path_input.clone();
        let secret_input = self.account_secret_input.clone();
        let auth_select = self.account_auth_select.clone();
        let initial_focus = std::cell::Cell::new(true);

        window.open_dialog(cx, move |dialog, window, cx| {
            if initial_focus.replace(false) {
                name_input.focus_handle(cx).focus(window, cx);
            }
            let (title, error, is_private_key) = {
                let this = view.read(cx);
                (
                    if this.account_editing_id.is_some() {
                        t!("settings.accounts.form_title_edit").to_string()
                    } else {
                        t!("settings.accounts.form_title_new").to_string()
                    },
                    this.account_error.clone(),
                    this.account_auth_type == AccountAuthType::PrivateKey,
                )
            };
            let save_view = view.clone();
            let ok_view = view.clone();
            let close_view = view.clone();

            let mut form = Form::new()
                .child(
                    Field::new()
                        .label(t!("settings.account.field.name"))
                        .child(Input::new(&name_input)),
                )
                .child(
                    Field::new()
                        .label(t!("settings.account.field.username"))
                        .child(Input::new(&username_input)),
                )
                .child(
                    Field::new()
                        .label(t!("settings.account.field.auth_type"))
                        .child(Select::new(&auth_select).w_full()),
                );
            if is_private_key {
                form = form.child(
                    Field::new()
                        .label(t!("settings.account.field.private_key_path"))
                        .child(Input::new(&key_input)),
                );
            }
            form = form.child(
                Field::new()
                    .label(if is_private_key {
                        t!("settings.account.field.passphrase")
                    } else {
                        t!("settings.account.field.password")
                    })
                    .child(
                        Input::new(&secret_input)
                            .mask_toggle()
                            .content_type(InputContentType::Password),
                    ),
            );

            dialog
                .title(title)
                .w(px(420.0))
                .child(
                    v_flex()
                        .gap_3()
                        .child(form)
                        .when_some(error, |el, error| {
                            el.child(Alert::error("account-form-error", error))
                        })
                        .child(
                            Label::new(t!("settings.accounts.form_hint"))
                                .text_xs()
                                .text_color(cx.theme().muted_foreground),
                        ),
                )
                .footer(
                    DialogFooter::new()
                        .child(crate::dialog_ui::close_button(
                            t!("settings.common.cancel"),
                            crate::dialog_ui::button_width(&[
                                t!("settings.common.cancel"),
                                t!("settings.common.save"),
                            ]),
                        ))
                        .child(
                            Button::new("account-form-save")
                                .w(crate::dialog_ui::button_width(&[
                                    t!("settings.common.cancel"),
                                    t!("settings.common.save"),
                                ]))
                                .label(t!("settings.common.save"))
                                .primary()
                                .on_click(move |_, window, cx| {
                                    let saved = save_view.update(cx, |this, cx| {
                                        this.save_account_dialog(window, cx)
                                    });
                                    if saved {
                                        window.close_dialog(cx);
                                    }
                                }),
                        ),
                )
                .on_ok(move |_, window, cx| {
                    ok_view.update(cx, |this, cx| this.save_account_dialog(window, cx))
                })
                .on_close(move |_, _, cx| {
                    close_view.update(cx, |this, cx| {
                        this.account_editing_id = None;
                        this.account_error = None;
                        cx.notify();
                    });
                })
        });
    }

    fn save_account_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let name = self.account_name_input.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.account_error = Some(t!("settings.error.account_name_required").to_string());
            cx.notify();
            return false;
        }
        let username = self
            .account_username_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if username.is_empty() {
            self.account_error = Some(t!("settings.error.username_required").to_string());
            cx.notify();
            return false;
        }
        let secret = self.account_secret_input.read(cx).value().to_string();
        if self.account_auth_type == AccountAuthType::Password && secret.is_empty() {
            self.account_error = Some(t!("settings.error.password_required").to_string());
            cx.notify();
            return false;
        }
        let private_key_path = self
            .account_key_path_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if self.account_auth_type == AccountAuthType::PrivateKey && private_key_path.is_empty() {
            self.account_error = Some(t!("settings.error.private_key_required").to_string());
            cx.notify();
            return false;
        }
        let id = self.account_editing_id.unwrap_or_else(uuid::Uuid::new_v4);
        let account = Account {
            id,
            name: name.clone(),
            username,
            auth_type: self.account_auth_type,
            private_key_path: if self.account_auth_type == AccountAuthType::PrivateKey {
                Some(private_key_path)
            } else {
                None
            },
        };
        if let Err(error) = self.account_vault.upsert(account, &secret) {
            self.account_error = Some(t!(
                "settings.error.vault_save_failed",
                error = format!("{error:#}")
            ));
            cx.notify();
            return false;
        }
        let _ = window;
        self.account_editing_id = None;
        self.account_error = None;
        self.account_status = Some((t!("settings.status.account_saved", name = name), false));
        cx.emit(SettingsEvent::AccountsChanged);
        cx.notify();
        true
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
        if self.account_editing_id == Some(account_id) {
            self.account_editing_id = None;
        }
        self.account_status = Some((message, false));
        cx.emit(SettingsEvent::AccountsChanged);
        cx.notify();
    }

    /// Replace settings with a synced copy and refresh the bound controls.
    pub fn apply_synced_settings(
        &mut self,
        settings: AppSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = self.manager.apply_synced(settings) {
            tracing::error!("Failed to save synced settings: {error}");
        }
        self.refresh_controls(window, cx);
        cx.emit(SettingsEvent::Synced);
        cx.notify();
    }

    fn refresh_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.loading_controls = true;
        let settings = self.manager.settings().clone();

        self.theme_select.update(cx, |state, cx| {
            state.set_selected_index(
                select_index_for(
                    &["dark", "light", "high-contrast"],
                    &settings.appearance.theme,
                ),
                window,
                cx,
            );
        });
        self.tab_position_select.update(cx, |state, cx| {
            state.set_selected_index(
                select_index_for(
                    &["top", "bottom", "left", "right"],
                    &settings.appearance.tab_position,
                ),
                window,
                cx,
            );
        });
        self.font_family_select.update(cx, |state, cx| {
            state.set_selected_index(
                select_index_for(
                    &["Monospace", "Menlo", "Monaco", "Courier New"],
                    &settings.terminal.font_family,
                ),
                window,
                cx,
            );
        });
        self.cursor_shape_select.update(cx, |state, cx| {
            state.set_selected_index(
                select_index_for(
                    &["block", "underline", "bar"],
                    &settings.terminal.cursor_shape,
                ),
                window,
                cx,
            );
        });
        self.color_scheme_select.update(cx, |state, cx| {
            state.set_selected_index(
                select_index_for(
                    &["default", "monokai", "dracula", "solarized-dark"],
                    &settings.terminal.color_scheme,
                ),
                window,
                cx,
            );
        });
        let language = i18n::normalize_code(&settings.general.language);
        let language_row = i18n::available_languages()
            .iter()
            .position(|(code, _)| *code == language)
            .map(|row| IndexPath::default().row(row));
        self.language_select.update(cx, |state, cx| {
            state.set_selected_index(language_row, window, cx);
        });
        self.backend_select.update(cx, |state, cx| {
            state.set_selected_index(
                select_index_for(&["webdav", "s3", "local"], &settings.sync.backend),
                window,
                cx,
            );
        });
        self.mcp_policy_select.update(cx, |state, cx| {
            state.set_selected_index(
                select_index_for(
                    &["denylist", "allowlist", "read_only"],
                    &settings.mcp.policy,
                ),
                window,
                cx,
            );
        });

        self.font_size_input.update(cx, |state, cx| {
            state.set_value(format!("{:.0}", settings.terminal.font_size), window, cx);
        });
        self.line_height_input.update(cx, |state, cx| {
            state.set_value(format!("{:.1}", settings.terminal.line_height), window, cx);
        });
        self.scrollback_input.update(cx, |state, cx| {
            state.set_value(
                format!("{}", settings.terminal.scrollback_lines),
                window,
                cx,
            );
        });
        self.ssh_keepalive_input.update(cx, |state, cx| {
            state.set_value(
                format!("{}", settings.ssh.keepalive_interval_secs),
                window,
                cx,
            );
        });
        self.ssh_inactivity_input.update(cx, |state, cx| {
            state.set_value(
                format!("{}", settings.ssh.inactivity_timeout_secs),
                window,
                cx,
            );
        });
        self.ssh_kex_select.update(cx, |state, cx| {
            let options = algorithm_choices(SSH_KEX_ALGORITHMS, &settings.ssh.kex_algorithms);
            state.set_items(SearchableVec::new(options), window, cx);
            state.set_selected_values(&settings.ssh.kex_algorithms, window, cx);
        });
        self.ssh_cipher_select.update(cx, |state, cx| {
            let options = algorithm_choices(SSH_CIPHERS, &settings.ssh.cipher_algorithms);
            state.set_items(SearchableVec::new(options), window, cx);
            state.set_selected_values(&settings.ssh.cipher_algorithms, window, cx);
        });
        self.ssh_mac_select.update(cx, |state, cx| {
            let options = algorithm_choices(SSH_MAC_ALGORITHMS, &settings.ssh.mac_algorithms);
            state.set_items(SearchableVec::new(options), window, cx);
            state.set_selected_values(&settings.ssh.mac_algorithms, window, cx);
        });
        self.ssh_host_key_select.update(cx, |state, cx| {
            let options =
                algorithm_choices(SSH_HOST_KEY_ALGORITHMS, &settings.ssh.host_key_algorithms);
            state.set_items(SearchableVec::new(options), window, cx);
            state.set_selected_values(&settings.ssh.host_key_algorithms, window, cx);
        });
        self.mcp_port_input.update(cx, |state, cx| {
            state.set_value(format!("{}", settings.mcp.port), window, cx);
        });

        self.sync_history_limit_input = settings.sync.history_limit.max(1).to_string();
        self.load_sync_fields(window, cx);
        self.load_mcp_fields(window, cx);

        self.loading_controls = false;
    }

    /// Replace saved accounts after restoring/merging a sync payload.
    pub fn apply_synced_accounts(
        &mut self,
        accounts: Vec<Account>,
        secrets: &[rabby_sync::SecretRecord],
        tombstones: &[rabby_core::Tombstone],
        master_password: &str,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        self.account_vault
            .apply_synced(accounts, secrets, tombstones, master_password)?;
        if let Some(editing_id) = self.account_editing_id {
            if !self
                .account_vault
                .accounts()
                .iter()
                .any(|account| account.id == editing_id)
            {
                self.account_editing_id = None;
            }
        }
        cx.notify();
        Ok(())
    }

    fn render_accounts(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let unlocked = self.account_vault.is_unlocked();
        let vault_exists = self.account_vault.file_exists();
        let accounts = self.account_vault.accounts().to_vec();
        let status_view = self.account_status.as_ref().map(|(message, is_error)| {
            if *is_error {
                Alert::error("account-status", message.clone())
            } else {
                Alert::success("account-status", message.clone())
            }
            .into_any_element()
        });

        if !unlocked {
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
            return v_flex()
                .gap_4()
                .child(
                    Label::new(t!("settings.accounts.security_note"))
                        .text_xs()
                        .text_color(cx.theme().muted_foreground),
                )
                .children(status_view)
                .child(
                    GroupBox::new().title(title).child(
                        v_flex()
                            .gap_3()
                            .child(
                                Label::new(hint)
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground),
                            )
                            .child(
                                Input::new(&self.vault_password_input)
                                    .mask_toggle()
                                    .content_type(InputContentType::Password),
                            )
                            .child(
                                Button::new("account-vault-unlock")
                                    .primary()
                                    .label(button_label)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.unlock_account_vault(window, cx);
                                    })),
                            )
                            .child(
                                Label::new(t!("settings.accounts.unlock_hint"))
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground),
                            ),
                    ),
                );
        }

        let mut list = v_flex().gap_2();
        if accounts.is_empty() {
            list = list.child(
                Label::new(t!("settings.accounts.empty"))
                    .text_sm()
                    .text_color(cx.theme().muted_foreground),
            );
        } else {
            for account in accounts {
                let account_id = account.id;
                let summary = account.summary();
                list = list.child(
                    h_flex()
                        .id(SharedString::new(format!("account-row-{account_id}")))
                        .gap_3()
                        .items_center()
                        .p_3()
                        .rounded(cx.theme().radius)
                        .border_1()
                        .border_color(cx.theme().border)
                        .child(
                            v_flex()
                                .flex_1()
                                .gap_1()
                                .child(
                                    Label::new(account.name.clone())
                                        .id(SharedString::new(format!("account-name-{account_id}")))
                                        .text_sm()
                                        .text_color(cx.theme().foreground),
                                )
                                .child(
                                    Label::new(summary)
                                        .id(SharedString::new(format!(
                                            "account-summary-{account_id}"
                                        )))
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground),
                                ),
                        )
                        .child(
                            Button::new(SharedString::new(format!("account-edit-{account_id}")))
                                .ghost()
                                .xsmall()
                                .label(t!("settings.common.edit"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.begin_edit_account(account_id, window, cx);
                                })),
                        )
                        .child(
                            Button::new(SharedString::new(format!("account-delete-{account_id}")))
                                .ghost()
                                .xsmall()
                                .label(t!("settings.common.delete"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.delete_account(account_id, cx);
                                })),
                        ),
                );
            }
        }

        v_flex()
            .gap_4()
            .child(
                Label::new(t!("settings.accounts.note_unlocked"))
                    .text_xs()
                    .text_color(cx.theme().muted_foreground),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("account-new")
                            .primary()
                            .label(t!("settings.accounts.new_button"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.begin_new_account(window, cx);
                            })),
                    )
                    .child(
                        Button::new("account-change-master-password")
                            .outline()
                            .label(t!("settings.accounts.change_password_button"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_change_master_password_dialog(window, cx);
                            })),
                    )
                    .child(
                        Button::new("account-lock")
                            .outline()
                            .label(t!("settings.accounts.lock_button"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.lock_account_vault(cx);
                            })),
                    ),
            )
            .children(status_view)
            .child(list)
    }

    fn begin_new_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.account_editing_id = None;
        self.account_auth_type = AccountAuthType::Password;
        self.account_error = None;
        self.account_name_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.account_username_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.account_key_path_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.account_secret_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.account_auth_select.update(cx, |state, cx| {
            state.set_selected_index(Some(IndexPath::default().row(0)), window, cx);
        });
        self.open_account_dialog(window, cx);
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
        let account = account.clone();
        let secret = secret.unwrap_or_default().to_string();
        self.account_editing_id = Some(account.id);
        self.account_auth_type = account.auth_type;
        self.account_error = None;
        self.account_name_input.update(cx, |state, cx| {
            state.set_value(account.name.clone(), window, cx);
        });
        self.account_username_input.update(cx, |state, cx| {
            state.set_value(account.username.clone(), window, cx);
        });
        self.account_key_path_input.update(cx, |state, cx| {
            state.set_value(
                account.private_key_path.clone().unwrap_or_default(),
                window,
                cx,
            );
        });
        self.account_secret_input
            .update(cx, |state, cx| state.set_value(secret, window, cx));
        let row = if account.auth_type == AccountAuthType::PrivateKey {
            1
        } else {
            0
        };
        self.account_auth_select.update(cx, |state, cx| {
            state.set_selected_index(Some(IndexPath::default().row(row)), window, cx);
        });
        self.open_account_dialog(window, cx);
        cx.notify();
    }

    /// Load stored backend credentials from the keychain (user-initiated).
    fn load_sync_credentials(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_credentials_loaded = true;
        match sync_service::load_stored_credentials() {
            Ok(credentials) => {
                self.sync_saved_credentials = Some(
                    sync_service::StoredSyncCredentials::from_credentials(&credentials),
                );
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
        self.load_sync_fields(window, cx);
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

    fn load_sync_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.sync_field_count();
        let mut data = Vec::new();
        for index in 0..self.sync_inputs.len() {
            if index < count {
                data.push((
                    self.sync_field_text(index),
                    self.sync_field_placeholder(index).to_string(),
                    self.sync_field_is_secret(index),
                ));
            } else {
                data.push((String::new(), String::new(), false));
            }
        }
        self.loading_sync_fields = true;
        for (index, (value, placeholder, secret)) in data.into_iter().enumerate() {
            if let Some(switch) = self.sync_secret_switches.get(index) {
                switch.set(secret);
            }
            let input = self.sync_inputs[index].clone();
            input.update(cx, |state, cx| {
                state.set_placeholder(placeholder, window, cx);
                state.set_value(value, window, cx);
                state.set_masked(secret, window, cx);
            });
        }
        self.loading_sync_fields = false;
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

    fn open_reset_local_data_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reset_error = None;
        self.reset_password_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        let view = cx.entity();
        let input = self.reset_password_input.clone();
        let initial_focus = std::cell::Cell::new(true);

        window.open_dialog(cx, move |dialog, window, cx| {
            if initial_focus.replace(false) {
                input.focus_handle(cx).focus(window, cx);
            }
            let error = view.read(cx).reset_error.clone();
            let save_view = view.clone();
            let ok_view = view.clone();
            let close_view = view.clone();
            let form = Form::new().child(
                Field::new()
                    .label(t!("settings.sync.reset.password_label"))
                    .child(
                        Input::new(&input)
                            .mask_toggle()
                            .content_type(InputContentType::Password),
                    ),
            );

            dialog
                .title(t!("settings.sync.reset.title"))
                .w(px(440.0))
                .child(
                    v_flex()
                        .gap_3()
                        .child(
                            Label::new(t!("settings.sync.reset.message"))
                                .text_sm()
                                .text_color(cx.theme().foreground),
                        )
                        .child(form)
                        .when_some(error, |el, error| {
                            el.child(Alert::error("sync-reset-error", error))
                        })
                        .child(
                            Label::new(t!("settings.sync.reset.hint"))
                                .text_xs()
                                .text_color(cx.theme().muted_foreground),
                        ),
                )
                .footer(
                    DialogFooter::new()
                        .child(crate::dialog_ui::close_button(
                            t!("settings.common.cancel"),
                            crate::dialog_ui::button_width(&[
                                t!("settings.common.cancel"),
                                t!("settings.sync.reset.confirm"),
                            ]),
                        ))
                        .child(
                            Button::new("sync-reset-confirm")
                                .w(crate::dialog_ui::button_width(&[
                                    t!("settings.common.cancel"),
                                    t!("settings.sync.reset.confirm"),
                                ]))
                                .label(t!("settings.sync.reset.confirm"))
                                .danger()
                                .on_click(move |_, window, cx| {
                                    let confirmed = save_view.update(cx, |this, cx| {
                                        this.save_reset_local_data_dialog(window, cx)
                                    });
                                    if confirmed {
                                        window.close_dialog(cx);
                                    }
                                }),
                        ),
                )
                .on_ok(move |_, window, cx| {
                    ok_view.update(cx, |this, cx| this.save_reset_local_data_dialog(window, cx))
                })
                .on_close(move |_, _, cx| {
                    close_view.update(cx, |this, cx| {
                        this.reset_error = None;
                        cx.notify();
                    });
                })
        });
    }

    fn save_reset_local_data_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let password = self.reset_password_input.read(cx).value().to_string();
        if password.is_empty() {
            self.reset_error = Some(t!("settings.error.master_password_required").to_string());
            cx.notify();
            return false;
        }
        self.reset_password_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.reset_error = None;
        self.emit_sync_request_with_password(SyncAction::ResetLocal, Some(password), cx);
        true
    }

    fn emit_sync_request(&mut self, action: SyncAction, cx: &mut Context<Self>) {
        self.emit_sync_request_with_password(action, None, cx);
    }

    fn emit_sync_request_with_password(
        &mut self,
        action: SyncAction,
        master_password: Option<String>,
        cx: &mut Context<Self>,
    ) {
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
        let master_password = match master_password {
            Some(password) => password,
            None => {
                if self.master_password.is_empty() {
                    if let Some(password) = self.account_vault.master_password() {
                        self.master_password = password.to_string();
                    }
                }
                self.master_password.clone()
            }
        };
        let credentials = SyncCredentials {
            webdav_password: self.webdav_password.clone(),
            webdav_token: self.webdav_token.clone(),
            s3_access_key: self.s3_access_key.clone(),
            s3_secret_key: self.s3_secret_key.clone(),
            master_password,
            previous_master_password: String::new(),
        };
        let stored = sync_service::StoredSyncCredentials::from_credentials(&credentials);
        if self.sync_saved_credentials.as_ref() != Some(&stored) {
            match sync_service::save_stored_credentials(&credentials) {
                Ok(used_file_fallback) => {
                    self.sync_saved_credentials = Some(stored);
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
        }
        if let Err(error) = self.manager.save() {
            tracing::error!("Failed to save settings: {error}");
        }
        self.sync_busy = true;
        self.sync_status = Some((
            match action {
                SyncAction::TestConnection => t!("settings.sync.status.testing"),
                SyncAction::SyncNow => t!("settings.sync.status.syncing"),
                SyncAction::Restore => t!("settings.sync.status.restoring"),
                SyncAction::Rekey => t!("settings.sync.status.rekeying"),
                SyncAction::ResetLocal => t!("settings.sync.status.resetting"),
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

    fn render_sync(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let backend = self.manager.settings().sync.backend.clone();
        let enabled = self.manager.settings().sync.enabled;
        let auto_sync = self.manager.settings().sync.auto_sync;
        let s3_path_style = self.manager.settings().sync.s3_path_style;
        let field_count = self.sync_field_count();
        let busy = self.sync_busy;

        let mut fields = v_flex().gap_3();
        for index in 0..field_count {
            let input = Input::new(&self.sync_inputs[index]);
            let input = if self.sync_field_is_secret(index) {
                input.mask_toggle().content_type(InputContentType::Password)
            } else {
                input
            };
            fields = fields.child(
                v_flex()
                    .gap_1()
                    .child(
                        Label::new(self.sync_field_label(index).to_string())
                            .id(SharedString::new(format!("sync-field-label-{index}")))
                            .text_xs()
                            .text_color(cx.theme().muted_foreground),
                    )
                    .child(input),
            );
        }

        let status_view = self.sync_status.as_ref().map(|(message, is_error)| {
            if *is_error {
                Alert::error("sync-status", message.clone())
            } else {
                Alert::success("sync-status", message.clone())
            }
            .into_any_element()
        });

        let warning_view = self
            .sync_warning
            .as_ref()
            .map(|warning| Alert::warning("sync-warning", warning.clone()).into_any_element());
        let mismatch_view = self.master_password_mismatch().then(|| {
            Alert::warning(
                "sync-password-mismatch",
                t!("settings.sync.warning.master_password_mismatch").to_string(),
            )
            .into_any_element()
        });

        v_flex()
            .gap_4()
            .child(
                Label::new(t!("settings.sync.hint"))
                    .text_xs()
                    .text_color(cx.theme().muted_foreground),
            )
            .children(mismatch_view)
            .child(
                GroupBox::new().title(t!("settings.sync.title")).child(
                    v_flex()
                        .gap_4()
                        .child(self.setting_row(
                            t!("settings.sync.backend.label"),
                            self.select_control(&self.backend_select),
                            cx,
                        ))
                        .child(fields)
                        .when(backend == "s3", |el| {
                            el.child(self.toggle_row(
                                "toggle-s3-path-style",
                                t!("settings.sync.s3_path_style"),
                                s3_path_style,
                                cx.listener(|this, checked, _, cx| {
                                    this.manager.settings_mut().sync.s3_path_style = *checked;
                                    this.persist(cx);
                                }),
                                cx,
                            ))
                        })
                        .child(self.toggle_row(
                            "toggle-sync-enabled",
                            t!("settings.sync.enable"),
                            enabled,
                            cx.listener(|this, checked, _, cx| {
                                this.manager.settings_mut().sync.enabled = *checked;
                                this.persist(cx);
                            }),
                            cx,
                        ))
                        .child(self.toggle_row(
                            "toggle-sync-auto",
                            t!("settings.sync.auto_sync"),
                            auto_sync,
                            cx.listener(|this, checked, _, cx| {
                                this.manager.settings_mut().sync.auto_sync = *checked;
                                this.persist(cx);
                            }),
                            cx,
                        ))
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(
                                    Button::new("sync-test-connection")
                                        .outline()
                                        .label(t!("settings.sync.action.test"))
                                        .disabled(busy)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.emit_sync_request(SyncAction::TestConnection, cx);
                                        })),
                                )
                                .child(
                                    Button::new("sync-now")
                                        .primary()
                                        .label(t!("settings.sync.action.sync_now"))
                                        .disabled(busy)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.emit_sync_request(SyncAction::SyncNow, cx);
                                        })),
                                )
                                .child(
                                    Button::new("sync-restore")
                                        .outline()
                                        .label(t!("settings.sync.action.restore"))
                                        .disabled(busy)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.emit_sync_request(SyncAction::Restore, cx);
                                        })),
                                )
                                .when(busy, |el| {
                                    el.child(
                                        Label::new(t!("settings.sync.busy"))
                                            .text_xs()
                                            .text_color(cx.theme().primary),
                                    )
                                }),
                        )
                        .children(status_view)
                        .children(warning_view)
                        .child(
                            Label::new(t!("settings.sync.footer_note"))
                                .text_xs()
                                .text_color(cx.theme().muted_foreground),
                        ),
                ),
            )
            .child(
                GroupBox::new()
                    .title(t!("settings.sync.reset.title"))
                    .child(
                        v_flex()
                            .gap_3()
                            .child(
                                Label::new(t!("settings.sync.reset.description"))
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground),
                            )
                            .child(
                                Button::new("sync-reset-local")
                                    .outline()
                                    .danger()
                                    .label(t!("settings.sync.reset.button"))
                                    .disabled(busy)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_reset_local_data_dialog(window, cx);
                                    })),
                            ),
                    ),
            )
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

impl Focusable for SettingsView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EventEmitter<SettingsEvent> for SettingsView {}

impl Render for SettingsView {
    fn render(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        let content = match self.active_section {
            SettingsSection::Appearance => self.render_appearance(cx).into_any_element(),
            SettingsSection::Terminal => self.render_terminal(cx).into_any_element(),
            SettingsSection::Ssh => self.render_ssh(cx).into_any_element(),
            SettingsSection::Accounts => self.render_accounts(cx).into_any_element(),
            SettingsSection::Sync => self.render_sync(cx).into_any_element(),
            SettingsSection::Mcp => self.render_mcp(cx).into_any_element(),
            SettingsSection::General => self.render_general(cx).into_any_element(),
        };

        h_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .track_focus(&self.focus_handle)
            .child(self.render_sidebar(cx))
            .child(
                div()
                    .id("settings-content")
                    .flex_1()
                    .min_w(px(0.0))
                    .h_full()
                    .p_6()
                    .overflow_y_scrollbar()
                    .child(content),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_index_check_history() {
        assert_eq!(index_check_history("10"), Ok(10));
        assert!(index_check_history("0").is_err());
        assert!(index_check_history("abc").is_err());
    }
}

#[cfg(test)]
mod ssh_settings_tests {
    use super::{algorithm_choices, algorithm_selected_indices, SSH_KEX_ALGORITHMS};

    #[test]
    fn ssh_keepalive_defaults_are_not_derived_from_field_defaults() {
        let settings = crate::settings::SettingsManager::new();
        let ssh = &settings.settings().ssh;
        assert_eq!(ssh.keepalive_interval_secs, 30);
        assert_eq!(ssh.inactivity_timeout_secs, 300);
    }

    #[test]
    fn algorithm_choices_keep_configured_custom_values() {
        let selected = vec![
            "curve25519-sha256".to_string(),
            "custom-kex@example.com".to_string(),
        ];
        let choices = algorithm_choices(SSH_KEX_ALGORITHMS, &selected);
        assert_eq!(choices[0].value, "curve25519-sha256");
        assert_eq!(
            choices.last().map(|choice| choice.value.as_str()),
            Some("custom-kex@example.com")
        );

        let indices = algorithm_selected_indices(&choices, &selected);
        assert_eq!(indices.len(), 2);
        assert_eq!(indices[0].row, 0);
        assert_eq!(indices[1].row, choices.len() - 1);
    }
}
