use gpui_kit::assets::IconName;
use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonVariants},
    dialog::DialogFooter,
    empty::{Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle},
    form::{Field, Form},
    h_flex,
    input::{Input, InputContentType, InputEvent, InputState, Textarea, TextareaState},
    label::Label,
    menu::{ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem},
    scroll::ScrollableElement,
    select::{Select, SelectEvent, SelectState},
    v_flex, ActiveTheme, IndexPath, Sizable, WindowExt,
};
use gpui_kit::{
    div, prelude::*, px, AnyElement, App, AppContext, Context, Entity, EventEmitter, FocusHandle,
    Focusable, InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Render, SharedString,
    Styled, Subscription, WeakEntity, Window,
};
use rabby_core::profile::{Profile, ProfileOptions, ProfileType};
use rabby_core::t;
use rabby_core::Account;
use rabby_sync::models::Group;
use std::collections::HashSet;

use crate::choice::Choice;
use crate::password_ime::PasswordImeBinding;
use crate::settings::SettingsView;

/// Events emitted by the Home page.
#[derive(Debug, Clone)]
pub enum HomeEvent {
    /// Open the given connection in a new workspace tab.
    Connect(Profile),
    /// Open an SFTP file browser tab for the given SSH profile.
    OpenSftp(Profile),
    /// The list of profiles changed and should be persisted.
    ProfilesChanged,
    /// Show the settings view.
    OpenSettings,
    /// Toggle the embedded MCP server on/off from the Home menu.
    ToggleMcp,
    /// Show the settings view on the MCP section.
    OpenMcpSettings,
}

/// View mode for the Home page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeViewMode {
    Grid,
    List,
}

type ProfileCallback = Box<dyn Fn(&Profile) + 'static>;

/// A home section: an optional group header with its connections and grid indices.
type HomeSection = (Option<Group>, Vec<(ConnectionItem, usize)>);

/// A connection item displayed on the Home page.
#[derive(Debug, Clone)]
pub struct ConnectionItem {
    pub profile: Profile,
    #[allow(dead_code)]
    pub group_name: Option<String>,
}

impl ConnectionItem {
    pub fn new(profile: Profile) -> Self {
        Self {
            profile,
            group_name: None,
        }
    }

    #[allow(dead_code)]
    pub fn with_group(mut self, group_name: &str) -> Self {
        self.group_name = Some(group_name.to_string());
        self
    }

    /// A short summary line (host/user for SSH, command for local, etc.).
    pub fn summary(&self) -> String {
        match &self.profile.options {
            rabby_core::profile::ProfileOptions::Ssh(ssh) => {
                let user = ssh.user.as_deref().unwrap_or("user");
                let port = ssh.port.map(|p| format!(":{}", p)).unwrap_or_default();
                format!("{}@{}{}", user, ssh.host, port)
            }
            rabby_core::profile::ProfileOptions::Local { command } => {
                command.clone().unwrap_or_else(|| "Local shell".to_string())
            }
            rabby_core::profile::ProfileOptions::Serial(serial) => {
                format!("{} @{} baud", serial.port, serial.baud_rate)
            }
            rabby_core::profile::ProfileOptions::Telnet(telnet) => {
                let port = telnet.port.map(|p| format!(":{}", p)).unwrap_or_default();
                format!("{}{}", telnet.host, port)
            }
        }
    }

    /// An icon character representing the connection type.
    pub fn type_icon(&self) -> &'static str {
        match self.profile.profile_type() {
            ProfileType::Ssh => "🖥",
            ProfileType::Local => "⌨",
            ProfileType::Serial => "🔌",
            ProfileType::Telnet => "🌐",
        }
    }
}

/// The Home page state.
pub struct HomeState {
    pub connections: Vec<ConnectionItem>,
    pub groups: Vec<Group>,
    pub accounts: Vec<Account>,
    pub search_query: String,
    pub view_mode: HomeViewMode,
}

impl HomeState {
    pub fn new() -> Self {
        Self {
            connections: Vec::new(),
            groups: Vec::new(),
            accounts: Vec::new(),
            search_query: String::new(),
            view_mode: HomeViewMode::Grid,
        }
    }

    /// Whether a non-empty search query is active.
    pub fn is_searching(&self) -> bool {
        !self.search_query.trim().is_empty()
    }

    /// Filter connections by the search query (name, host/IP, user, group).
    pub fn filtered_connections(&self) -> Vec<&ConnectionItem> {
        let query = self.search_query.trim().to_lowercase();
        self.connections
            .iter()
            .filter(|c| {
                if query.is_empty() {
                    return true;
                }
                let group_matches = c.profile.group_id.is_some_and(|group_id| {
                    self.groups.iter().any(|group| {
                        group.id == group_id && group.name.to_lowercase().contains(&query)
                    })
                });
                c.profile.name.to_lowercase().contains(&query)
                    || c.summary().to_lowercase().contains(&query)
                    || group_matches
            })
            .collect()
    }

    /// Get connections belonging to a specific group (None = ungrouped).
    #[allow(dead_code)]
    pub fn connections_for_group(&self, group_id: Option<uuid::Uuid>) -> Vec<&ConnectionItem> {
        self.connections
            .iter()
            .filter(|c| {
                let profile_group = c.profile.group_id;
                profile_group == group_id
            })
            .collect()
    }

    /// Add a profile.
    pub fn add_profile(&mut self, profile: Profile) {
        self.connections.push(ConnectionItem::new(profile));
    }

    /// Remove a profile by id.
    pub fn remove_profile(&mut self, id: uuid::Uuid) {
        self.connections.retain(|c| c.profile.id != id);
    }

    /// Add a group.
    pub fn add_group(&mut self, group: Group) {
        self.groups.push(group);
    }

    /// Remove a group (connections become ungrouped).
    pub fn remove_group(&mut self, id: uuid::Uuid) {
        self.groups.retain(|g| g.id != id);
        for conn in &mut self.connections {
            if conn.profile.group_id == Some(id) {
                conn.profile.group_id = None;
            }
        }
    }

    /// Rename a group.
    pub fn rename_group(&mut self, id: uuid::Uuid, new_name: &str) {
        if let Some(group) = self.groups.iter_mut().find(|g| g.id == id) {
            group.name = new_name.to_string();
        }
    }
}

impl Default for HomeState {
    fn default() -> Self {
        Self::new()
    }
}

type AccountSelect = SelectState<Vec<Choice<Option<uuid::Uuid>>>>;
type GroupSelect = SelectState<Vec<Choice<Option<uuid::Uuid>>>>;
type TypeSelect = SelectState<Vec<Choice<ProfileType>>>;

/// Render the profile's selected icon, falling back to the connection type glyph.
/// Build an unsaved SSH profile from a quick-connect string.
fn profile_from_quick_connect(spec: &str) -> anyhow::Result<Profile> {
    let spec = spec.trim();
    if spec.is_empty() {
        anyhow::bail!("empty connection string");
    }
    let (host, port, user) = rabby_ssh::parse_ssh_url(spec)?;
    let name = match &user {
        Some(user) => format!("{user}@{host}:{port}"),
        None => format!("{host}:{port}"),
    };
    let mut profile = Profile::new_ssh(name, host);
    if let ProfileOptions::Ssh(ref mut ssh) = profile.options {
        ssh.port = Some(port);
        ssh.user = user;
    }
    Ok(profile)
}

fn connection_icon_element(
    conn: &ConnectionItem,
    size: f32,
    large: bool,
    color: gpui_kit::Hsla,
) -> AnyElement {
    if let Some(icon) = crate::icons::render(conn.profile.icon.as_deref(), size, color) {
        return icon;
    }
    let glyph = div().text_color(color).child(conn.type_icon());
    if large {
        glyph.text_lg().into_any_element()
    } else {
        glyph.into_any_element()
    }
}

/// State for the create/rename group dialog.
#[derive(Debug, Clone)]
struct GroupDialog {
    /// Existing group id when renaming; `None` when creating a new group.
    group_id: Option<uuid::Uuid>,
    error: Option<String>,
    /// When set, the newly created group is assigned to this profile.
    assign_profile_id: Option<uuid::Uuid>,
}

fn profile_key(profile: &Profile) -> String {
    match &profile.options {
        ProfileOptions::Ssh(ssh) => format!(
            "ssh:{}@{}:{}",
            ssh.user.as_deref().unwrap_or(""),
            ssh.host.to_lowercase(),
            ssh.port.unwrap_or(22)
        ),
        ProfileOptions::Local { command } => {
            format!("local:{}", command.clone().unwrap_or_default())
        }
        ProfileOptions::Serial(serial) => format!("serial:{}", serial.port),
        ProfileOptions::Telnet(telnet) => {
            format!("telnet:{}:{}", telnet.host, telnet.port.unwrap_or(23))
        }
    }
}

/// Payload dragged between connection cards/rows and group headers.
#[derive(Clone)]
struct DraggedProfile {
    id: uuid::Uuid,
}

/// Small preview rendered while dragging a connection.
struct DragGhost {
    name: String,
}

impl Render for DragGhost {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded(px(4.0))
            .bg(cx.theme().primary)
            .text_color(cx.theme().primary_foreground)
            .text_sm()
            .child(self.name.clone())
    }
}

/// The Home page GPUI view (FR-H01..H05, FR-A01..A04, FR-G01..G05).
pub struct HomeView {
    state: HomeState,
    focus_handle: FocusHandle,
    /// Search field.
    search_input: Entity<InputState>,
    /// Connection form text fields.
    form_name: Entity<InputState>,
    form_host: Entity<InputState>,
    form_port: Entity<InputState>,
    form_user: Entity<InputState>,
    form_key_path: Entity<InputState>,
    form_password: Entity<InputState>,
    form_jump_host: Entity<InputState>,
    form_login_script: Entity<TextareaState>,
    form_local_forwards: Entity<TextareaState>,
    form_serial_port: Entity<InputState>,
    form_baud_rate: Entity<InputState>,
    form_data_bits: Entity<InputState>,
    form_parity: Entity<InputState>,
    form_stop_bits: Entity<InputState>,
    form_flow_control: Entity<InputState>,
    /// Connection form select controls.
    form_type_select: Entity<TypeSelect>,
    form_account_select: Entity<AccountSelect>,
    form_group_select: Entity<GroupSelect>,
    form_type: ProfileType,
    form_account_id: Option<uuid::Uuid>,
    form_group_id: Option<uuid::Uuid>,
    form_icon: Option<String>,
    form_error: Option<String>,
    /// Whether advanced connection fields are expanded in the dialog.
    form_show_more: bool,
    /// Profile id being edited; `None` when creating a new connection.
    editing_profile_id: Option<uuid::Uuid>,
    /// Group dialog input and state.
    group_name_input: Entity<InputState>,
    group_dialog: Option<GroupDialog>,
    /// Groups whose connections are hidden in the home list.
    collapsed_groups: HashSet<uuid::Uuid>,
    /// Whether the ungrouped section is collapsed.
    ungrouped_collapsed: bool,
    /// Callback invoked when a connection is activated (one-click connect).
    on_connect: Option<ProfileCallback>,
    /// Sync status for the status bar (FR-F17).
    sync_status: Option<SyncStatusInfo>,
    /// Whether the embedded MCP server is enabled (shown in the Home menu).
    mcp_enabled: bool,
    /// Vault for credential lookup (FR-HC01/HC02).
    #[allow(dead_code)]
    vault: Option<rabby_core::Vault>,
    /// Transient status/error message shown under the search bar.
    status_message: Option<String>,
    /// Profile currently selected via keyboard navigation.
    selected_profile: Option<uuid::Uuid>,
    /// Settings view used to verify the master password before modifying
    /// saved connections while the vault is locked.
    settings_view: Option<WeakEntity<SettingsView>>,
    /// Master password input for the connection authorization dialog.
    auth_password_input: Entity<InputState>,
    auth_error: Option<String>,
    pending_auth_action: Option<PendingAuthAction>,
    /// Keeps IME composition off while password inputs are focused.
    #[allow(dead_code)]
    password_ime: Vec<PasswordImeBinding>,
    _subscriptions: Vec<Subscription>,
}

/// Context menu actions available for a connection (FR-A02).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum ContextMenuAction {
    Connect,
    OpenSftp,
    Edit,
    Clone,
    MoveToGroup,
    Delete,
}

/// A connection action waiting for master-password verification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingAuthAction {
    Edit(uuid::Uuid),
    Delete(uuid::Uuid),
    MoveToGroup(uuid::Uuid),
}

/// Sync status information for the status bar (FR-F17).
#[derive(Debug, Clone)]
pub struct SyncStatusInfo {
    pub enabled: bool,
    #[allow(dead_code)]
    pub last_sync: Option<String>,
    pub message: String,
    pub is_error: bool,
}

impl HomeView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("home.search.placeholder"))
                .clean_on_escape()
        });
        let form_name = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t!("home.connection.placeholder.name"))
        });
        let form_host = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t!("home.connection.placeholder.host"))
        });
        let form_port = cx.new(|cx| InputState::new(window, cx).placeholder("22"));
        let form_user = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t!("home.connection.placeholder.user"))
        });
        let form_key_path =
            cx.new(|cx| InputState::new(window, cx).placeholder("~/.ssh/id_ed25519"));
        let form_password = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("home.connection.placeholder.password"))
                .masked(true)
        });
        let auth_password_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("settings.accounts.placeholder.master_password"))
                .masked(true)
        });
        let form_jump_host = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t!("home.connection.placeholder.jump_host"))
        });
        let form_login_script = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(3)
                .placeholder(t!("home.connection.placeholder.login_script"))
        });
        let form_local_forwards = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(2)
                .placeholder(t!("home.connection.placeholder.local_forwards"))
        });
        let form_serial_port = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t!("home.connection.placeholder.serial_port"))
        });
        let form_baud_rate = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t!("home.connection.placeholder.baud_rate"))
        });
        let form_data_bits = cx.new(|cx| InputState::new(window, cx).placeholder("8"));
        let form_parity = cx.new(|cx| InputState::new(window, cx).placeholder("none"));
        let form_stop_bits = cx.new(|cx| InputState::new(window, cx).placeholder("1"));
        let form_flow_control = cx.new(|cx| InputState::new(window, cx).placeholder("none"));
        let type_options = vec![
            Choice::new(t!("home.connection.type.ssh"), ProfileType::Ssh),
            Choice::new(t!("home.connection.type.serial"), ProfileType::Serial),
            Choice::new(t!("home.connection.type.telnet"), ProfileType::Telnet),
        ];
        let form_type_select = cx.new(|cx| {
            SelectState::new(type_options, Some(IndexPath::default().row(0)), window, cx)
        });
        let form_account_select = cx
            .new(|cx| SelectState::new(Vec::<Choice<Option<uuid::Uuid>>>::new(), None, window, cx));
        let form_group_select = cx
            .new(|cx| SelectState::new(Vec::<Choice<Option<uuid::Uuid>>>::new(), None, window, cx));
        let group_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t!("home.group.name_placeholder")));

        let mut subscriptions = Vec::new();
        subscriptions.push(
            cx.subscribe(&search_input, |this, input, event: &InputEvent, cx| {
                match event {
                    InputEvent::Change => {
                        this.state.search_query = input.read(cx).value().to_string();
                        // Keep the first match selected so Enter connects it.
                        this.selected_profile = this.filtered_ids().first().copied();
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => {
                        if this.selected_profile.is_none() {
                            this.selected_profile = this.filtered_ids().first().copied();
                        }
                        if this.activate_selected(cx) {
                            cx.stop_propagation();
                        }
                    }
                    _ => {}
                }
            }),
        );
        subscriptions.push(cx.subscribe(
            &form_type_select,
            |this, select, _event: &SelectEvent<Vec<Choice<ProfileType>>>, cx| {
                if let Some(value) = select.read(cx).selected_value() {
                    this.form_type = *value;
                    if *value == ProfileType::Ssh && this.form_icon.is_none() {
                        this.form_icon = Some("linux".to_string());
                    }
                }
                cx.notify();
            },
        ));
        subscriptions.push(cx.subscribe(
            &form_account_select,
            |this, select, _event: &SelectEvent<Vec<Choice<Option<uuid::Uuid>>>>, cx| {
                if let Some(value) = select.read(cx).selected_value() {
                    this.form_account_id = *value;
                }
                cx.notify();
            },
        ));
        subscriptions.push(cx.subscribe(
            &form_group_select,
            |this, select, _event: &SelectEvent<Vec<Choice<Option<uuid::Uuid>>>>, cx| {
                if let Some(value) = select.read(cx).selected_value() {
                    this.form_group_id = *value;
                }
                cx.notify();
            },
        ));

        let password_ime = vec![
            PasswordImeBinding::bind(&form_password, window, cx),
            PasswordImeBinding::bind(&auth_password_input, window, cx),
        ];

        Self {
            state: HomeState::new(),
            focus_handle: cx.focus_handle(),
            search_input,
            form_name,
            form_host,
            form_port,
            form_user,
            form_key_path,
            form_password,
            form_jump_host,
            form_login_script,
            form_local_forwards,
            form_serial_port,
            form_baud_rate,
            form_data_bits,
            form_parity,
            form_stop_bits,
            form_flow_control,
            form_type_select,
            form_account_select,
            form_group_select,
            form_type: ProfileType::Ssh,
            form_account_id: None,
            form_group_id: None,
            form_icon: None,
            form_error: None,
            form_show_more: false,
            editing_profile_id: None,
            group_name_input,
            group_dialog: None,
            collapsed_groups: HashSet::new(),
            ungrouped_collapsed: false,
            on_connect: None,
            sync_status: None,
            mcp_enabled: false,
            vault: None,
            status_message: None,
            selected_profile: None,
            settings_view: None,
            auth_password_input,
            auth_error: None,
            pending_auth_action: None,
            password_ime,
            _subscriptions: subscriptions,
        }
    }

    /// Refresh localized placeholders and select labels after a language change.
    pub fn refresh_placeholders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_input.update(cx, |state, cx| {
            state.set_placeholder(t!("home.search.placeholder"), window, cx);
        });
        self.form_name.update(cx, |state, cx| {
            state.set_placeholder(t!("home.connection.placeholder.name"), window, cx);
        });
        self.form_host.update(cx, |state, cx| {
            state.set_placeholder(t!("home.connection.placeholder.host"), window, cx);
        });
        self.form_user.update(cx, |state, cx| {
            state.set_placeholder(t!("home.connection.placeholder.user"), window, cx);
        });
        self.form_password.update(cx, |state, cx| {
            state.set_placeholder(t!("home.connection.placeholder.password"), window, cx);
        });
        self.form_jump_host.update(cx, |state, cx| {
            state.set_placeholder(t!("home.connection.placeholder.jump_host"), window, cx);
        });
        self.form_login_script.update(cx, |state, cx| {
            state.set_placeholder(t!("home.connection.placeholder.login_script"), window, cx);
        });
        self.form_local_forwards.update(cx, |state, cx| {
            state.set_placeholder(t!("home.connection.placeholder.local_forwards"), window, cx);
        });
        self.form_serial_port.update(cx, |state, cx| {
            state.set_placeholder(t!("home.connection.placeholder.serial_port"), window, cx);
        });
        self.form_baud_rate.update(cx, |state, cx| {
            state.set_placeholder(t!("home.connection.placeholder.baud_rate"), window, cx);
        });
        self.group_name_input.update(cx, |state, cx| {
            state.set_placeholder(t!("home.group.name_placeholder"), window, cx);
        });
        let type_options = vec![
            Choice::new(t!("home.connection.type.ssh"), ProfileType::Ssh),
            Choice::new(t!("home.connection.type.serial"), ProfileType::Serial),
            Choice::new(t!("home.connection.type.telnet"), ProfileType::Telnet),
        ];
        let type_index = match self.form_type {
            ProfileType::Ssh | ProfileType::Local => 0,
            ProfileType::Serial => 1,
            ProfileType::Telnet => 2,
        };
        self.form_type_select.update(cx, |state, cx| {
            state.set_items(type_options, window, cx);
            state.set_selected_index(Some(IndexPath::default().row(type_index)), window, cx);
        });
        self.refresh_form_selects(self.form_account_id, self.form_group_id, window, cx);
    }

    pub fn state(&self) -> &HomeState {
        &self.state
    }

    pub fn state_mut(&mut self) -> &mut HomeState {
        &mut self.state
    }

    /// Replace the saved accounts available to the SSH connection form.
    pub fn set_accounts(&mut self, accounts: Vec<Account>, cx: &mut Context<Self>) {
        self.state.accounts = accounts;
        cx.notify();
    }

    /// Attach the settings view used for master-password verification.
    pub fn set_settings_view(&mut self, settings_view: WeakEntity<SettingsView>) {
        self.settings_view = Some(settings_view);
    }

    /// Drop local saved connections, groups and accounts (used when resetting
    /// local data before restoring from remote sync).
    pub fn clear_synced_data(&mut self, cx: &mut Context<Self>) {
        self.state.connections.clear();
        self.state.groups.clear();
        self.state.accounts.clear();
        self.selected_profile = None;
        self.collapsed_groups.clear();
        self.status_message = None;
        cx.notify();
    }

    #[allow(dead_code)]
    pub fn with_on_connect(mut self, f: impl Fn(&Profile) + 'static) -> Self {
        self.on_connect = Some(Box::new(f));
        self
    }

    /// Attach a vault for credential lookup (FR-HC01/HC02).
    #[allow(dead_code)]
    pub fn with_vault(mut self, vault: rabby_core::Vault) -> Self {
        self.vault = Some(vault);
        self
    }

    /// Look up a stored credential for a profile (FR-HC01).
    ///
    /// Returns the secret if the vault is unlocked and contains an entry
    /// for the profile's id. Credentials are never logged in plaintext.
    #[allow(dead_code)]
    pub fn lookup_credential(&self, profile: &Profile) -> Option<rabby_core::Secret> {
        let vault = self.vault.as_ref()?;
        if !vault.is_unlocked() {
            return None;
        }
        // Credentials are stored under the profile's UUID string.
        vault.get(&profile.id.to_string()).cloned()
    }

    /// Store a credential for a profile (FR-HC02).
    #[allow(dead_code)]
    pub fn store_credential(
        &mut self,
        profile: &Profile,
        secret: rabby_core::Secret,
    ) -> anyhow::Result<()> {
        let vault = self
            .vault
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("No vault configured"))?;
        vault.put(&profile.id.to_string(), secret)?;
        Ok(())
    }

    /// Whether a vault is attached and unlocked.
    #[allow(dead_code)]
    pub fn has_vault(&self) -> bool {
        self.vault
            .as_ref()
            .map(|v| v.is_unlocked())
            .unwrap_or(false)
    }

    /// Show a transient status message under the search bar.
    pub fn set_status_message(&mut self, message: String, cx: &mut Context<Self>) {
        self.status_message = Some(message);
        cx.notify();
    }

    /// Set the sync status shown in the status bar (FR-F17).
    pub fn set_sync_status(&mut self, status: SyncStatusInfo, cx: &mut Context<Self>) {
        self.sync_status = Some(status);
        cx.notify();
    }

    /// Current sync status shown in the workspace status bar.
    pub fn sync_status(&self) -> Option<&SyncStatusInfo> {
        self.sync_status.as_ref()
    }

    /// Reflect whether the embedded MCP server is enabled in the Home menu.
    pub fn set_mcp_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.mcp_enabled != enabled {
            self.mcp_enabled = enabled;
            cx.notify();
        }
    }

    /// Whether the embedded MCP server is currently enabled.
    pub fn mcp_enabled(&self) -> bool {
        self.mcp_enabled
    }

    /// Focus the home view so keyboard navigation works.
    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    fn filtered_ids(&self) -> Vec<uuid::Uuid> {
        self.state
            .filtered_connections()
            .iter()
            .map(|item| item.profile.id)
            .collect()
    }

    /// Move the keyboard selection through the filtered connection list.
    pub fn move_selection(&mut self, delta: i32, cx: &mut Context<Self>) {
        let ids = self.filtered_ids();
        if ids.is_empty() {
            self.selected_profile = None;
            cx.notify();
            return;
        }
        let current = self
            .selected_profile
            .and_then(|id| ids.iter().position(|candidate| *candidate == id));
        let next = match current {
            Some(index) => ((index as i32 + delta).rem_euclid(ids.len() as i32)) as usize,
            None if delta > 0 => 0,
            None => ids.len() - 1,
        };
        self.selected_profile = Some(ids[next]);
        cx.notify();
    }

    /// Connect to the keyboard-selected connection, if any.
    pub fn activate_selected(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.selected_profile else {
            return false;
        };
        let Some(profile) = self
            .state
            .connections
            .iter()
            .find(|item| item.profile.id == id)
            .map(|item| item.profile.clone())
        else {
            return false;
        };
        self.connect(&profile, cx);
        true
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event.keystroke.key.as_str() {
            "down" => {
                self.move_selection(1, cx);
                cx.stop_propagation();
            }
            "up" => {
                self.move_selection(-1, cx);
                cx.stop_propagation();
            }
            "enter" => {
                if self.activate_selected(cx) {
                    cx.stop_propagation();
                }
            }
            "escape" if !self.state.search_query.is_empty() => {
                self.state.search_query.clear();
                self.selected_profile = self.filtered_ids().first().copied();
                let input = self.search_input.clone();
                input.update(cx, |state, cx| {
                    state.set_value(String::new(), window, cx);
                });
                cx.notify();
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    fn connect(&mut self, profile: &Profile, cx: &mut Context<Self>) {
        if let Some(ref f) = self.on_connect {
            f(profile);
        }
        cx.emit(HomeEvent::Connect(profile.clone()));
    }

    fn open_sftp(&mut self, profile: &Profile, cx: &mut Context<Self>) {
        cx.emit(HomeEvent::OpenSftp(profile.clone()));
    }

    fn set_form_text(
        &self,
        input: &Entity<InputState>,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        input.update(cx, |state, cx| {
            state.set_value(value.to_string(), window, cx)
        });
    }

    fn refresh_form_selects(
        &mut self,
        account_id: Option<uuid::Uuid>,
        group_id: Option<uuid::Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut account_options = vec![Choice::new(
            t!("home.account_dropdown.none").to_string(),
            None,
        )];
        for account in &self.state.accounts {
            account_options.push(Choice::new(
                format!("{} (@{})", account.name, account.username),
                Some(account.id),
            ));
        }
        let selected_account = account_options
            .iter()
            .position(|choice| choice.value == account_id)
            .unwrap_or(0);

        let mut group_options = vec![Choice::new(t!("home.group.ungrouped").to_string(), None)];
        for group in &self.state.groups {
            group_options.push(Choice::new(group.name.clone(), Some(group.id)));
        }
        let selected_group = group_options
            .iter()
            .position(|choice| choice.value == group_id)
            .unwrap_or(0);

        self.form_account_select.update(cx, |state, cx| {
            state.set_items(account_options, window, cx);
            state.set_selected_index(Some(IndexPath::default().row(selected_account)), window, cx);
        });
        self.form_group_select.update(cx, |state, cx| {
            state.set_items(group_options, window, cx);
            state.set_selected_index(Some(IndexPath::default().row(selected_group)), window, cx);
        });
    }

    /// Open the quick-connect dialog (`user@host:port` / `ssh://user@host:port`).
    fn open_quick_connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity();
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t!("home.quick_connect.placeholder"))
        });
        let initial_focus = std::cell::Cell::new(true);
        let error: std::rc::Rc<std::cell::RefCell<Option<String>>> = Default::default();
        window.open_dialog(cx, move |dialog, window, cx| {
            if initial_focus.replace(false) {
                input.focus_handle(cx).focus(window, cx);
            }
            let message = error.borrow().clone();
            let input_for_click = input.clone();
            let input_for_ok = input.clone();
            let error_for_click = error.clone();
            let error_for_ok = error.clone();
            let view_for_click = view.clone();
            let view_for_ok = view.clone();
            dialog
                .title(t!("home.quick_connect.title").to_string())
                .w(px(420.0))
                .child(
                    v_flex()
                        .gap_3()
                        .child(Label::new(t!("home.quick_connect.hint")))
                        .child(Input::new(&input))
                        .when_some(message, |el, message| {
                            el.child(Alert::error("quick-connect-error", message))
                        }),
                )
                .footer(
                    DialogFooter::new()
                        .child(crate::dialog_ui::close_button(
                            t!("home.common.cancel"),
                            crate::dialog_ui::button_width(&[
                                t!("home.common.cancel"),
                                t!("home.quick_connect.submit"),
                            ]),
                        ))
                        .child(
                            Button::new("quick-connect-submit")
                                .w(crate::dialog_ui::button_width(&[
                                    t!("home.common.cancel"),
                                    t!("home.quick_connect.submit"),
                                ]))
                                .label(t!("home.quick_connect.submit"))
                                .primary()
                                .on_click(move |_, window, cx| {
                                    let spec = input_for_click.read(cx).value().to_string();
                                    match profile_from_quick_connect(&spec) {
                                        Ok(profile) => {
                                            window.close_dialog(cx);
                                            view_for_click.update(cx, |this, cx| {
                                                this.connect(&profile, cx);
                                            });
                                        }
                                        Err(error) => {
                                            *error_for_click.borrow_mut() = Some(
                                                t!(
                                                    "home.quick_connect.invalid",
                                                    error = format!("{error:#}")
                                                )
                                                .to_string(),
                                            );
                                            window.refresh();
                                        }
                                    }
                                }),
                        ),
                )
                .on_ok(move |_, window, cx| {
                    let spec = input_for_ok.read(cx).value().to_string();
                    match profile_from_quick_connect(&spec) {
                        Ok(profile) => {
                            window.close_dialog(cx);
                            view_for_ok.update(cx, |this, cx| {
                                this.connect(&profile, cx);
                            });
                            true
                        }
                        Err(error) => {
                            *error_for_ok.borrow_mut() = Some(
                                t!("home.quick_connect.invalid", error = format!("{error:#}"))
                                    .to_string(),
                            );
                            window.refresh();
                            false
                        }
                    }
                })
        });
    }

    fn open_connection_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing_profile_id = None;
        self.form_error = None;
        self.form_show_more = false;
        self.form_type = ProfileType::Ssh;
        self.form_account_id = None;
        self.form_group_id = None;
        self.form_icon = Some("linux".to_string());
        self.set_form_text(&self.form_name, "", window, cx);
        self.set_form_text(&self.form_host, "", window, cx);
        self.set_form_text(&self.form_port, "22", window, cx);
        self.set_form_text(&self.form_user, "", window, cx);
        self.set_form_text(&self.form_key_path, "", window, cx);
        self.set_form_text(&self.form_password, "", window, cx);
        self.set_form_text(&self.form_jump_host, "", window, cx);
        self.form_login_script
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.form_local_forwards
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.set_form_text(&self.form_serial_port, "", window, cx);
        self.set_form_text(&self.form_baud_rate, "115200", window, cx);
        self.set_form_text(&self.form_data_bits, "8", window, cx);
        self.set_form_text(&self.form_parity, "none", window, cx);
        self.set_form_text(&self.form_stop_bits, "1", window, cx);
        self.set_form_text(&self.form_flow_control, "none", window, cx);
        self.form_type_select.update(cx, |state, cx| {
            state.set_selected_index(Some(IndexPath::default().row(0)), window, cx);
        });
        self.refresh_form_selects(None, None, window, cx);
        self.show_connection_dialog(window, cx);
        cx.notify();
    }

    fn master_password_required(&self, cx: &App) -> bool {
        self.settings_view
            .as_ref()
            .and_then(|weak| weak.upgrade())
            .map(|settings| settings.read(cx).needs_master_password())
            .unwrap_or(false)
    }

    fn prompt_master_password(
        &mut self,
        action: PendingAuthAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.auth_error = None;
        self.pending_auth_action = Some(action);
        self.auth_password_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        let view = cx.entity();
        let input = self.auth_password_input.clone();
        let initial_focus = std::cell::Cell::new(true);

        window.open_dialog(cx, move |dialog, window, cx| {
            if initial_focus.replace(false) {
                input.focus_handle(cx).focus(window, cx);
            }
            let error = view.read(cx).auth_error.clone();
            let save_view = view.clone();
            let ok_view = view.clone();
            let close_view = view.clone();
            let form = Form::new().child(
                Field::new()
                    .label(t!("home.auth.field.master_password"))
                    .child(
                        Input::new(&input)
                            .mask_toggle()
                            .content_type(InputContentType::Password),
                    ),
            );

            dialog
                .title(t!("home.auth.title"))
                .w(px(420.0))
                .child(
                    v_flex()
                        .gap_3()
                        .child(form)
                        .when_some(error, |el, error| {
                            el.child(Alert::error("home-auth-error", error))
                        })
                        .child(
                            Label::new(t!("home.auth.hint"))
                                .text_xs()
                                .text_color(cx.theme().muted_foreground),
                        ),
                )
                .footer(
                    DialogFooter::new()
                        .child(crate::dialog_ui::close_button(
                            t!("home.common.cancel"),
                            crate::dialog_ui::button_width(&[
                                t!("home.common.cancel"),
                                t!("home.auth.confirm"),
                            ]),
                        ))
                        .child(
                            Button::new("home-auth-confirm")
                                .w(crate::dialog_ui::button_width(&[
                                    t!("home.common.cancel"),
                                    t!("home.auth.confirm"),
                                ]))
                                .label(t!("home.auth.confirm"))
                                .primary()
                                .on_click(move |_, window, cx| {
                                    let verified = save_view.update(cx, |this, cx| {
                                        this.submit_master_password(window, cx)
                                    });
                                    if verified {
                                        window.close_dialog(cx);
                                    }
                                }),
                        ),
                )
                .on_ok(move |_, window, cx| {
                    ok_view.update(cx, |this, cx| this.submit_master_password(window, cx))
                })
                .on_close(move |_, _, cx| {
                    close_view.update(cx, |this, cx| {
                        this.pending_auth_action = None;
                        this.auth_error = None;
                        cx.notify();
                    });
                })
        });
    }

    fn submit_master_password(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let password = self.auth_password_input.read(cx).value().to_string();
        if password.is_empty() {
            self.auth_error = Some(t!("home.auth.error.password_required").to_string());
            cx.notify();
            return false;
        }
        let Some(settings_view) = self.settings_view.as_ref().and_then(|weak| weak.upgrade())
        else {
            self.auth_error = Some(t!("home.auth.error.unavailable").to_string());
            cx.notify();
            return false;
        };
        let result = settings_view.update(cx, |settings, cx| {
            settings.verify_master_password(&password, cx)
        });
        match result {
            Ok(()) => {
                self.auth_password_input
                    .update(cx, |state, cx| state.set_value("", window, cx));
                self.auth_error = None;
                let action = self.pending_auth_action.take();
                if let Some(action) = action {
                    let view = cx.entity();
                    window.defer(cx, move |window, cx| {
                        view.update(cx, |this, cx| this.perform_auth_action(action, window, cx));
                    });
                }
                cx.notify();
                true
            }
            Err(error) => {
                self.auth_error = Some(format!("{error:#}"));
                cx.notify();
                false
            }
        }
    }

    fn perform_auth_action(
        &mut self,
        action: PendingAuthAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            PendingAuthAction::Edit(profile_id) => {
                self.begin_edit_profile_authorized(profile_id, window, cx)
            }
            PendingAuthAction::Delete(profile_id) => {
                self.confirm_delete_profile_authorized(profile_id, window, cx)
            }
            PendingAuthAction::MoveToGroup(profile_id) => {
                self.open_group_picker_authorized(profile_id, window, cx)
            }
        }
    }

    fn begin_edit_profile(
        &mut self,
        profile_id: uuid::Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.master_password_required(cx) {
            self.prompt_master_password(PendingAuthAction::Edit(profile_id), window, cx);
            return;
        }
        self.begin_edit_profile_authorized(profile_id, window, cx);
    }

    fn begin_edit_profile_authorized(
        &mut self,
        profile_id: uuid::Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(profile) = self
            .state
            .connections
            .iter()
            .find(|item| item.profile.id == profile_id)
            .map(|item| item.profile.clone())
        else {
            return;
        };
        let group_id = profile
            .group_id
            .filter(|gid| self.state.groups.iter().any(|group| group.id == *gid));
        let icon = profile
            .icon
            .clone()
            .filter(|id| crate::icons::find(id).is_some());
        self.form_show_more = false;
        self.set_form_text(&self.form_name, &profile.name, window, cx);
        self.form_account_id = None;
        self.form_type = profile.profile_type();
        match &profile.options {
            ProfileOptions::Local { .. } => {
                self.status_message = Some(t!("home.status.only_ssh_editable").to_string());
                cx.notify();
                return;
            }
            ProfileOptions::Ssh(ssh) => {
                self.set_form_text(&self.form_host, &ssh.host, window, cx);
                self.set_form_text(
                    &self.form_port,
                    &ssh.port.unwrap_or(22).to_string(),
                    window,
                    cx,
                );
                self.set_form_text(
                    &self.form_user,
                    ssh.user.as_deref().unwrap_or(""),
                    window,
                    cx,
                );
                self.set_form_text(
                    &self.form_key_path,
                    ssh.private_key_path.as_deref().unwrap_or(""),
                    window,
                    cx,
                );
                self.set_form_text(
                    &self.form_password,
                    ssh.password.as_deref().unwrap_or(""),
                    window,
                    cx,
                );
                self.set_form_text(
                    &self.form_jump_host,
                    ssh.jump_host.as_deref().unwrap_or(""),
                    window,
                    cx,
                );
                self.form_login_script.update(cx, |state, cx| {
                    state.set_value(ssh.login_script.join("\n"), window, cx)
                });
                self.form_local_forwards.update(cx, |state, cx| {
                    state.set_value(ssh.local_forwards.join("\n"), window, cx)
                });
                self.form_account_id = ssh.account_id;
                self.form_icon = icon.clone().or_else(|| Some("linux".to_string()));
            }
            ProfileOptions::Serial(serial) => {
                self.form_icon = icon.clone();
                self.set_form_text(&self.form_serial_port, &serial.port, window, cx);
                self.set_form_text(
                    &self.form_baud_rate,
                    &serial.baud_rate.to_string(),
                    window,
                    cx,
                );
                self.set_form_text(
                    &self.form_data_bits,
                    &serial.data_bits.unwrap_or(8).to_string(),
                    window,
                    cx,
                );
                self.set_form_text(
                    &self.form_parity,
                    serial.parity.as_deref().unwrap_or("none"),
                    window,
                    cx,
                );
                self.set_form_text(
                    &self.form_stop_bits,
                    &serial.stop_bits.unwrap_or(1).to_string(),
                    window,
                    cx,
                );
                self.set_form_text(
                    &self.form_flow_control,
                    serial.flow_control.as_deref().unwrap_or("none"),
                    window,
                    cx,
                );
            }
            ProfileOptions::Telnet(telnet) => {
                self.form_icon = icon.clone();
                self.set_form_text(&self.form_host, &telnet.host, window, cx);
                self.set_form_text(
                    &self.form_port,
                    &telnet.port.unwrap_or(23).to_string(),
                    window,
                    cx,
                );
            }
        }
        self.form_group_id = group_id;
        self.form_error = None;
        self.editing_profile_id = Some(profile_id);
        let type_index = match self.form_type {
            ProfileType::Ssh | ProfileType::Local => 0,
            ProfileType::Serial => 1,
            ProfileType::Telnet => 2,
        };
        self.form_type_select.update(cx, |state, cx| {
            state.set_selected_index(Some(IndexPath::default().row(type_index)), window, cx);
        });
        self.refresh_form_selects(self.form_account_id, group_id, window, cx);
        self.show_connection_dialog(window, cx);
        cx.notify();
    }

    fn reset_connection_form(&mut self, cx: &mut Context<Self>) {
        self.editing_profile_id = None;
        self.form_error = None;
        self.form_show_more = false;
        self.form_account_id = None;
        self.form_group_id = None;
        self.form_icon = None;
        cx.notify();
    }

    /// Open the icon selection panel for the connection form.
    fn open_icon_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity();
        window.open_dialog(cx, move |dialog, _window, cx| {
            let selected = view.read(cx).form_icon.clone();
            let mut grid = div().flex().flex_wrap().gap_2().w_full();
            for icon in crate::icons::OS_ICONS {
                let is_selected = selected.as_deref() == Some(icon.id);
                let color = if is_selected {
                    cx.theme().primary
                } else {
                    cx.theme().foreground
                };
                let graphic = crate::icons::render(Some(icon.id), 24.0, color)
                    .unwrap_or_else(|| div().into_any_element());
                let tile_view = view.clone();
                let icon_id = icon.id.to_string();
                grid = grid.child(
                    v_flex()
                        .id(SharedString::new(format!("icon-choice-{}", icon.id)))
                        .w(px(72.0))
                        .p_2()
                        .gap_1()
                        .items_center()
                        .rounded(cx.theme().radius)
                        .border_1()
                        .border_color(if is_selected {
                            cx.theme().primary
                        } else {
                            cx.theme().border
                        })
                        .cursor_pointer()
                        .hover(|style| style.bg(cx.theme().muted))
                        .on_click(move |_, window, cx| {
                            let icon_id = icon_id.clone();
                            tile_view.update(cx, |this, cx| {
                                this.form_icon = Some(icon_id);
                                cx.notify();
                            });
                            window.close_dialog(cx);
                        })
                        .child(graphic)
                        .child(Label::new(icon.label).text_xs()),
                );
            }
            dialog
                .title(t!("home.connection.icon_picker_title").to_string())
                .w(px(460.0))
                .child(grid)
                .footer(DialogFooter::new().child(crate::dialog_ui::close_button(
                    t!("home.common.cancel"),
                    crate::dialog_ui::button_width(&[t!("home.common.cancel")]),
                )))
        });
    }

    fn show_connection_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity();
        let name = self.form_name.clone();
        let host = self.form_host.clone();
        let port = self.form_port.clone();
        let user = self.form_user.clone();
        let key_path = self.form_key_path.clone();
        let password = self.form_password.clone();
        let jump_host = self.form_jump_host.clone();
        let login_script = self.form_login_script.clone();
        let local_forwards = self.form_local_forwards.clone();
        let serial_port = self.form_serial_port.clone();
        let baud_rate = self.form_baud_rate.clone();
        let data_bits = self.form_data_bits.clone();
        let parity = self.form_parity.clone();
        let stop_bits = self.form_stop_bits.clone();
        let flow_control = self.form_flow_control.clone();
        let type_select = self.form_type_select.clone();
        let account_select = self.form_account_select.clone();
        let group_select = self.form_group_select.clone();
        let initial_focus = std::cell::Cell::new(true);

        window.open_dialog(cx, move |dialog, window, cx| {
            if initial_focus.replace(false) {
                host.focus_handle(cx).focus(window, cx);
            }
            let (error, is_editing, connection_type, show_more, current_icon) = {
                let this = view.read(cx);
                (
                    this.form_error.clone(),
                    this.editing_profile_id.is_some(),
                    this.form_type,
                    this.form_show_more,
                    this.form_icon.clone(),
                )
            };
            let title = if is_editing {
                t!("home.connection.form_title_edit").to_string()
            } else {
                t!("home.connection.form_title_new").to_string()
            };
            let save_label = if is_editing {
                t!("home.connection.save_changes").to_string()
            } else {
                t!("home.connection.save").to_string()
            };
            let save_view = view.clone();
            let ok_view = view.clone();
            let close_view = view.clone();
            let more_view = view.clone();

            let icon_trigger_view = view.clone();
            let icon_id = if connection_type == ProfileType::Ssh {
                current_icon.clone().or_else(|| Some("linux".to_string()))
            } else {
                None
            };
            let mut type_control = h_flex().w_full().gap_2().items_center();
            type_control = type_control.child(Select::new(&type_select).flex_1());
            if let Some(icon_id) = icon_id.clone() {
                let icon_label = crate::icons::find(&icon_id)
                    .map(|icon| icon.label)
                    .unwrap_or("Linux");
                let icon_graphic = crate::icons::render(Some(&icon_id), 16.0, cx.theme().primary)
                    .unwrap_or_else(|| div().into_any_element());
                type_control = type_control.child(
                    h_flex()
                        .id("connection-icon-picker-trigger")
                        .h(px(30.0))
                        .px_2()
                        .gap_1()
                        .items_center()
                        .flex_shrink_0()
                        .rounded(cx.theme().radius)
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().background)
                        .cursor_pointer()
                        .hover(|style| style.bg(cx.theme().muted))
                        .on_click(move |_, window, cx| {
                            let icon_trigger_view = icon_trigger_view.clone();
                            icon_trigger_view.update(cx, |this, cx| {
                                this.open_icon_picker(window, cx);
                            });
                        })
                        .child(icon_graphic)
                        .child(Label::new(icon_label).text_xs()),
                );
            }
            let mut form = Form::new()
                .layout(gpui_kit::Axis::Horizontal)
                .label_width(px(100.0))
                .child(
                    Field::new()
                        .label(t!("home.connection.field.name"))
                        .child(Input::new(&name)),
                )
                .child(
                    Field::new()
                        .label(t!("home.connection.field.type"))
                        .child(type_control),
                );
            match connection_type {
                ProfileType::Ssh | ProfileType::Local => {
                    form = form
                        .child(
                            Field::new()
                                .label(t!("home.connection.field.host"))
                                .child(Input::new(&host)),
                        )
                        .child(
                            Field::new()
                                .label(t!("home.connection.field.port"))
                                .child(Input::new(&port)),
                        )
                        .child(
                            Field::new()
                                .label(t!("home.connection.field.user"))
                                .child(Input::new(&user)),
                        )
                        .child(
                            Field::new()
                                .label(t!("home.connection.field.password"))
                                .child(Input::new(&password).mask_toggle()),
                        );
                    if show_more {
                        form = form
                            .child(
                                Field::new()
                                    .label(t!("home.connection.field.private_key"))
                                    .child(Input::new(&key_path)),
                            )
                            .child(
                                Field::new()
                                    .label(t!("home.connection.field.account"))
                                    .child(Select::new(&account_select).w_full()),
                            )
                            .child(
                                Field::new()
                                    .label(t!("home.connection.field.jump_host"))
                                    .child(Input::new(&jump_host)),
                            )
                            .child(
                                Field::new()
                                    .label(t!("home.connection.field.login_script"))
                                    .child(Textarea::new(&login_script).h(px(72.0))),
                            )
                            .child(
                                Field::new()
                                    .label(t!("home.connection.field.local_forwards"))
                                    .child(Textarea::new(&local_forwards).h(px(56.0))),
                            );
                    }
                }
                ProfileType::Serial => {
                    form = form
                        .child(
                            Field::new()
                                .label(t!("home.connection.field.serial_port"))
                                .child(Input::new(&serial_port)),
                        )
                        .child(
                            Field::new()
                                .label(t!("home.connection.field.baud_rate"))
                                .child(Input::new(&baud_rate)),
                        );
                    if show_more {
                        form = form
                            .child(
                                Field::new()
                                    .label(t!("home.connection.field.data_bits"))
                                    .child(Input::new(&data_bits)),
                            )
                            .child(
                                Field::new()
                                    .label(t!("home.connection.field.parity"))
                                    .child(Input::new(&parity)),
                            )
                            .child(
                                Field::new()
                                    .label(t!("home.connection.field.stop_bits"))
                                    .child(Input::new(&stop_bits)),
                            )
                            .child(
                                Field::new()
                                    .label(t!("home.connection.field.flow_control"))
                                    .child(Input::new(&flow_control)),
                            );
                    }
                }
                ProfileType::Telnet => {
                    form = form
                        .child(
                            Field::new()
                                .label(t!("home.connection.field.host"))
                                .child(Input::new(&host)),
                        )
                        .child(
                            Field::new()
                                .label(t!("home.connection.field.port"))
                                .child(Input::new(&port)),
                        );
                }
            }
            form = form.child(
                Field::new()
                    .label(t!("home.connection.field.group"))
                    .child(Select::new(&group_select).w_full()),
            );

            dialog
                .title(title)
                .w(px(440.0))
                .child(
                    v_flex()
                        .gap_3()
                        .when_some(error, |el, error| {
                            el.child(Alert::error("connection-form-error", error))
                        })
                        .child(
                            div()
                                .id("connection-form-scroll")
                                .w_full()
                                .h(px(if show_more { 440.0 } else { 340.0 }))
                                .pr(px(12.0))
                                .overflow_y_scrollbar()
                                .child(form),
                        )
                        .child(
                            Button::new("connection-form-more-toggle")
                                .ghost()
                                .small()
                                .label(if show_more {
                                    t!("home.connection.less").to_string()
                                } else {
                                    t!("home.connection.more").to_string()
                                })
                                .on_click(move |_, window, cx| {
                                    let more_view = more_view.clone();
                                    more_view.update(cx, |this, cx| {
                                        this.form_show_more = !this.form_show_more;
                                        cx.notify();
                                    });
                                    window.refresh();
                                }),
                        )
                        .child(
                            Label::new(t!("home.connection.form_hint"))
                                .text_xs()
                                .text_color(cx.theme().muted_foreground),
                        ),
                )
                .footer(
                    DialogFooter::new()
                        .child(crate::dialog_ui::close_button(
                            t!("home.common.cancel"),
                            crate::dialog_ui::button_width(&[
                                t!("home.common.cancel"),
                                save_label.as_str(),
                            ]),
                        ))
                        .child(
                            Button::new("form-save")
                                .w(crate::dialog_ui::button_width(&[
                                    t!("home.common.cancel"),
                                    save_label.as_str(),
                                ]))
                                .label(save_label)
                                .primary()
                                .on_click(move |_, window, cx| {
                                    let saved = save_view
                                        .update(cx, |this, cx| this.submit_connection_form(cx));
                                    if saved {
                                        window.close_dialog(cx);
                                    }
                                }),
                        ),
                )
                .on_ok(move |_, _, cx| {
                    ok_view.update(cx, |this, cx| this.submit_connection_form(cx))
                })
                .on_close(move |_, _, cx| {
                    close_view.update(cx, |this, cx| this.reset_connection_form(cx));
                })
        });
    }

    fn submit_connection_form(&mut self, cx: &mut Context<Self>) -> bool {
        let name_value = self.form_name.read(cx).value().trim().to_string();
        let icon = match self.form_type {
            ProfileType::Ssh => self.form_icon.clone().or_else(|| Some("linux".to_string())),
            _ => None,
        };
        let group_id = match self.form_group_id {
            Some(group_id) => {
                if self.state.groups.iter().any(|group| group.id == group_id) {
                    Some(group_id)
                } else {
                    self.form_error = Some(t!("home.error.group_missing").to_string());
                    cx.notify();
                    return false;
                }
            }
            None => None,
        };

        let (name_default, options) = match self.form_type {
            ProfileType::Local | ProfileType::Ssh => {
                let host = self.form_host.read(cx).value().trim().to_string();
                if host.is_empty() {
                    self.form_error = Some(t!("home.error.host_required").to_string());
                    cx.notify();
                    return false;
                }
                let port = match self.form_port.read(cx).value().trim() {
                    "" => None,
                    value => match value.parse::<u16>() {
                        Ok(port) if port > 0 => Some(port),
                        _ => {
                            self.form_error = Some(t!("home.error.port_invalid").to_string());
                            cx.notify();
                            return false;
                        }
                    },
                };
                let selected_account = match self.form_account_id {
                    Some(account_id) => {
                        match self
                            .state
                            .accounts
                            .iter()
                            .find(|account| account.id == account_id)
                            .cloned()
                        {
                            Some(account) => Some(account),
                            None => {
                                self.form_error =
                                    Some(t!("home.error.account_missing").to_string());
                                cx.notify();
                                return false;
                            }
                        }
                    }
                    None => None,
                };
                let user = if let Some(ref account) = selected_account {
                    account.username.clone()
                } else {
                    self.form_user.read(cx).value().trim().to_string()
                };
                let key_path = if selected_account.is_some() {
                    String::new()
                } else {
                    self.form_key_path.read(cx).value().trim().to_string()
                };
                let password = if selected_account.is_some() {
                    String::new()
                } else {
                    self.form_password.read(cx).value().to_string()
                };
                let account_id = selected_account.as_ref().map(|account| account.id);
                let jump_host_value = self.form_jump_host.read(cx).value().trim().to_string();
                let login_script: Vec<String> = self
                    .form_login_script
                    .read(cx)
                    .value()
                    .lines()
                    .map(|line| line.trim().to_string())
                    .filter(|line| !line.is_empty())
                    .collect();
                let local_forwards: Vec<String> = self
                    .form_local_forwards
                    .read(cx)
                    .value()
                    .lines()
                    .map(|line| line.trim().to_string())
                    .filter(|line| !line.is_empty())
                    .collect();
                for spec in &local_forwards {
                    if rabby_ssh::parse_forward_spec(spec).is_err() {
                        self.form_error = Some(
                            t!("home.error.local_forward_invalid", spec = spec.as_str())
                                .to_string(),
                        );
                        cx.notify();
                        return false;
                    }
                }
                (
                    host.clone(),
                    ProfileOptions::Ssh(rabby_core::profile::SshOptions {
                        host,
                        port,
                        user: if user.is_empty() { None } else { Some(user) },
                        private_key_path: if key_path.is_empty() {
                            None
                        } else {
                            Some(key_path)
                        },
                        password: if password.is_empty() {
                            None
                        } else {
                            Some(password)
                        },
                        jump_host: if jump_host_value.is_empty() {
                            None
                        } else {
                            Some(jump_host_value)
                        },
                        login_script,
                        local_forwards,
                        account_id,
                        private_key_passphrase: None,
                    }),
                )
            }
            ProfileType::Serial => {
                let serial_port = self.form_serial_port.read(cx).value().trim().to_string();
                if serial_port.is_empty() {
                    self.form_error = Some(t!("home.error.serial_port_required").to_string());
                    cx.notify();
                    return false;
                }
                let baud_rate = match self.form_baud_rate.read(cx).value().trim() {
                    "" => 115200,
                    value => match value.parse::<u32>() {
                        Ok(baud) if baud > 0 => baud,
                        _ => {
                            self.form_error =
                                Some(t!("home.error.serial_baud_invalid").to_string());
                            cx.notify();
                            return false;
                        }
                    },
                };
                let data_bits_value = self.form_data_bits.read(cx).value().trim().to_string();
                let data_bits = match data_bits_value.as_str() {
                    "" => Some(8),
                    value => match value.parse::<u8>() {
                        Ok(bits @ 5..=8) => Some(bits),
                        _ => {
                            self.form_error =
                                Some(t!("home.error.serial_data_bits_invalid").to_string());
                            cx.notify();
                            return false;
                        }
                    },
                };
                let stop_bits_value = self.form_stop_bits.read(cx).value().trim().to_string();
                let stop_bits = match stop_bits_value.as_str() {
                    "" => Some(1),
                    "1" => Some(1),
                    "2" => Some(2),
                    _ => {
                        self.form_error =
                            Some(t!("home.error.serial_stop_bits_invalid").to_string());
                        cx.notify();
                        return false;
                    }
                };
                let parity_value = self
                    .form_parity
                    .read(cx)
                    .value()
                    .trim()
                    .to_ascii_lowercase();
                let parity = match parity_value.as_str() {
                    "" | "none" => None,
                    "odd" => Some("odd".to_string()),
                    "even" => Some("even".to_string()),
                    _ => {
                        self.form_error = Some(t!("home.error.serial_parity_invalid").to_string());
                        cx.notify();
                        return false;
                    }
                };
                let flow_value = self
                    .form_flow_control
                    .read(cx)
                    .value()
                    .trim()
                    .to_ascii_lowercase();
                let flow_control = match flow_value.as_str() {
                    "" | "none" => None,
                    "hardware" => Some("hardware".to_string()),
                    "software" => Some("software".to_string()),
                    _ => {
                        self.form_error = Some(t!("home.error.serial_flow_invalid").to_string());
                        cx.notify();
                        return false;
                    }
                };
                (
                    serial_port.clone(),
                    ProfileOptions::Serial(rabby_core::profile::SerialOptions {
                        port: serial_port,
                        baud_rate,
                        data_bits,
                        stop_bits,
                        parity,
                        flow_control,
                    }),
                )
            }
            ProfileType::Telnet => {
                let host = self.form_host.read(cx).value().trim().to_string();
                if host.is_empty() {
                    self.form_error = Some(t!("home.error.host_required").to_string());
                    cx.notify();
                    return false;
                }
                let port = match self.form_port.read(cx).value().trim() {
                    "" => None,
                    value => match value.parse::<u16>() {
                        Ok(port) if port > 0 => Some(port),
                        _ => {
                            self.form_error = Some(t!("home.error.port_invalid").to_string());
                            cx.notify();
                            return false;
                        }
                    },
                };
                (
                    host.clone(),
                    ProfileOptions::Telnet(rabby_core::profile::TelnetOptions { host, port }),
                )
            }
        };

        let name = if name_value.is_empty() {
            name_default
        } else {
            name_value
        };

        if let Some(editing_id) = self.editing_profile_id {
            if let Some(item) = self
                .state
                .connections
                .iter_mut()
                .find(|item| item.profile.id == editing_id)
            {
                item.profile.name = name;
                item.profile.options = options;
                item.profile.group_id = group_id;
                item.profile.icon = icon;
                item.profile.touch();
            }
            self.status_message = Some(t!("home.status.connection_updated").to_string());
        } else {
            let mut profile = Profile::with_options(name, options);
            profile.icon = icon;
            profile.group_id = group_id;
            self.state.add_profile(profile);
            self.status_message = Some(t!("home.status.connection_saved").to_string());
        }

        self.reset_connection_form(cx);
        cx.emit(HomeEvent::ProfilesChanged);
        cx.notify();
        true
    }

    fn show_group_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity();
        let input = self.group_name_input.clone();
        let initial_focus = std::cell::Cell::new(true);

        window.open_dialog(cx, move |dialog, window, cx| {
            if initial_focus.replace(false) {
                input.focus_handle(cx).focus(window, cx);
            }
            let (is_rename, error) = {
                let this = view.read(cx);
                match &this.group_dialog {
                    Some(dialog) => (dialog.group_id.is_some(), dialog.error.clone()),
                    None => (false, None),
                }
            };
            let title = if is_rename {
                t!("home.group.rename_title").to_string()
            } else {
                t!("home.group.new_title").to_string()
            };
            let save_view = view.clone();
            let ok_view = view.clone();
            let close_view = view.clone();

            dialog
                .title(title)
                .w(px(340.0))
                .child(
                    v_flex()
                        .gap_3()
                        .child(Input::new(&input))
                        .when_some(error, |el, error| {
                            el.child(Alert::error("group-dialog-error", error))
                        })
                        .child(
                            Label::new(t!("home.group.dialog_hint"))
                                .text_xs()
                                .text_color(cx.theme().muted_foreground),
                        ),
                )
                .footer(
                    DialogFooter::new()
                        .child(crate::dialog_ui::close_button(
                            t!("home.common.cancel"),
                            crate::dialog_ui::button_width(&[
                                t!("home.common.cancel"),
                                t!("home.common.save"),
                            ]),
                        ))
                        .child(
                            Button::new("group-dialog-save")
                                .w(crate::dialog_ui::button_width(&[
                                    t!("home.common.cancel"),
                                    t!("home.common.save"),
                                ]))
                                .label(t!("home.common.save"))
                                .primary()
                                .on_click(move |_, window, cx| {
                                    let saved = save_view
                                        .update(cx, |this, cx| this.submit_group_dialog(cx));
                                    if saved {
                                        window.close_dialog(cx);
                                    }
                                }),
                        ),
                )
                .on_ok(move |_, _, cx| ok_view.update(cx, |this, cx| this.submit_group_dialog(cx)))
                .on_close(move |_, _, cx| {
                    close_view.update(cx, |this, cx| {
                        this.group_dialog = None;
                        cx.notify();
                    });
                })
        });
    }

    fn begin_new_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.group_dialog = Some(GroupDialog {
            group_id: None,
            error: None,
            assign_profile_id: None,
        });
        self.set_form_text(&self.group_name_input, "", window, cx);
        self.show_group_dialog(window, cx);
        cx.notify();
    }

    fn begin_rename_group(
        &mut self,
        group_id: uuid::Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(group) = self.state.groups.iter().find(|group| group.id == group_id) else {
            return;
        };
        let name = group.name.clone();
        self.group_dialog = Some(GroupDialog {
            group_id: Some(group_id),
            error: None,
            assign_profile_id: None,
        });
        self.set_form_text(&self.group_name_input, &name, window, cx);
        self.show_group_dialog(window, cx);
        cx.notify();
    }

    fn open_new_group_for_profile(
        &mut self,
        profile_id: uuid::Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.group_dialog = Some(GroupDialog {
            group_id: None,
            error: None,
            assign_profile_id: Some(profile_id),
        });
        self.set_form_text(&self.group_name_input, "", window, cx);
        self.show_group_dialog(window, cx);
        cx.notify();
    }

    fn submit_group_dialog(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(dialog) = self.group_dialog.clone() else {
            return true;
        };
        let name = self.group_name_input.read(cx).value().trim().to_string();
        if name.is_empty() {
            if let Some(dialog) = &mut self.group_dialog {
                dialog.error = Some(t!("home.error.group_name_required").to_string());
            }
            cx.notify();
            return false;
        }
        let duplicate = self.state.groups.iter().any(|group| {
            Some(group.id) != dialog.group_id && group.name.eq_ignore_ascii_case(&name)
        });
        if duplicate {
            if let Some(dialog) = &mut self.group_dialog {
                dialog.error = Some(t!("home.error.group_exists").to_string());
            }
            cx.notify();
            return false;
        }

        if let Some(group_id) = dialog.group_id {
            self.state.rename_group(group_id, &name);
            self.status_message = Some(t!("home.status.group_renamed", name = name));
        } else {
            let group = Group::new(&name);
            let group_id = group.id;
            self.state.add_group(group);
            if let Some(profile_id) = dialog.assign_profile_id {
                if let Some(item) = self
                    .state
                    .connections
                    .iter_mut()
                    .find(|item| item.profile.id == profile_id)
                {
                    item.profile.group_id = Some(group_id);
                    item.profile.touch();
                }
            }
            self.status_message = Some(t!("home.status.group_created", name = name));
        }
        self.group_dialog = None;
        cx.emit(HomeEvent::ProfilesChanged);
        cx.notify();
        true
    }

    fn toggle_group_collapsed(&mut self, group_id: uuid::Uuid, cx: &mut Context<Self>) {
        if !self.collapsed_groups.insert(group_id) {
            self.collapsed_groups.remove(&group_id);
        }
        cx.notify();
    }

    fn toggle_ungrouped_collapsed(&mut self, cx: &mut Context<Self>) {
        self.ungrouped_collapsed = !self.ungrouped_collapsed;
        cx.notify();
    }

    fn delete_group(&mut self, group_id: uuid::Uuid, cx: &mut Context<Self>) {
        let name = self
            .state
            .groups
            .iter()
            .find(|group| group.id == group_id)
            .map(|group| group.name.clone())
            .unwrap_or_default();
        self.state.remove_group(group_id);
        self.collapsed_groups.remove(&group_id);
        self.status_message = Some(t!("home.status.group_deleted", name = name));
        cx.emit(HomeEvent::ProfilesChanged);
        cx.notify();
    }

    /// Ask for confirmation before deleting a group and ungrouping its
    /// connections.
    fn confirm_delete_group(
        &mut self,
        group_id: uuid::Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = self
            .state
            .groups
            .iter()
            .find(|group| group.id == group_id)
            .map(|group| group.name.clone())
        else {
            return;
        };
        let view = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let confirm_view = view.clone();
            alert
                .title(t!("home.group.delete_confirm_title").to_string())
                .description(t!("home.group.delete_confirm_message", name = name))
                .confirm()
                .ok_text(t!("home.context.delete").to_string())
                .cancel_text(t!("home.common.cancel").to_string())
                .ok_variant(gpui_kit::component::button::ButtonVariant::Danger)
                .on_ok(move |_, _, cx| {
                    confirm_view.update(cx, |this, cx| {
                        this.delete_group(group_id, cx);
                    });
                    true
                })
        });
    }

    fn open_group_picker(
        &mut self,
        profile_id: uuid::Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.master_password_required(cx) {
            self.prompt_master_password(PendingAuthAction::MoveToGroup(profile_id), window, cx);
            return;
        }
        self.open_group_picker_authorized(profile_id, window, cx);
    }

    fn open_group_picker_authorized(
        &mut self,
        profile_id: uuid::Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.entity();
        let groups: Vec<(uuid::Uuid, String)> = self
            .state
            .groups
            .iter()
            .map(|group| (group.id, group.name.clone()))
            .collect();

        window.open_dialog(cx, move |dialog, _, _| {
            let none_view = view.clone();
            let mut options = v_flex().gap_1().child(
                Button::new("group-pick-none")
                    .ghost()
                    .w_full()
                    .label(t!("home.group.ungrouped"))
                    .on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        none_view.update(cx, |this, cx| {
                            this.assign_profile_to_group(profile_id, None, cx);
                        });
                    }),
            );
            for (group_id, name) in groups.clone() {
                let group_view = view.clone();
                options = options.child(
                    Button::new(SharedString::new(format!("group-pick-{group_id}")))
                        .ghost()
                        .w_full()
                        .label(name)
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            group_view.update(cx, |this, cx| {
                                this.assign_profile_to_group(profile_id, Some(group_id), cx);
                            });
                        }),
                );
            }
            let new_view = view.clone();
            options = options.child(
                Button::new("group-pick-new")
                    .ghost()
                    .w_full()
                    .label(t!("home.group.new_and_move"))
                    .on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        new_view.update(cx, |this, cx| {
                            this.open_new_group_for_profile(profile_id, window, cx);
                        });
                    }),
            );

            dialog
                .title(t!("home.group.move_title").to_string())
                .w(px(320.0))
                .child(options)
                .footer(DialogFooter::new().child(crate::dialog_ui::close_button(
                    t!("home.common.cancel"),
                    crate::dialog_ui::button_width(&[t!("home.common.cancel")]),
                )))
        });
    }

    /// Reorder a dragged profile to after the drop target and adopt its group.
    fn drop_profile_on_profile(
        &mut self,
        dragged_id: uuid::Uuid,
        target_id: uuid::Uuid,
        cx: &mut Context<Self>,
    ) {
        if dragged_id == target_id {
            return;
        }
        let Some(from) = self
            .state
            .connections
            .iter()
            .position(|item| item.profile.id == dragged_id)
        else {
            return;
        };
        let item = self.state.connections.remove(from);
        let Some(to) = self
            .state
            .connections
            .iter()
            .position(|item| item.profile.id == target_id)
        else {
            self.state.connections.push(item);
            cx.emit(HomeEvent::ProfilesChanged);
            cx.notify();
            return;
        };
        let mut item = item;
        item.profile.group_id = self.state.connections[to].profile.group_id;
        item.profile.sort_index = self.state.connections[to].profile.sort_index;
        item.profile.touch();
        self.state
            .connections
            .insert((to + 1).min(self.state.connections.len()), item);
        cx.emit(HomeEvent::ProfilesChanged);
        cx.notify();
    }

    fn assign_profile_to_group(
        &mut self,
        profile_id: uuid::Uuid,
        group_id: Option<uuid::Uuid>,
        cx: &mut Context<Self>,
    ) {
        if let Some(item) = self
            .state
            .connections
            .iter_mut()
            .find(|item| item.profile.id == profile_id)
        {
            item.profile.group_id = group_id;
            item.profile.touch();
        }
        let group_name = group_id
            .and_then(|gid| {
                self.state
                    .groups
                    .iter()
                    .find(|group| group.id == gid)
                    .map(|group| group.name.clone())
            })
            .unwrap_or_else(|| t!("home.group.ungrouped").to_string());
        self.status_message = Some(t!("home.status.moved_to_group", group = group_name));
        cx.emit(HomeEvent::ProfilesChanged);
        cx.notify();
    }

    fn import_openssh_config(&mut self, cx: &mut Context<Self>) {
        let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
        else {
            self.status_message = Some(t!("home.error.home_dir_unavailable").to_string());
            cx.notify();
            return;
        };
        let path = std::path::PathBuf::from(home).join(".ssh").join("config");
        let hosts = match rabby_ssh::parse_openssh_config(&path) {
            Ok(hosts) => hosts,
            Err(error) => {
                self.status_message = Some(t!("home.error.ssh_config_unreadable", error = error));
                cx.notify();
                return;
            }
        };

        let existing: HashSet<String> = self
            .state
            .connections
            .iter()
            .map(|item| profile_key(&item.profile))
            .collect();
        let mut added = 0usize;
        for profile in rabby_ssh::openssh_hosts_to_profiles(&hosts) {
            if existing.contains(&profile_key(&profile)) {
                continue;
            }
            self.state.add_profile(profile);
            added += 1;
        }

        if added > 0 {
            self.status_message = Some(t!("home.status.ssh_config_imported", added = added));
            cx.emit(HomeEvent::ProfilesChanged);
        } else {
            self.status_message = Some(t!("home.status.ssh_config_no_new").to_string());
        }
        cx.notify();
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let view_menu = view.clone();
        let view_toggle = view.clone();
        h_flex()
            .h(px(48.0))
            .flex_none()
            .gap_2()
            .px_4()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().sidebar)
            .child(div().flex_1())
            .child(
                Button::new("home-local-terminal")
                    .outline()
                    .small()
                    .label(t!("home.action.local_terminal"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let profile =
                            Profile::new_local(t!("home.profile.local_terminal_name").to_string());
                        this.connect(&profile, cx);
                    })),
            )
            .child(
                Button::new("home-quick-connect")
                    .outline()
                    .small()
                    .label(t!("home.action.quick_connect"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_quick_connect(window, cx);
                    })),
            )
            .child(
                Button::new("home-import-ssh")
                    .outline()
                    .small()
                    .label(t!("home.action.import_ssh"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.import_openssh_config(cx);
                    })),
            )
            .child(
                Button::new("home-new-connection")
                    .primary()
                    .small()
                    .label(t!("home.action.new_connection"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_connection_form(window, cx);
                    })),
            )
            .child(
                Button::new("home-mcp")
                    .outline()
                    .small()
                    .icon(IconName::Bot)
                    .label(if self.mcp_enabled {
                        t!("home.action.mcp_enabled")
                    } else {
                        t!("home.action.mcp_disabled")
                    })
                    .dropdown_menu(move |menu, _, _| {
                        let view_menu = view_menu.clone();
                        let view_toggle = view_toggle.clone();
                        menu.item(PopupMenuItem::new(t!("home.action.mcp_settings")).on_click(
                            move |_, _, cx| {
                                view_menu.update(cx, |_, cx| {
                                    cx.emit(HomeEvent::OpenMcpSettings);
                                });
                            },
                        ))
                        .separator()
                        .item(
                            PopupMenuItem::new(t!("home.action.mcp")).on_click(move |_, _, cx| {
                                view_toggle.update(cx, |_, cx| {
                                    cx.emit(HomeEvent::ToggleMcp);
                                });
                            }),
                        )
                    }),
            )
            .child(
                Button::new("home-settings")
                    .outline()
                    .small()
                    .label(t!("home.action.settings"))
                    .on_click(cx.listener(|_this, _, _, cx| {
                        cx.emit(HomeEvent::OpenSettings);
                    })),
            )
    }

    fn render_search_bar(
        &self,
        total: usize,
        matched: usize,
        view_mode: HomeViewMode,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let count_label = if self.state.is_searching() && matched != total {
            t!("home.count.filtered", matched = matched, total = total).to_string()
        } else {
            t!("home.count.connections", count = total).to_string()
        };
        v_flex()
            .px_3()
            .pt_3()
            .pb_1()
            .gap_2()
            .child(
                Input::new(&self.search_input)
                    .cleanable(true)
                    .prefix(gpui_kit::component::Icon::new(IconName::Search)),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Label::new(count_label)
                            .text_xs()
                            .text_color(cx.theme().muted_foreground),
                    )
                    .child(
                        Button::new("home-new-group")
                            .ghost()
                            .xsmall()
                            .label(t!("home.action.new_group"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.begin_new_group(window, cx);
                            })),
                    )
                    .child(
                        Button::new("home-toggle-view")
                            .ghost()
                            .xsmall()
                            .label(match view_mode {
                                HomeViewMode::Grid => t!("home.action.switch_to_list"),
                                HomeViewMode::List => t!("home.action.switch_to_grid"),
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.view_mode = match this.state.view_mode {
                                    HomeViewMode::Grid => HomeViewMode::List,
                                    HomeViewMode::List => HomeViewMode::Grid,
                                };
                                cx.notify();
                            })),
                    )
                    .when_some(self.status_message.clone(), |el, message| {
                        el.child(Label::new(message).text_xs().text_color(cx.theme().primary))
                    }),
            )
    }

    fn render_empty_state(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div().w_full().py_20().child(
            Empty::new()
                .header(
                    EmptyHeader::new()
                        .media(
                            EmptyMedia::new()
                                .with_variant(EmptyMediaVariant::Icon)
                                .child(gpui_kit::component::Icon::new(IconName::Terminal)),
                        )
                        .title(EmptyTitle::new().child(t!("home.empty.title")))
                        .description(
                            EmptyDescription::new()
                                .child(t!("home.empty.hint"))
                                .child(t!("home.empty.local_hint")),
                        ),
                )
                .text_color(cx.theme().foreground),
        )
    }

    fn render_no_results(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div().w_full().py_20().child(
            Empty::new()
                .header(
                    EmptyHeader::new()
                        .media(
                            EmptyMedia::new()
                                .with_variant(EmptyMediaVariant::Icon)
                                .child(gpui_kit::component::Icon::new(IconName::Search)),
                        )
                        .title(EmptyTitle::new().child(t!("home.search.no_results")))
                        .description(EmptyDescription::new().child(t!(
                            "home.search.no_results_hint",
                            query = self.state.search_query.trim()
                        ))),
                )
                .text_color(cx.theme().foreground),
        )
    }

    fn build_sections(
        groups: &[Group],
        connections: &[(ConnectionItem, usize)],
        hide_empty_groups: bool,
    ) -> Vec<HomeSection> {
        let mut sections = Vec::new();
        let mut assigned = vec![false; connections.len()];
        for group in groups {
            let items: Vec<(ConnectionItem, usize)> = connections
                .iter()
                .enumerate()
                .filter(|(index, (item, _))| {
                    let matched = item.profile.group_id == Some(group.id);
                    if matched {
                        assigned[*index] = true;
                    }
                    matched
                })
                .map(|(_, item)| item.clone())
                .collect();
            if hide_empty_groups && items.is_empty() {
                continue;
            }
            sections.push((Some(group.clone()), items));
        }
        let ungrouped: Vec<(ConnectionItem, usize)> = connections
            .iter()
            .enumerate()
            .filter(|(index, _)| !assigned[*index])
            .map(|(_, item)| item.clone())
            .collect();
        if !ungrouped.is_empty() || (groups.is_empty() && !hide_empty_groups) {
            sections.push((None, ungrouped));
        }
        sections
    }

    fn render_sections(
        &self,
        sections: &[HomeSection],
        view_mode: HomeViewMode,
        has_groups: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_searching = self.state.is_searching();
        v_flex()
            .gap_4()
            .children(sections.iter().map(|(group, items)| {
                let collapsed = match group {
                    Some(group) => !is_searching && self.collapsed_groups.contains(&group.id),
                    None => !is_searching && has_groups && self.ungrouped_collapsed,
                };
                let header: AnyElement = match group {
                    Some(group) => {
                        let group_id = group.id;
                        let name = group.name.clone();
                        let count = items.len();
                        h_flex()
                            .gap_2()
                            .items_center()
                            .mb_2()
                            .on_drop(cx.listener(move |this, dragged: &DraggedProfile, _, cx| {
                                this.assign_profile_to_group(dragged.id, Some(group_id), cx);
                            }))
                            .child(
                                h_flex()
                                    .id(SharedString::new(format!("group-toggle-{group_id}")))
                                    .gap_2()
                                    .items_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_group_collapsed(group_id, cx);
                                    }))
                                    .child(
                                        gpui_kit::component::Icon::new(if collapsed {
                                            IconName::ChevronRight
                                        } else {
                                            IconName::ChevronDown
                                        })
                                        .xsmall()
                                        .text_color(cx.theme().primary),
                                    )
                                    .child(
                                        div()
                                            .text_color(cx.theme().primary)
                                            .text_base()
                                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                            .child(name),
                                    )
                                    .child(
                                        Label::new(t!("home.count.connections", count = count))
                                            .id(SharedString::new(format!(
                                                "group-count-{group_id}"
                                            )))
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground),
                                    ),
                            )
                            .child(div().flex_1())
                            .child(
                                Button::new(SharedString::new(format!("group-rename-{group_id}")))
                                    .ghost()
                                    .xsmall()
                                    .label(t!("home.context.rename"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.begin_rename_group(group_id, window, cx);
                                    })),
                            )
                            .child(
                                Button::new(SharedString::new(format!("group-delete-{group_id}")))
                                    .ghost()
                                    .xsmall()
                                    .label(t!("home.context.delete"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.confirm_delete_group(group_id, window, cx);
                                    })),
                            )
                            .into_any_element()
                    }
                    None => {
                        if has_groups {
                            h_flex()
                                .gap_2()
                                .items_center()
                                .mb_2()
                                .on_drop(cx.listener(|this, dragged: &DraggedProfile, _, cx| {
                                    this.assign_profile_to_group(dragged.id, None, cx);
                                }))
                                .child(
                                    h_flex()
                                        .id("ungrouped-toggle")
                                        .gap_2()
                                        .items_center()
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_ungrouped_collapsed(cx);
                                        }))
                                        .child(
                                            gpui_kit::component::Icon::new(if collapsed {
                                                IconName::ChevronRight
                                            } else {
                                                IconName::ChevronDown
                                            })
                                            .xsmall()
                                            .text_color(cx.theme().muted_foreground),
                                        )
                                        .child(
                                            div()
                                                .text_color(cx.theme().muted_foreground)
                                                .text_base()
                                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                                .child(t!("home.group.ungrouped")),
                                        )
                                        .child(
                                            Label::new(t!(
                                                "home.count.connections",
                                                count = items.len()
                                            ))
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground),
                                        ),
                                )
                                .into_any_element()
                        } else {
                            div().into_any_element()
                        }
                    }
                };

                let body: Option<AnyElement> = if collapsed {
                    None
                } else if items.is_empty() {
                    Some(
                        Label::new(t!("home.group.empty_hint"))
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .into_any_element(),
                    )
                } else {
                    Some(match view_mode {
                        HomeViewMode::Grid => self.render_grid(items, cx).into_any_element(),
                        HomeViewMode::List => self.render_list(items, cx).into_any_element(),
                    })
                };

                v_flex()
                    .child(header)
                    .when_some(body, |el, body| el.child(body))
            }))
    }

    fn render_grid(
        &self,
        connections: &[(ConnectionItem, usize)],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div().flex().flex_row().flex_wrap().gap_3().children(
            connections
                .iter()
                .map(|(conn, index)| self.render_card(conn, *index, cx)),
        )
    }

    fn render_list(
        &self,
        connections: &[(ConnectionItem, usize)],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex().gap_1().children(
            connections
                .iter()
                .map(|(conn, index)| self.render_row(conn, *index, cx)),
        )
    }

    fn delete_profile(&mut self, profile_id: uuid::Uuid, cx: &mut Context<Self>) {
        self.state.remove_profile(profile_id);
        if self.selected_profile == Some(profile_id) {
            self.selected_profile = None;
        }
        cx.emit(HomeEvent::ProfilesChanged);
        cx.notify();
    }

    /// Ask for confirmation before permanently removing a connection.
    fn confirm_delete_profile(
        &mut self,
        profile_id: uuid::Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.master_password_required(cx) {
            self.prompt_master_password(PendingAuthAction::Delete(profile_id), window, cx);
            return;
        }
        self.confirm_delete_profile_authorized(profile_id, window, cx);
    }

    fn confirm_delete_profile_authorized(
        &mut self,
        profile_id: uuid::Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = self
            .state
            .connections
            .iter()
            .find(|conn| conn.profile.id == profile_id)
            .map(|conn| conn.profile.name.clone())
        else {
            return;
        };
        let view = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let confirm_view = view.clone();
            alert
                .title(t!("home.delete_confirm.title").to_string())
                .description(t!("home.delete_confirm.message", name = name))
                .confirm()
                .ok_text(t!("home.context.delete").to_string())
                .cancel_text(t!("home.common.cancel").to_string())
                .ok_variant(gpui_kit::component::button::ButtonVariant::Danger)
                .on_ok(move |_, _, cx| {
                    confirm_view.update(cx, |this, cx| {
                        this.delete_profile(profile_id, cx);
                    });
                    true
                })
        });
    }

    /// Quick actions shown by the "more" dropdown on a connection card or row.
    fn connection_actions_menu(
        &self,
        conn: &ConnectionItem,
        cx: &mut Context<Self>,
    ) -> impl Fn(PopupMenu, &mut Window, &mut gpui_kit::Context<PopupMenu>) -> PopupMenu + 'static
    {
        let view = cx.entity();
        let profile = conn.profile.clone();
        let is_ssh = matches!(profile.options, ProfileOptions::Ssh(_));
        let profile_id = profile.id;
        move |menu, _, _| {
            let mut menu = menu;
            if is_ssh {
                let sftp_view = view.clone();
                let sftp_profile = profile.clone();
                menu = menu.item(PopupMenuItem::new(t!("home.context.open_sftp")).on_click(
                    move |_, _, cx| {
                        let profile = sftp_profile.clone();
                        sftp_view.update(cx, |this, cx| this.open_sftp(&profile, cx));
                    },
                ));
            }
            let edit_view = view.clone();
            let delete_view = view.clone();
            menu.item(
                PopupMenuItem::new(t!("home.context.edit")).on_click(move |_, window, cx| {
                    edit_view.update(cx, |this, cx| {
                        this.begin_edit_profile(profile_id, window, cx);
                    });
                }),
            )
            .item(
                PopupMenuItem::new(t!("home.context.delete"))
                    .danger()
                    .on_click(move |_, window, cx| {
                        delete_view.update(cx, |this, cx| {
                            this.confirm_delete_profile(profile_id, window, cx);
                        });
                    }),
            )
        }
    }

    fn connection_context_menu(
        &self,
        conn: &ConnectionItem,
        cx: &mut Context<Self>,
    ) -> impl Fn(PopupMenu, &mut Window, &mut gpui_kit::Context<PopupMenu>) -> PopupMenu + 'static
    {
        let view = cx.entity();
        let profile = conn.profile.clone();
        let is_ssh = matches!(profile.options, ProfileOptions::Ssh(_));
        let profile_id = profile.id;
        move |menu, _, _| {
            let connect_view = view.clone();
            let connect_profile = profile.clone();
            let mut menu = menu.item(PopupMenuItem::new(t!("home.context.connect")).on_click(
                move |_, _, cx| {
                    let profile = connect_profile.clone();
                    connect_view.update(cx, |this, cx| this.connect(&profile, cx));
                },
            ));
            if is_ssh {
                let sftp_view = view.clone();
                let sftp_profile = profile.clone();
                menu = menu.item(PopupMenuItem::new(t!("home.context.open_sftp")).on_click(
                    move |_, _, cx| {
                        let profile = sftp_profile.clone();
                        sftp_view.update(cx, |this, cx| this.open_sftp(&profile, cx));
                    },
                ));
            }
            let edit_view = view.clone();
            let clone_view = view.clone();
            let clone_profile = profile.clone();
            let group_view = view.clone();
            let delete_view = view.clone();
            menu.item(
                PopupMenuItem::new(t!("home.context.edit")).on_click(move |_, window, cx| {
                    edit_view.update(cx, |this, cx| {
                        this.begin_edit_profile(profile_id, window, cx);
                    });
                }),
            )
            .item(
                PopupMenuItem::new(t!("home.context.clone")).on_click(move |_, _, cx| {
                    let mut clone = clone_profile.clone();
                    clone.id = uuid::Uuid::new_v4();
                    clone.name = t!("home.clone_suffix", name = clone.name);
                    clone.touch();
                    clone_view.update(cx, |this, cx| {
                        this.state.connections.push(ConnectionItem::new(clone));
                        cx.emit(HomeEvent::ProfilesChanged);
                        cx.notify();
                    });
                }),
            )
            .item(
                PopupMenuItem::new(t!("home.context.move_to_group")).on_click(
                    move |_, window, cx| {
                        group_view.update(cx, |this, cx| {
                            this.open_group_picker(profile_id, window, cx);
                        });
                    },
                ),
            )
            .item(
                PopupMenuItem::new(t!("home.context.delete"))
                    .danger()
                    .on_click(move |_, window, cx| {
                        delete_view.update(cx, |this, cx| {
                            this.confirm_delete_profile(profile_id, window, cx);
                        });
                    }),
            )
        }
    }

    fn render_card(
        &self,
        conn: &ConnectionItem,
        _index: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let profile = conn.profile.clone();
        let profile_id = profile.id;
        let is_selected = self.selected_profile == Some(profile_id);
        let drag_name = conn.profile.name.clone();
        let menu = self.connection_context_menu(conn, cx);
        let actions_menu = self.connection_actions_menu(conn, cx);

        v_flex()
            .id(SharedString::new(format!("conn-card-{}", profile_id)))
            .w(px(280.0))
            .p_3()
            .gap_2()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(if is_selected {
                cx.theme().primary
            } else {
                cx.theme().border
            })
            .bg(if is_selected {
                cx.theme().muted
            } else {
                cx.theme().background
            })
            .hover(|style| style.border_color(cx.theme().primary))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.connect(&profile, cx);
            }))
            .on_drag(DraggedProfile { id: profile_id }, move |_, _, _, cx| {
                let name = drag_name.clone();
                cx.new(|_| DragGhost { name })
            })
            .on_drop(cx.listener(move |this, dragged: &DraggedProfile, _, cx| {
                this.drop_profile_on_profile(dragged.id, profile_id, cx);
            }))
            .context_menu(menu)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(connection_icon_element(
                        conn,
                        20.0,
                        true,
                        cx.theme().primary,
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(cx.theme().foreground)
                            .text_base()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(conn.profile.name.clone()),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new(SharedString::new(format!("conn-more-{profile_id}")))
                            .ghost()
                            .xsmall()
                            .tooltip(t!("home.action.more"))
                            .icon(IconName::Ellipsis)
                            .dropdown_menu(move |menu, window, cx| actions_menu(menu, window, cx)),
                    ),
            )
            .child(
                Label::new(conn.summary())
                    .text_sm()
                    .text_color(cx.theme().muted_foreground),
            )
    }

    fn render_row(
        &self,
        conn: &ConnectionItem,
        _index: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let profile = conn.profile.clone();
        let profile_id = profile.id;
        let is_selected = self.selected_profile == Some(profile_id);
        let drag_name = conn.profile.name.clone();
        let menu = self.connection_context_menu(conn, cx);
        let actions_menu = self.connection_actions_menu(conn, cx);

        h_flex()
            .id(SharedString::new(format!("conn-row-{}", profile_id)))
            .w_full()
            .p_2()
            .gap_2()
            .items_center()
            .rounded(cx.theme().radius)
            .when(is_selected, |el| el.bg(cx.theme().muted))
            .hover(|style| style.bg(cx.theme().muted))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.connect(&profile, cx);
            }))
            .on_drag(DraggedProfile { id: profile_id }, move |_, _, _, cx| {
                let name = drag_name.clone();
                cx.new(|_| DragGhost { name })
            })
            .on_drop(cx.listener(move |this, dragged: &DraggedProfile, _, cx| {
                this.drop_profile_on_profile(dragged.id, profile_id, cx);
            }))
            .context_menu(menu)
            .child(connection_icon_element(
                conn,
                16.0,
                false,
                cx.theme().primary,
            ))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_base()
                    .child(conn.profile.name.clone()),
            )
            .child(
                Label::new(conn.summary())
                    .text_sm()
                    .text_color(cx.theme().muted_foreground),
            )
            .child(div().flex_1())
            .child(
                Button::new(SharedString::new(format!("conn-row-more-{profile_id}")))
                    .ghost()
                    .xsmall()
                    .tooltip(t!("home.action.more"))
                    .icon(IconName::Ellipsis)
                    .dropdown_menu(move |menu, window, cx| actions_menu(menu, window, cx)),
            )
    }
}

impl EventEmitter<HomeEvent> for HomeView {}

impl Focusable for HomeView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for HomeView {
    fn render(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        let connections: Vec<(ConnectionItem, usize)> = self
            .state
            .filtered_connections()
            .into_iter()
            .map(|item| {
                let index = self
                    .state
                    .connections
                    .iter()
                    .position(|conn| conn.profile.id == item.profile.id)
                    .unwrap_or(0);
                (item.clone(), index)
            })
            .collect();
        let view_mode = self.state.view_mode;
        let total = self.state.connections.len();
        let matched = connections.len();
        let is_searching = self.state.is_searching();
        let has_groups = !self.state.groups.is_empty();
        let sections = Self::build_sections(&self.state.groups, &connections, is_searching);

        let content: AnyElement = if connections.is_empty() {
            if is_searching && total > 0 {
                self.render_no_results(cx).into_any_element()
            } else {
                self.render_empty_state(cx).into_any_element()
            }
        } else {
            self.render_sections(&sections, view_mode, has_groups, cx)
                .into_any_element()
        };

        v_flex()
            .size_full()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.handle_key_down(event, window, cx);
            }))
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(self.render_header(cx))
            .child(self.render_search_bar(total, matched, view_mode, cx))
            .child(
                div()
                    .id("home-connections")
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scrollbar()
                    .p_3()
                    .child(content),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_profile_from_quick_connect() {
        let profile = profile_from_quick_connect("ssh://alice@example.com:2222").unwrap();
        assert_eq!(profile.name, "alice@example.com:2222");
        let ProfileOptions::Ssh(ssh) = &profile.options else {
            panic!("expected SSH profile");
        };
        assert_eq!(ssh.host, "example.com");
        assert_eq!(ssh.port, Some(2222));
        assert_eq!(ssh.user.as_deref(), Some("alice"));
        assert!(profile_from_quick_connect("   ").is_err());
        assert!(profile_from_quick_connect("host:notaport").is_err());
    }

    #[test]
    fn test_home_state_new() {
        let state = HomeState::new();
        assert!(state.connections.is_empty());
        assert!(state.groups.is_empty());
        assert_eq!(state.view_mode, HomeViewMode::Grid);
    }

    #[test]
    fn test_home_state_add_profile() {
        let mut state = HomeState::new();
        state.add_profile(Profile::new_local("Test".to_string()));
        assert_eq!(state.connections.len(), 1);
    }

    #[test]
    fn test_home_state_remove_profile() {
        let mut state = HomeState::new();
        let profile = Profile::new_local("Test".to_string());
        let id = profile.id;
        state.add_profile(profile);
        state.remove_profile(id);
        assert!(state.connections.is_empty());
    }

    #[test]
    fn test_home_state_search_filter() {
        let mut state = HomeState::new();
        state.add_profile(Profile::new_local("My Server".to_string()));
        state.add_profile(Profile::new_ssh(
            "Dev Box".to_string(),
            "dev.example.com".to_string(),
        ));

        state.search_query = "dev".to_string();
        let filtered = state.filtered_connections();
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].profile.name, "Dev Box");
    }

    #[test]
    fn test_home_state_search_empty() {
        let mut state = HomeState::new();
        state.add_profile(Profile::new_local("A".to_string()));
        state.add_profile(Profile::new_local("B".to_string()));

        state.search_query = String::new();
        assert_eq!(state.filtered_connections().len(), 2);
    }

    #[test]
    fn test_home_state_search_by_host_ip_user_and_group() {
        let mut state = HomeState::new();
        let group = Group::new("Staging");
        let group_id = group.id;
        state.add_group(group);
        state.add_profile(Profile::new_ssh(
            "Dev Box".to_string(),
            "dev.example.com".to_string(),
        ));
        let mut prod = Profile::new_ssh("Prod".to_string(), "192.168.50.32".to_string());
        prod.options = ProfileOptions::Ssh(rabby_core::profile::SshOptions {
            host: "192.168.50.32".to_string(),
            user: Some("chenfeng".to_string()),
            port: Some(2233),
            ..Default::default()
        });
        prod.group_id = Some(group_id);
        state.add_profile(prod);

        for query in ["192.168.50.32", "chenfeng", "staging", "2233"] {
            state.search_query = query.to_string();
            let matched = state.filtered_connections();
            assert_eq!(matched.len(), 1, "query {query:?} should match Prod");
            assert_eq!(matched[0].profile.name, "Prod");
        }

        state.search_query = "  DEV.Example.com ".to_string();
        let matched = state.filtered_connections();
        assert_eq!(matched.len(), 1);
        assert_eq!(matched[0].profile.name, "Dev Box");
    }

    #[test]
    fn test_home_state_add_group() {
        let mut state = HomeState::new();
        state.add_group(Group::new("Production"));
        assert_eq!(state.groups.len(), 1);
    }

    #[test]
    fn test_home_state_remove_group_ungroups() {
        let mut state = HomeState::new();
        let group = Group::new("Prod");
        let gid = group.id;
        state.add_group(group);

        let mut profile = Profile::new_local("Test".to_string());
        profile.group_id = Some(gid);
        state.add_profile(profile);

        state.remove_group(gid);
        assert!(state.groups.is_empty());
        assert!(state.connections[0].profile.group_id.is_none());
    }

    #[test]
    fn test_home_state_rename_group() {
        let mut state = HomeState::new();
        let group = Group::new("Old Name");
        let gid = group.id;
        state.add_group(group);

        state.rename_group(gid, "New Name");
        assert_eq!(state.groups[0].name, "New Name");
    }

    #[test]
    fn test_connection_item_summary_ssh() {
        let mut profile = Profile::new_ssh("Test".to_string(), "example.com".to_string());
        if let rabby_core::profile::ProfileOptions::Ssh(ref mut ssh) = profile.options {
            ssh.user = Some("admin".to_string());
            ssh.port = Some(2222);
        }
        let item = ConnectionItem::new(profile);
        assert_eq!(item.summary(), "admin@example.com:2222");
    }

    #[test]
    fn test_connection_item_type_icon() {
        let ssh = ConnectionItem::new(Profile::new_ssh("S".to_string(), "h".to_string()));
        assert_eq!(ssh.type_icon(), "🖥");
        let local = ConnectionItem::new(Profile::new_local("L".to_string()));
        assert_eq!(local.type_icon(), "⌨");
    }

    #[test]
    fn test_context_menu_action_equality() {
        assert_eq!(ContextMenuAction::Connect, ContextMenuAction::Connect);
        assert_ne!(ContextMenuAction::Connect, ContextMenuAction::Delete);
        assert_ne!(ContextMenuAction::Edit, ContextMenuAction::Clone);
    }

    #[test]
    fn test_sync_status_info() {
        let status = SyncStatusInfo {
            enabled: true,
            last_sync: Some("2026-12-20T12:00:00Z".to_string()),
            message: "All synced".to_string(),
            is_error: false,
        };
        assert!(status.enabled);
        assert!(!status.is_error);
    }

    #[test]
    fn test_vault_credential_lookup_without_vault() {
        struct MinimalHome {
            vault: Option<rabby_core::Vault>,
        }
        impl MinimalHome {
            fn lookup(&self, profile: &Profile) -> Option<rabby_core::Secret> {
                let vault = self.vault.as_ref()?;
                if !vault.is_unlocked() {
                    return None;
                }
                vault.get(&profile.id.to_string()).cloned()
            }
        }

        let home = MinimalHome { vault: None };
        let profile = Profile::new_local("Test".to_string());
        assert!(home.lookup(&profile).is_none());
    }

    #[test]
    fn test_vault_credential_store_and_lookup() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("vault.json");
        let mut vault = rabby_core::Vault::new(path);
        vault.initialize("master-pw").unwrap();

        let profile = Profile::new_ssh("Test".to_string(), "example.com".to_string());
        let secret = rabby_core::Secret::from_string("s3cret");

        vault.put(&profile.id.to_string(), secret).unwrap();

        let found = vault.get(&profile.id.to_string());
        assert!(found.is_some());
        assert_eq!(found.unwrap().as_string().unwrap(), "s3cret");
    }

    #[test]
    fn test_vault_locked_lookup_returns_none() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("vault.json");
        let mut vault = rabby_core::Vault::new(path);
        vault.initialize("master-pw").unwrap();
        vault
            .put("k", rabby_core::Secret::from_string("v"))
            .unwrap();

        vault.lock();
        assert!(vault.get("k").is_none());
    }
}
