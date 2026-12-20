use gpui_kit::{
    anchored, deferred, div, point, prelude::*, px, AnchoredPositionMode, AnyElement, App, Bounds,
    Context, EntityInputHandler, EventEmitter, FocusHandle, Focusable, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, ParentElement, Pixels, Render, Rgba,
    SharedString, StatefulInteractiveElement, Styled, UTF16Selection, Window,
};
use std::collections::HashSet;
use std::ops::Range;
use tabby_core::profile::{Profile, ProfileOptions, ProfileType};
use tabby_core::t;
use tabby_core::Account;
use tabby_sync::models::Group;

use crate::theme::Palette;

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
}

/// View mode for the Home page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeViewMode {
    Grid,
    List,
}

/// A connection item displayed on the Home page.
#[derive(Debug, Clone)]
pub struct ConnectionItem {
    pub profile: Profile,
    pub group_name: Option<String>,
}

impl ConnectionItem {
    pub fn new(profile: Profile) -> Self {
        Self {
            profile,
            group_name: None,
        }
    }

    pub fn with_group(mut self, group_name: &str) -> Self {
        self.group_name = Some(group_name.to_string());
        self
    }

    /// A short summary line (host/user for SSH, command for local, etc.).
    pub fn summary(&self) -> String {
        match &self.profile.options {
            tabby_core::profile::ProfileOptions::Ssh(ssh) => {
                let user = ssh.user.as_deref().unwrap_or("user");
                let port = ssh.port.map(|p| format!(":{}", p)).unwrap_or_default();
                format!("{}{}@{}", user, port, ssh.host)
            }
            tabby_core::profile::ProfileOptions::Local { command } => {
                command.clone().unwrap_or_else(|| "Local shell".to_string())
            }
            tabby_core::profile::ProfileOptions::Serial(serial) => {
                format!("{} @{} baud", serial.port, serial.baud_rate)
            }
            tabby_core::profile::ProfileOptions::Telnet(telnet) => {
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

    /// Filter connections by the search query (name/host/user).
    pub fn filtered_connections(&self) -> Vec<&ConnectionItem> {
        let query = self.search_query.to_lowercase();
        self.connections
            .iter()
            .filter(|c| {
                if query.is_empty() {
                    return true;
                }
                c.profile.name.to_lowercase().contains(&query)
                    || c.summary().to_lowercase().contains(&query)
            })
            .collect()
    }

    /// Get connections belonging to a specific group (None = ungrouped).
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

const CONNECTION_FORM_FIELDS: usize = 9;
const CONNECTION_ACCOUNT_FIELD: usize = 6;
const CONNECTION_GROUP_FIELD: usize = 7;
const CONNECTION_ICON_FIELD: usize = 8;

/// Form state for creating or editing an SSH connection.
#[derive(Debug, Clone)]
struct ConnectionForm {
    name: String,
    host: String,
    port: String,
    user: String,
    key_path: String,
    password: String,
    account_id: Option<uuid::Uuid>,
    group_id: Option<uuid::Uuid>,
    icon: Option<String>,
    focused: usize,
    error: Option<String>,
}

impl Default for ConnectionForm {
    fn default() -> Self {
        Self {
            name: String::new(),
            host: String::new(),
            port: "22".to_string(),
            user: String::new(),
            key_path: String::new(),
            password: String::new(),
            account_id: None,
            group_id: None,
            icon: None,
            focused: 0,
            error: None,
        }
    }
}

impl ConnectionForm {
    fn is_select_field(index: usize) -> bool {
        matches!(
            index,
            CONNECTION_ACCOUNT_FIELD | CONNECTION_GROUP_FIELD | CONNECTION_ICON_FIELD
        )
    }

    fn field_label(index: usize) -> &'static str {
        match index {
            0 => t!("home.connection.field.name"),
            1 => t!("home.connection.field.host"),
            2 => t!("home.connection.field.port"),
            3 => t!("home.connection.field.user"),
            4 => t!("home.connection.field.private_key"),
            5 => t!("home.connection.field.password"),
            CONNECTION_ACCOUNT_FIELD => t!("home.connection.field.account"),
            CONNECTION_GROUP_FIELD => t!("home.connection.field.group"),
            _ => t!("home.connection.field.icon"),
        }
    }

    fn field_placeholder(index: usize) -> &'static str {
        match index {
            0 => t!("home.connection.placeholder.name"),
            1 => t!("home.connection.placeholder.host"),
            2 => "22",
            3 => t!("home.connection.placeholder.user"),
            4 => "~/.ssh/id_ed25519",
            5 => t!("home.connection.placeholder.password"),
            CONNECTION_ACCOUNT_FIELD => t!("home.connection.placeholder.account"),
            CONNECTION_GROUP_FIELD => t!("home.group.ungrouped"),
            _ => t!("home.connection.placeholder.icon"),
        }
    }

    fn field_value(&self, index: usize) -> &str {
        match index {
            0 => &self.name,
            1 => &self.host,
            2 => &self.port,
            3 => &self.user,
            4 => &self.key_path,
            5 => &self.password,
            _ => "",
        }
    }

    fn field_value_mut(&mut self, index: usize) -> Option<&mut String> {
        match index {
            0 => Some(&mut self.name),
            1 => Some(&mut self.host),
            2 => Some(&mut self.port),
            3 => Some(&mut self.user),
            4 => Some(&mut self.key_path),
            5 => Some(&mut self.password),
            _ => None,
        }
    }
}

/// Render the profile's selected icon, falling back to the connection type glyph.
fn connection_icon_element(
    conn: &ConnectionItem,
    size: f32,
    large: bool,
    color: Rgba,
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
    name: String,
    error: Option<String>,
    /// When set, the newly created group is assigned to this profile.
    assign_profile_id: Option<uuid::Uuid>,
}

/// State for the "move to group" picker.
#[derive(Debug, Clone)]
struct GroupPicker {
    profile_id: uuid::Uuid,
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

/// The Home page GPUI view (FR-H01..H05, FR-A01..A04, FR-G01..G05).
pub struct HomeView {
    state: HomeState,
    focus_handle: FocusHandle,
    /// Focus handle for the search input, separate from the view's main handle.
    search_focus: FocusHandle,
    /// Callback invoked when a connection is activated (one-click connect).
    on_connect: Option<Box<dyn Fn(&Profile) + 'static>>,
    /// Right-click context menu state (FR-A02).
    context_menu: Option<ContextMenuState>,
    /// Sync status for the status bar (FR-F17).
    sync_status: Option<SyncStatusInfo>,
    /// Vault for credential lookup (FR-HC01/HC02).
    vault: Option<tabby_core::Vault>,
    /// Whether the "new/edit SSH connection" form is visible.
    show_connection_form: bool,
    connection_form: ConnectionForm,
    /// Profile id being edited; `None` when creating a new connection.
    editing_profile_id: Option<uuid::Uuid>,
    /// Create/rename group dialog.
    group_dialog: Option<GroupDialog>,
    /// "Move to group" picker.
    group_picker: Option<GroupPicker>,
    /// Open account dropdown in the connection form.
    account_dropdown: Option<crate::ui::DropdownState>,
    /// Transient status/error message shown under the search bar.
    status_message: Option<String>,
    /// UTF-8 byte range of the active IME composition (marked text) in the focused input.
    ime_marked_range: Option<Range<usize>>,
}

/// State for the right-click context menu (FR-A02).
#[derive(Debug, Clone)]
pub struct ContextMenuState {
    /// The connection the menu was opened for.
    pub connection_index: usize,
    /// Screen position of the menu.
    pub position: gpui_kit::Point<gpui_kit::Pixels>,
    /// Whether the menu is currently visible.
    pub visible: bool,
}

/// Context menu actions available for a connection (FR-A02).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextMenuAction {
    Connect,
    OpenSftp,
    Edit,
    Clone,
    MoveToGroup,
    Delete,
}

/// Sync status information for the status bar (FR-F17).
#[derive(Debug, Clone)]
pub struct SyncStatusInfo {
    pub enabled: bool,
    pub last_sync: Option<String>,
    pub message: String,
    pub is_error: bool,
}

impl HomeView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            state: HomeState::new(),
            focus_handle: cx.focus_handle(),
            search_focus: cx.focus_handle(),
            on_connect: None,
            context_menu: None,
            sync_status: None,
            vault: None,
            show_connection_form: false,
            connection_form: ConnectionForm::default(),
            editing_profile_id: None,
            group_dialog: None,
            group_picker: None,
            account_dropdown: None,
            status_message: None,
            ime_marked_range: None,
        }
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

    fn cycle_connection_account(&mut self, delta: isize, cx: &mut Context<Self>) {
        let total = self.state.accounts.len() + 1;
        let current = self
            .connection_form
            .account_id
            .and_then(|id| self.state.accounts.iter().position(|a| a.id == id))
            .map(|position| position + 1)
            .unwrap_or(0);
        let next = (current as isize + delta).rem_euclid(total as isize) as usize;
        self.connection_form.account_id = if next == 0 {
            None
        } else {
            Some(self.state.accounts[next - 1].id)
        };
        self.connection_form.error = None;
        cx.notify();
    }

    fn cycle_connection_group(&mut self, delta: isize, cx: &mut Context<Self>) {
        let total = self.state.groups.len() + 1;
        let current = self
            .connection_form
            .group_id
            .and_then(|id| self.state.groups.iter().position(|group| group.id == id))
            .map(|position| position + 1)
            .unwrap_or(0);
        let next = (current as isize + delta).rem_euclid(total as isize) as usize;
        self.connection_form.group_id = if next == 0 {
            None
        } else {
            Some(self.state.groups[next - 1].id)
        };
        self.connection_form.error = None;
        cx.notify();
    }

    fn cycle_connection_icon(&mut self, delta: isize, cx: &mut Context<Self>) {
        let icons = crate::icons::OS_ICONS;
        let total = icons.len() + 1;
        let current = self
            .connection_form
            .icon
            .as_deref()
            .and_then(|id| icons.iter().position(|icon| icon.id == id))
            .map(|position| position + 1)
            .unwrap_or(0);
        let next = (current as isize + delta).rem_euclid(total as isize) as usize;
        self.connection_form.icon = if next == 0 {
            None
        } else {
            Some(icons[next - 1].id.to_string())
        };
        self.connection_form.error = None;
        cx.notify();
    }

    pub fn with_on_connect(mut self, f: impl Fn(&Profile) + 'static) -> Self {
        self.on_connect = Some(Box::new(f));
        self
    }

    /// Attach a vault for credential lookup (FR-HC01/HC02).
    pub fn with_vault(mut self, vault: tabby_core::Vault) -> Self {
        self.vault = Some(vault);
        self
    }

    /// Look up a stored credential for a profile (FR-HC01).
    ///
    /// Returns the secret if the vault is unlocked and contains an entry
    /// for the profile's id. Credentials are never logged in plaintext.
    pub fn lookup_credential(&self, profile: &Profile) -> Option<tabby_core::Secret> {
        let vault = self.vault.as_ref()?;
        if !vault.is_unlocked() {
            return None;
        }
        // Credentials are stored under the profile's UUID string.
        vault.get(&profile.id.to_string()).cloned()
    }

    /// Store a credential for a profile (FR-HC02).
    pub fn store_credential(
        &mut self,
        profile: &Profile,
        secret: tabby_core::Secret,
    ) -> anyhow::Result<()> {
        let vault = self
            .vault
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("No vault configured"))?;
        vault.put(&profile.id.to_string(), secret)?;
        Ok(())
    }

    /// Whether a vault is attached and unlocked.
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

    /// Open the context menu for a connection at the given position (FR-A02).
    pub fn open_context_menu(
        &mut self,
        connection_index: usize,
        position: gpui_kit::Point<gpui_kit::Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = Some(ContextMenuState {
            connection_index,
            position,
            visible: true,
        });
        cx.notify();
    }

    /// Close the context menu.
    pub fn close_context_menu(&mut self, cx: &mut Context<Self>) {
        if let Some(ref mut menu) = self.context_menu {
            menu.visible = false;
        }
        cx.notify();
    }

    /// Execute a context menu action on the target connection (FR-A02).
    pub fn execute_context_action(
        &mut self,
        action: ContextMenuAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.context_menu.as_ref() else {
            return;
        };
        let index = menu.connection_index;
        self.close_context_menu(cx);

        if index >= self.state.connections.len() {
            return;
        }

        match action {
            ContextMenuAction::Connect => {
                let profile = self.state.connections[index].profile.clone();
                self.connect(&profile, cx);
            }
            ContextMenuAction::OpenSftp => {
                let profile = self.state.connections[index].profile.clone();
                self.open_sftp(&profile, cx);
            }
            ContextMenuAction::Edit => {
                let id = self.state.connections[index].profile.id;
                self.begin_edit_profile(id, window, cx);
            }
            ContextMenuAction::MoveToGroup => {
                let id = self.state.connections[index].profile.id;
                self.open_group_picker(id, cx);
            }
            ContextMenuAction::Delete => {
                let id = self.state.connections[index].profile.id;
                self.state.remove_profile(id);
                cx.emit(HomeEvent::ProfilesChanged);
                cx.notify();
            }
            ContextMenuAction::Clone => {
                let mut clone = self.state.connections[index].profile.clone();
                clone.id = uuid::Uuid::new_v4();
                clone.name = t!("home.clone_suffix", name = clone.name);
                self.state.connections.push(ConnectionItem::new(clone));
                cx.emit(HomeEvent::ProfilesChanged);
                cx.notify();
            }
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

    fn open_connection_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing_profile_id = None;
        self.connection_form = ConnectionForm::default();
        self.group_dialog = None;
        self.group_picker = None;
        self.account_dropdown = None;
        self.show_connection_form = true;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn begin_edit_profile(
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
        let ProfileOptions::Ssh(ssh) = &profile.options else {
            self.status_message = Some(t!("home.status.only_ssh_editable").to_string());
            cx.notify();
            return;
        };
        let group_id = profile
            .group_id
            .filter(|gid| self.state.groups.iter().any(|group| group.id == *gid));
        self.connection_form = ConnectionForm {
            name: profile.name,
            host: ssh.host.clone(),
            port: ssh.port.unwrap_or(22).to_string(),
            user: ssh.user.clone().unwrap_or_default(),
            key_path: ssh.private_key_path.clone().unwrap_or_default(),
            password: ssh.password.clone().unwrap_or_default(),
            account_id: ssh.account_id,
            group_id,
            icon: profile
                .icon
                .clone()
                .filter(|id| crate::icons::find(id).is_some()),
            focused: 0,
            error: None,
        };
        self.editing_profile_id = Some(profile_id);
        self.show_connection_form = true;
        self.group_dialog = None;
        self.group_picker = None;
        self.account_dropdown = None;
        self.ime_marked_range = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn close_connection_form(&mut self, cx: &mut Context<Self>) {
        self.show_connection_form = false;
        self.editing_profile_id = None;
        self.connection_form.error = None;
        self.account_dropdown = None;
        self.ime_marked_range = None;
        cx.notify();
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keystroke = &event.keystroke;
        if self.group_dialog.is_some() {
            match keystroke.key.as_str() {
                "escape" => {
                    self.group_dialog = None;
                    self.ime_marked_range = None;
                    cx.notify();
                }
                "enter" => self.submit_group_dialog(cx),
                "backspace" => {
                    self.ime_marked_range = None;
                    if let Some(dialog) = &mut self.group_dialog {
                        dialog.name.pop();
                        dialog.error = None;
                    }
                    cx.notify();
                }
                _ => {
                    if keystroke.modifiers.platform || keystroke.modifiers.control {
                        return;
                    }
                    let Some(text) = keystroke.key_char.as_ref() else {
                        return;
                    };
                    if text.is_empty() || text.chars().any(|c| c.is_control()) {
                        return;
                    }
                    if let Some(dialog) = &mut self.group_dialog {
                        dialog.name.push_str(text);
                        dialog.error = None;
                    }
                    cx.notify();
                }
            }
            return;
        }
        if self.group_picker.is_some() {
            if keystroke.key == "escape" {
                self.group_picker = None;
                cx.notify();
            }
            return;
        }
        if self.account_dropdown.is_some() {
            if keystroke.key == "escape" {
                self.account_dropdown = None;
                cx.notify();
            }
            return;
        }
        if !self.show_connection_form {
            if self.search_focus.is_focused(window) {
                match keystroke.key.as_str() {
                    "escape" | "enter" => {
                        window.focus(&self.focus_handle, cx);
                        cx.notify();
                    }
                    "backspace" => {
                        self.ime_marked_range = None;
                        self.state.search_query.pop();
                        cx.notify();
                    }
                    _ => {
                        if keystroke.modifiers.platform || keystroke.modifiers.control {
                            return;
                        }
                        let Some(text) = keystroke.key_char.as_ref() else {
                            return;
                        };
                        if text.is_empty() || text.chars().any(|c| c.is_control()) {
                            return;
                        }
                        self.state.search_query.push_str(text);
                        cx.notify();
                    }
                }
            }
            return;
        }
        match keystroke.key.as_str() {
            "escape" => self.close_connection_form(cx),
            "enter" => self.submit_connection_form(window, cx),
            "tab" => {
                self.ime_marked_range = None;
                let delta = if keystroke.modifiers.shift { -1 } else { 1 };
                let count = CONNECTION_FORM_FIELDS as isize;
                let focused = self.connection_form.focused as isize;
                self.connection_form.focused = ((focused + delta + count) % count) as usize;
                cx.notify();
            }
            "up" => {
                self.ime_marked_range = None;
                let focused = self.connection_form.focused;
                self.connection_form.focused =
                    (focused + CONNECTION_FORM_FIELDS - 1) % CONNECTION_FORM_FIELDS;
                cx.notify();
            }
            "down" => {
                self.ime_marked_range = None;
                self.connection_form.focused =
                    (self.connection_form.focused + 1) % CONNECTION_FORM_FIELDS;
                cx.notify();
            }
            "left" | "right" => {
                let delta = if keystroke.key == "left" { -1 } else { 1 };
                match self.connection_form.focused {
                    CONNECTION_ACCOUNT_FIELD => self.cycle_connection_account(delta, cx),
                    CONNECTION_GROUP_FIELD => self.cycle_connection_group(delta, cx),
                    CONNECTION_ICON_FIELD => self.cycle_connection_icon(delta, cx),
                    _ => {}
                }
            }
            "backspace" => {
                self.ime_marked_range = None;
                let focused = self.connection_form.focused;
                if let Some(field) = self.connection_form.field_value_mut(focused) {
                    field.pop();
                }
                self.connection_form.error = None;
                cx.notify();
            }
            _ => {
                let focused = self.connection_form.focused;
                if ConnectionForm::is_select_field(focused) {
                    return;
                }
                if keystroke.modifiers.platform || keystroke.modifiers.control {
                    return;
                }
                let Some(text) = keystroke.key_char.as_ref() else {
                    return;
                };
                if text.is_empty() || text.chars().any(|c| c.is_control()) {
                    return;
                }
                let focused = self.connection_form.focused;
                if let Some(field) = self.connection_form.field_value_mut(focused) {
                    field.push_str(text);
                }
                self.connection_form.error = None;
                cx.notify();
            }
        }
    }

    fn submit_connection_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = self.connection_form.host.trim().to_string();
        if host.is_empty() {
            self.connection_form.error = Some(t!("home.error.host_required").to_string());
            cx.notify();
            return;
        }

        let port = match self.connection_form.port.trim() {
            "" => None,
            value => match value.parse::<u16>() {
                Ok(port) if port > 0 => Some(port),
                _ => {
                    self.connection_form.error = Some(t!("home.error.port_invalid").to_string());
                    self.connection_form.focused = 2;
                    cx.notify();
                    return;
                }
            },
        };

        let name = match self.connection_form.name.trim() {
            "" => host.clone(),
            value => value.to_string(),
        };
        let selected_account = match self.connection_form.account_id {
            Some(account_id) => match self
                .state
                .accounts
                .iter()
                .find(|account| account.id == account_id)
                .cloned()
            {
                Some(account) => Some(account),
                None => {
                    self.connection_form.error = Some(t!("home.error.account_missing").to_string());
                    self.connection_form.focused = CONNECTION_ACCOUNT_FIELD;
                    cx.notify();
                    return;
                }
            },
            None => None,
        };
        let user = if let Some(ref account) = selected_account {
            account.username.clone()
        } else {
            self.connection_form.user.trim().to_string()
        };
        let key_path = if selected_account.is_some() {
            String::new()
        } else {
            self.connection_form.key_path.trim().to_string()
        };
        let password = if selected_account.is_some() {
            String::new()
        } else {
            self.connection_form.password.clone()
        };
        let account_id = selected_account.as_ref().map(|account| account.id);
        let icon = self.connection_form.icon.clone();
        let group_id = match self.connection_form.group_id {
            Some(group_id) => {
                if self.state.groups.iter().any(|group| group.id == group_id) {
                    Some(group_id)
                } else {
                    self.connection_form.error = Some(t!("home.error.group_missing").to_string());
                    self.connection_form.focused = CONNECTION_GROUP_FIELD;
                    cx.notify();
                    return;
                }
            }
            None => None,
        };

        if let Some(editing_id) = self.editing_profile_id {
            if let Some(item) = self
                .state
                .connections
                .iter_mut()
                .find(|item| item.profile.id == editing_id)
            {
                item.profile.name = name;
                if let ProfileOptions::Ssh(ref mut ssh) = item.profile.options {
                    ssh.host = host;
                    ssh.port = port;
                    ssh.user = if user.is_empty() { None } else { Some(user) };
                    ssh.private_key_path = if key_path.is_empty() {
                        None
                    } else {
                        Some(key_path)
                    };
                    ssh.password = if password.is_empty() {
                        None
                    } else {
                        Some(password)
                    };
                    ssh.account_id = account_id;
                }
                item.profile.group_id = group_id;
                item.profile.icon = icon;
            }
            self.status_message = Some(t!("home.status.connection_updated").to_string());
        } else {
            let mut profile = Profile::new_ssh(name, host);
            if let ProfileOptions::Ssh(ref mut ssh) = profile.options {
                ssh.port = port;
                if !user.is_empty() {
                    ssh.user = Some(user);
                }
                if !key_path.is_empty() {
                    ssh.private_key_path = Some(key_path);
                }
                if !password.is_empty() {
                    ssh.password = Some(password);
                }
                ssh.account_id = account_id;
            }
            profile.group_id = group_id;
            profile.icon = icon;
            self.state.add_profile(profile);
            self.status_message = Some(t!("home.status.connection_saved").to_string());
        }

        self.show_connection_form = false;
        self.editing_profile_id = None;
        self.connection_form = ConnectionForm::default();
        cx.emit(HomeEvent::ProfilesChanged);
        cx.notify();
        let _ = window;
    }

    fn begin_new_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.group_picker = None;
        self.group_dialog = Some(GroupDialog {
            group_id: None,
            name: String::new(),
            error: None,
            assign_profile_id: None,
        });
        self.ime_marked_range = None;
        window.focus(&self.focus_handle, cx);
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
            name,
            error: None,
            assign_profile_id: None,
        });
        self.ime_marked_range = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn open_new_group_for_profile(
        &mut self,
        profile_id: uuid::Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.group_picker = None;
        self.group_dialog = Some(GroupDialog {
            group_id: None,
            name: String::new(),
            error: None,
            assign_profile_id: Some(profile_id),
        });
        self.ime_marked_range = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Focus handle of the text field currently handling IME input.
    fn ime_focus_handle(&self, window: &Window) -> FocusHandle {
        if self.focus_handle.is_focused(window) {
            self.focus_handle.clone()
        } else {
            self.search_focus.clone()
        }
    }

    /// The text value of the currently focused editable field, if any.
    fn active_text(&self, window: &Window) -> Option<&String> {
        if self.focus_handle.is_focused(window) {
            if let Some(dialog) = &self.group_dialog {
                return Some(&dialog.name);
            }
            if self.show_connection_form {
                let focused = self.connection_form.focused;
                if ConnectionForm::is_select_field(focused) {
                    return None;
                }
                return match focused {
                    0 => Some(&self.connection_form.name),
                    1 => Some(&self.connection_form.host),
                    2 => Some(&self.connection_form.port),
                    3 => Some(&self.connection_form.user),
                    4 => Some(&self.connection_form.key_path),
                    5 => Some(&self.connection_form.password),
                    _ => None,
                };
            }
        }
        if self.search_focus.is_focused(window) {
            return Some(&self.state.search_query);
        }
        None
    }

    fn active_text_mut(&mut self, window: &Window) -> Option<&mut String> {
        let main_focused = self.focus_handle.is_focused(window);
        if main_focused && self.group_dialog.is_some() {
            return self.group_dialog.as_mut().map(|dialog| &mut dialog.name);
        }
        if main_focused && self.show_connection_form {
            let focused = self.connection_form.focused;
            if ConnectionForm::is_select_field(focused) {
                return None;
            }
            return self.connection_form.field_value_mut(focused);
        }
        if self.search_focus.is_focused(window) {
            return Some(&mut self.state.search_query);
        }
        None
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
        let focus_handle = self.ime_focus_handle(window);
        if self.active_text(window).is_none() {
            return;
        }
        let mut marked = self.ime_marked_range.take();
        if let Some(text) = self.active_text_mut(window) {
            if mark {
                crate::ui::ime_replace_and_mark_text(text, &mut marked, range_utf16, new_text);
            } else {
                crate::ui::ime_replace_text(text, &mut marked, range_utf16, new_text);
            }
        }
        self.ime_marked_range = marked;
        if let Some(dialog) = self.group_dialog.as_mut() {
            dialog.error = None;
        } else if self.show_connection_form {
            self.connection_form.error = None;
        }
        window.notify_text_input_changed(&focus_handle);
        cx.notify();
    }

    fn submit_group_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.group_dialog.clone() else {
            return;
        };
        let name = dialog.name.trim().to_string();
        if name.is_empty() {
            if let Some(dialog) = &mut self.group_dialog {
                dialog.error = Some(t!("home.error.group_name_required").to_string());
            }
            cx.notify();
            return;
        }
        let duplicate = self.state.groups.iter().any(|group| {
            Some(group.id) != dialog.group_id && group.name.eq_ignore_ascii_case(&name)
        });
        if duplicate {
            if let Some(dialog) = &mut self.group_dialog {
                dialog.error = Some(t!("home.error.group_exists").to_string());
            }
            cx.notify();
            return;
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
                }
            }
            self.status_message = Some(t!("home.status.group_created", name = name));
        }
        self.group_dialog = None;
        self.ime_marked_range = None;
        cx.emit(HomeEvent::ProfilesChanged);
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
        self.status_message = Some(t!("home.status.group_deleted", name = name));
        cx.emit(HomeEvent::ProfilesChanged);
        cx.notify();
    }

    fn open_group_picker(&mut self, profile_id: uuid::Uuid, cx: &mut Context<Self>) {
        self.group_picker = Some(GroupPicker { profile_id });
        self.show_connection_form = false;
        self.group_dialog = None;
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
        self.group_picker = None;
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
        let hosts = match tabby_ssh::parse_openssh_config(&path) {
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
        for profile in tabby_ssh::openssh_hosts_to_profiles(&hosts) {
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        let palette = Palette::current(cx);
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
        let search_focused = self.search_focus.is_focused(window);
        let search_empty = self.state.search_query.is_empty();
        let search_display = if search_empty {
            t!("home.search.placeholder").to_string()
        } else {
            self.state.search_query.clone()
        };
        let search_text_color = if search_empty {
            palette.text_muted
        } else {
            palette.text
        };
        let search_marked = if search_focused && !search_empty {
            self.ime_marked_range.clone()
        } else {
            None
        };
        let has_groups = !self.state.groups.is_empty();
        let sections = Self::build_sections(&self.state.groups, &connections);

        let content: gpui_kit::AnyElement = if connections.is_empty() {
            self.render_empty_state(cx).into_any_element()
        } else {
            self.render_sections(&sections, view_mode, has_groups, cx)
                .into_any_element()
        };

        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(palette.background)
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            // Header
            .child(
                div()
                    .h(px(48.0))
                    .flex_none()
                    .bg(palette.panel)
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(16.0))
                    .border_b_1()
                    .border_color(palette.border)
                    .child(
                        div()
                            .text_color(palette.accent)
                            .text_lg()
                            .font_weight(gpui_kit::FontWeight::BOLD)
                            .child("⚡ Tabby-Rust"),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .id("home-local-terminal")
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .bg(palette.button)
                            .text_color(palette.text)
                            .text_sm()
                            .hover(|style| style.bg(palette.hover))
                            .child(t!("home.action.local_terminal"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let profile = Profile::new_local(
                                    t!("home.profile.local_terminal_name").to_string(),
                                );
                                this.connect(&profile, cx);
                            })),
                    )
                    .child(
                        div()
                            .id("home-import-ssh")
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .bg(palette.button)
                            .text_color(palette.text)
                            .text_sm()
                            .hover(|style| style.bg(palette.hover))
                            .child(t!("home.action.import_ssh"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.import_openssh_config(cx);
                            })),
                    )
                    .child(
                        div()
                            .id("home-new-connection")
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .bg(palette.accent)
                            .text_color(palette.on_accent)
                            .text_sm()
                            .hover(|style| style.bg(palette.accent_hover))
                            .child(t!("home.action.new_connection"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_connection_form(window, cx);
                            })),
                    )
                    .child(
                        div()
                            .id("home-settings")
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .bg(palette.button)
                            .text_color(palette.text)
                            .text_sm()
                            .hover(|style| style.bg(palette.hover))
                            .child(t!("home.action.settings"))
                            .on_click(cx.listener(|_this, _, _, cx| {
                                cx.emit(HomeEvent::OpenSettings);
                            })),
                    ),
            )
            // Search bar + status message
            .child(
                div()
                    .px(px(12.0))
                    .pt(px(12.0))
                    .pb(px(4.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .id("home-search")
                            .relative()
                            .track_focus(&self.search_focus)
                            .w_full()
                            .p(px(8.0))
                            .bg(palette.surface)
                            .rounded(px(4.0))
                            .border_1()
                            .border_color(if search_focused {
                                palette.accent
                            } else {
                                palette.border
                            })
                            .text_color(search_text_color)
                            .text_sm()
                            .cursor_text()
                            .on_click(cx.listener(|this, _, window, cx| {
                                window.focus(&this.search_focus, cx);
                                cx.notify();
                            }))
                            .child(crate::ui::input_text(
                                search_display,
                                search_empty,
                                search_focused,
                                search_marked,
                                "home-search-caret",
                                palette.text,
                            ))
                            .child(crate::ui::ime_input_handler(
                                cx.entity(),
                                self.search_focus.clone(),
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_color(palette.text_muted)
                                    .text_xs()
                                    .child(t!("home.count.connections", count = total)),
                            )
                            .child(
                                div()
                                    .id("home-new-group")
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(3.0))
                                    .cursor_pointer()
                                    .text_color(palette.accent_text)
                                    .text_xs()
                                    .hover(|style| style.bg(palette.panel))
                                    .child(t!("home.action.new_group"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.begin_new_group(window, cx);
                                    })),
                            )
                            .child(
                                div()
                                    .id("home-toggle-view")
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(3.0))
                                    .cursor_pointer()
                                    .text_color(palette.accent_text)
                                    .text_xs()
                                    .hover(|style| style.bg(palette.panel))
                                    .child(match view_mode {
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
                            .child(if let Some(message) = &self.status_message {
                                div()
                                    .text_color(palette.accent_text)
                                    .text_xs()
                                    .child(message.clone())
                            } else {
                                div()
                            }),
                    ),
            )
            // Connection grid/list
            .child(
                div()
                    .id("home-connections")
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .p(px(12.0))
                    .child(content),
            )
            // Sync status bar (FR-F17)
            .child(self.render_sync_status(cx))
            // Context menu overlay (FR-A02)
            .child(self.render_context_menu(cx))
            // Move-to-group picker
            .child(self.render_group_picker(cx))
            // Group create/rename dialog
            .child(self.render_group_dialog(window, cx))
            // New/edit connection dialog
            .child(self.render_connection_form(window, cx))
            // Account select dropdown in the connection form
            .child(self.render_account_dropdown(window, cx))
    }
}

impl HomeView {
    /// Render the sync status bar at the bottom (FR-F17).
    fn render_sync_status(&self, cx: &mut Context<Self>) -> impl gpui_kit::IntoElement {
        let palette = Palette::current(cx);
        let Some(status) = self.sync_status.as_ref() else {
            return div().into_any_element();
        };

        let (dot_color, text_color) = if status.is_error {
            (palette.error, palette.error)
        } else if status.enabled {
            (palette.success, palette.success)
        } else {
            (palette.text_muted, palette.text_muted)
        };

        let label = if status.enabled {
            t!("home.sync.enabled", message = status.message)
        } else {
            t!("home.sync.disabled", message = status.message)
        };

        div()
            .h(px(24.0))
            .bg(palette.surface)
            .flex()
            .flex_row()
            .items_center()
            .px(px(12.0))
            .gap(px(6.0))
            .border_t_1()
            .border_color(palette.border)
            .child(div().w(px(8.0)).h(px(8.0)).rounded_full().bg(dot_color))
            .child(div().text_color(text_color).text_xs().child(label))
            .into_any_element()
    }

    /// Render the context menu overlay when visible (FR-A02).
    fn render_context_menu(&self, cx: &mut Context<Self>) -> impl gpui_kit::IntoElement {
        let palette = Palette::current(cx);
        let Some(menu) = self.context_menu.as_ref() else {
            return div().into_any_element();
        };
        if !menu.visible {
            return div().into_any_element();
        }

        let is_ssh = self
            .state
            .connections
            .get(menu.connection_index)
            .is_some_and(|item| matches!(item.profile.options, ProfileOptions::Ssh(_)));
        let mut actions = vec![(ContextMenuAction::Connect, t!("home.context.connect"))];
        if is_ssh {
            actions.push((ContextMenuAction::OpenSftp, t!("home.context.open_sftp")));
        }
        actions.extend([
            (ContextMenuAction::Edit, t!("home.context.edit")),
            (ContextMenuAction::Clone, t!("home.context.clone")),
            (
                ContextMenuAction::MoveToGroup,
                t!("home.context.move_to_group"),
            ),
            (ContextMenuAction::Delete, t!("home.context.delete")),
        ]);

        div()
            .absolute()
            .left(menu.position.x)
            .top(menu.position.y)
            .w(px(160.0))
            .bg(palette.panel)
            .rounded(px(6.0))
            .border_1()
            .border_color(palette.border)
            .flex()
            .flex_col()
            .py(px(4.0))
            .shadow_lg()
            .children(actions.into_iter().map(|(action, label)| {
                let id: gpui_kit::SharedString =
                    gpui_kit::SharedString::new(format!("ctx-action-{}", label));
                div()
                    .id(id)
                    .px(px(12.0))
                    .py(px(6.0))
                    .cursor_pointer()
                    .text_color(palette.text_secondary)
                    .text_sm()
                    .hover(|style| style.bg(palette.accent))
                    .child(label)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.execute_context_action(action, window, cx);
                    }))
            }))
            .into_any_element()
    }
}

impl HomeView {
    fn render_empty_state(&self, cx: &mut Context<Self>) -> impl gpui_kit::IntoElement {
        let palette = Palette::current(cx);
        div()
            .w_full()
            .py(px(80.0))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .child(
                div()
                    .text_color(palette.text_secondary)
                    .text_lg()
                    .child(t!("home.empty.title")),
            )
            .child(
                div()
                    .text_color(palette.text_muted)
                    .text_sm()
                    .child(t!("home.empty.hint")),
            )
            .child(
                div()
                    .text_color(palette.text_muted)
                    .text_sm()
                    .child(t!("home.empty.local_hint")),
            )
    }

    fn build_sections(
        groups: &[Group],
        connections: &[(ConnectionItem, usize)],
    ) -> Vec<(Option<Group>, Vec<(ConnectionItem, usize)>)> {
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
            sections.push((Some(group.clone()), items));
        }
        let ungrouped: Vec<(ConnectionItem, usize)> = connections
            .iter()
            .enumerate()
            .filter(|(index, _)| !assigned[*index])
            .map(|(_, item)| item.clone())
            .collect();
        if !ungrouped.is_empty() || groups.is_empty() {
            sections.push((None, ungrouped));
        }
        sections
    }

    fn render_sections(
        &self,
        sections: &[(Option<Group>, Vec<(ConnectionItem, usize)>)],
        view_mode: HomeViewMode,
        has_groups: bool,
        cx: &mut Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        let palette = Palette::current(cx);
        div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .children(sections.iter().map(|(group, items)| {
                let header: AnyElement = match group {
                    Some(group) => {
                        let group_id = group.id;
                        let name = group.name.clone();
                        let count = items.len();
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .mb(px(8.0))
                            .child(
                                div()
                                    .text_color(palette.accent_text)
                                    .text_base()
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .child(format!("▾ {name}")),
                            )
                            .child(
                                div()
                                    .text_color(palette.text_muted)
                                    .text_xs()
                                    .child(t!("home.count.connections", count = count)),
                            )
                            .child(div().flex_1())
                            .child(
                                div()
                                    .id(SharedString::new(format!("group-rename-{group_id}")))
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(3.0))
                                    .cursor_pointer()
                                    .text_color(palette.accent_text)
                                    .text_xs()
                                    .hover(|style| style.bg(palette.panel))
                                    .child(t!("home.context.rename"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.begin_rename_group(group_id, window, cx);
                                    })),
                            )
                            .child(
                                div()
                                    .id(SharedString::new(format!("group-delete-{group_id}")))
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(3.0))
                                    .cursor_pointer()
                                    .text_color(palette.error)
                                    .text_xs()
                                    .hover(|style| style.bg(palette.danger_bg))
                                    .child(t!("home.context.delete"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.delete_group(group_id, cx);
                                    })),
                            )
                            .into_any_element()
                    }
                    None => {
                        if has_groups {
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(8.0))
                                .mb(px(8.0))
                                .child(
                                    div()
                                        .text_color(palette.text_muted)
                                        .text_base()
                                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                        .child(t!("home.group.ungrouped")),
                                )
                                .child(
                                    div()
                                        .text_color(palette.text_muted)
                                        .text_xs()
                                        .child(t!("home.count.connections", count = items.len())),
                                )
                                .into_any_element()
                        } else {
                            div().into_any_element()
                        }
                    }
                };

                let body: AnyElement = if items.is_empty() {
                    div()
                        .text_color(palette.text_dim)
                        .text_xs()
                        .child(t!("home.group.empty_hint"))
                        .into_any_element()
                } else {
                    match view_mode {
                        HomeViewMode::Grid => self.render_grid(items, cx).into_any_element(),
                        HomeViewMode::List => self.render_list(items, cx).into_any_element(),
                    }
                };

                div().flex().flex_col().child(header).child(body)
            }))
    }

    fn render_grid(
        &self,
        connections: &[(ConnectionItem, usize)],
        cx: &mut Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        div().flex().flex_row().flex_wrap().gap(px(12.0)).children(
            connections
                .iter()
                .map(|(conn, index)| self.render_card(conn, *index, cx)),
        )
    }

    fn render_list(
        &self,
        connections: &[(ConnectionItem, usize)],
        cx: &mut Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        div().flex().flex_col().gap(px(4.0)).children(
            connections
                .iter()
                .map(|(conn, index)| self.render_row(conn, *index, cx)),
        )
    }

    fn render_card(
        &self,
        conn: &ConnectionItem,
        index: usize,
        cx: &mut Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        let palette = Palette::current(cx);
        let profile = conn.profile.clone();
        let profile_id = conn.profile.id;
        div()
            .id(SharedString::new(format!("conn-card-{}", conn.profile.id)))
            .w(px(220.0))
            .p(px(12.0))
            .bg(palette.surface)
            .rounded(px(6.0))
            .border_1()
            .border_color(palette.border)
            .cursor_pointer()
            .hover(|style| style.bg(palette.panel).border_color(palette.accent))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.connect(&profile, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.open_context_menu(index, event.position, cx);
                }),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(connection_icon_element(conn, 20.0, true, palette.accent))
                    .child(
                        div()
                            .text_color(palette.text)
                            .text_base()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(conn.profile.name.clone()),
                    )
                    .child(div().flex_1())
                    .when(
                        matches!(conn.profile.options, ProfileOptions::Ssh(_)),
                        |el| {
                            let sftp_profile = conn.profile.clone();
                            el.child(
                                div()
                                    .id(SharedString::new(format!("conn-sftp-{profile_id}")))
                                    .px(px(5.0))
                                    .py(px(2.0))
                                    .rounded(px(3.0))
                                    .cursor_pointer()
                                    .text_color(palette.accent_text)
                                    .text_xs()
                                    .hover(|style| style.bg(palette.border))
                                    .child("SFTP")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.open_sftp(&sftp_profile, cx);
                                    })),
                            )
                        },
                    )
                    .child(
                        div()
                            .id(SharedString::new(format!("conn-edit-{profile_id}")))
                            .px(px(5.0))
                            .py(px(2.0))
                            .rounded(px(3.0))
                            .cursor_pointer()
                            .text_color(palette.accent_text)
                            .text_xs()
                            .hover(|style| style.bg(palette.border))
                            .child(t!("home.action.edit"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.begin_edit_profile(profile_id, window, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .text_color(palette.text_muted)
                    .text_sm()
                    .child(conn.summary()),
            )
    }

    fn render_row(
        &self,
        conn: &ConnectionItem,
        index: usize,
        cx: &mut Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        let palette = Palette::current(cx);
        let profile = conn.profile.clone();
        let profile_id = conn.profile.id;
        div()
            .id(SharedString::new(format!("conn-row-{}", conn.profile.id)))
            .w_full()
            .p(px(8.0))
            .bg(palette.surface)
            .rounded(px(4.0))
            .cursor_pointer()
            .hover(|style| style.bg(palette.panel))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.connect(&profile, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.open_context_menu(index, event.position, cx);
                }),
            )
            .child(connection_icon_element(conn, 16.0, false, palette.accent))
            .child(
                div()
                    .text_color(palette.text)
                    .text_base()
                    .child(conn.profile.name.clone()),
            )
            .child(
                div()
                    .text_color(palette.text_muted)
                    .text_sm()
                    .child(conn.summary()),
            )
            .child(div().flex_1())
            .when(
                matches!(conn.profile.options, ProfileOptions::Ssh(_)),
                |el| {
                    let sftp_profile = conn.profile.clone();
                    el.child(
                        div()
                            .id(SharedString::new(format!("conn-row-sftp-{profile_id}")))
                            .px(px(5.0))
                            .py(px(2.0))
                            .rounded(px(3.0))
                            .cursor_pointer()
                            .text_color(palette.accent_text)
                            .text_xs()
                            .hover(|style| style.bg(palette.border))
                            .child("SFTP")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.open_sftp(&sftp_profile, cx);
                            })),
                    )
                },
            )
            .child(
                div()
                    .id(SharedString::new(format!("conn-row-edit-{profile_id}")))
                    .px(px(5.0))
                    .py(px(2.0))
                    .rounded(px(3.0))
                    .cursor_pointer()
                    .text_color(palette.accent_text)
                    .text_xs()
                    .hover(|style| style.bg(palette.border))
                    .child(t!("home.action.edit"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.begin_edit_profile(profile_id, window, cx);
                    })),
            )
    }

    fn render_account_dropdown(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if self
            .account_dropdown
            .is_some_and(|_| !self.focus_handle.is_focused(window))
        {
            self.account_dropdown = None;
        }
        let Some(state) = self.account_dropdown else {
            return div().into_any_element();
        };
        match state.id {
            "connection-account-select" => {
                let current_id = self.connection_form.account_id;
                let mut options = vec![(
                    t!("home.account_dropdown.none").to_string(),
                    current_id.is_none(),
                )];
                for account in &self.state.accounts {
                    options.push((
                        format!("{} (@{})", account.name, account.username),
                        current_id == Some(account.id),
                    ));
                }
                crate::ui::render_dropdown(
                    cx,
                    state,
                    260.0,
                    options,
                    |this, index, _window, cx| {
                        this.connection_form.account_id = if index == 0 {
                            None
                        } else {
                            this.state.accounts.get(index - 1).map(|account| account.id)
                        };
                        this.connection_form.error = None;
                        this.account_dropdown = None;
                        cx.notify();
                    },
                    |this, _window, cx| {
                        this.account_dropdown = None;
                        cx.notify();
                    },
                )
            }
            "connection-group-select" => {
                let current_id = self.connection_form.group_id;
                let mut options =
                    vec![(t!("home.group.ungrouped").to_string(), current_id.is_none())];
                for group in &self.state.groups {
                    options.push((group.name.clone(), current_id == Some(group.id)));
                }
                crate::ui::render_dropdown(
                    cx,
                    state,
                    260.0,
                    options,
                    |this, index, _window, cx| {
                        this.connection_form.group_id = if index == 0 {
                            None
                        } else {
                            this.state.groups.get(index - 1).map(|group| group.id)
                        };
                        this.connection_form.error = None;
                        this.account_dropdown = None;
                        cx.notify();
                    },
                    |this, _window, cx| {
                        this.account_dropdown = None;
                        cx.notify();
                    },
                )
            }
            "connection-icon-select" => self.render_icon_picker(state, cx),
            _ => div().into_any_element(),
        }
    }

    fn render_icon_picker(
        &self,
        state: crate::ui::DropdownState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = Palette::current(cx);
        let selected = self.connection_form.icon.clone();
        let backdrop = div()
            .id(SharedString::new(format!("{}-backdrop", state.id)))
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .size_full()
            .occlude()
            .on_click(cx.listener(|this, _: &gpui_kit::ClickEvent, _window, cx| {
                this.account_dropdown = None;
                cx.notify();
            }));

        let mut tiles: Vec<AnyElement> = Vec::new();
        tiles.push(self.render_icon_tile(
            None,
            t!("home.connection.icon.default").to_string(),
            selected.is_none(),
            palette,
            cx,
        ));
        for icon in crate::icons::OS_ICONS {
            tiles.push(self.render_icon_tile(
                Some(icon.id),
                icon.label.to_string(),
                selected.as_deref() == Some(icon.id),
                palette,
                cx,
            ));
        }

        let menu = div()
            .flex()
            .flex_wrap()
            .gap(px(6.0))
            .p(px(10.0))
            .w(px(326.0))
            .bg(palette.panel)
            .rounded(px(6.0))
            .border_1()
            .border_color(palette.border)
            .shadow_lg()
            .occlude()
            .children(tiles);

        div()
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .size_full()
            .child(backdrop)
            .child(deferred(
                anchored()
                    .position_mode(AnchoredPositionMode::Window)
                    .position(state.position + point(px(0.0), px(4.0)))
                    .child(menu),
            ))
            .into_any_element()
    }

    fn render_icon_tile(
        &self,
        id: Option<&'static str>,
        label: String,
        is_selected: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let color = if is_selected {
            palette.accent
        } else {
            palette.text
        };
        let preview = crate::icons::render(id, 22.0, color).unwrap_or_else(|| {
            div()
                .text_lg()
                .text_color(color)
                .child("🖥")
                .into_any_element()
        });
        div()
            .id(SharedString::new(format!(
                "icon-option-{}",
                id.unwrap_or("default")
            )))
            .w(px(72.0))
            .h(px(62.0))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(4.0))
            .rounded(px(5.0))
            .border_1()
            .border_color(if is_selected {
                palette.accent
            } else {
                palette.border
            })
            .bg(if is_selected {
                palette.dropdown_selected
            } else {
                palette.panel
            })
            .cursor_pointer()
            .hover(|style| style.bg(palette.hover))
            .child(
                div()
                    .h(px(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(preview),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(if is_selected {
                        palette.text_strong
                    } else {
                        palette.text_secondary
                    })
                    .child(label),
            )
            .on_click(
                cx.listener(move |this, _: &gpui_kit::ClickEvent, _window, cx| {
                    this.connection_form.icon = id.map(str::to_string);
                    this.connection_form.error = None;
                    this.account_dropdown = None;
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    fn render_connection_fields(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut fields: Vec<AnyElement> = Vec::new();
        fields.push(
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(8.0))
                .child(self.render_connection_field(CONNECTION_ICON_FIELD, window, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(self.render_connection_field(0, window, cx)),
                )
                .into_any_element(),
        );
        for idx in 1..CONNECTION_FORM_FIELDS {
            if idx == CONNECTION_ICON_FIELD {
                continue;
            }
            fields.push(self.render_connection_field(idx, window, cx));
        }
        fields
    }

    fn render_connection_field(
        &self,
        idx: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = Palette::current(cx);
        let form = &self.connection_form;
        let is_account_field = idx == CONNECTION_ACCOUNT_FIELD;
        let is_group_field = idx == CONNECTION_GROUP_FIELD;
        let is_icon_field = idx == CONNECTION_ICON_FIELD;
        let is_select_field = ConnectionForm::is_select_field(idx);
        let is_focused = form.focused == idx;
        let raw: String = if is_account_field {
            form.account_id
                .and_then(|id| self.state.accounts.iter().find(|account| account.id == id))
                .map(|account| format!("{} (@{})", account.name, account.username))
                .unwrap_or_default()
        } else if is_group_field {
            form.group_id
                .and_then(|id| self.state.groups.iter().find(|group| group.id == id))
                .map(|group| group.name.clone())
                .unwrap_or_default()
        } else if is_icon_field {
            form.icon
                .as_deref()
                .and_then(crate::icons::find)
                .map(|icon| icon.label.to_string())
                .unwrap_or_default()
        } else {
            form.field_value(idx).to_string()
        };
        let is_empty = raw.is_empty();
        let display = if is_select_field && is_empty {
            ConnectionForm::field_placeholder(idx).to_string()
        } else if idx == 5 && !is_empty {
            "•".repeat(raw.chars().count())
        } else if is_empty {
            ConnectionForm::field_placeholder(idx).to_string()
        } else {
            raw.clone()
        };
        let text_color = if is_empty {
            palette.text_dim
        } else {
            palette.text_strong
        };
        let show_caret = is_focused && !is_select_field && self.focus_handle.is_focused(window);
        let marked = if show_caret && idx != 5 {
            self.ime_marked_range.clone()
        } else {
            None
        };
        let input_content = if is_select_field {
            let value_row = if is_icon_field {
                let preview = crate::icons::render(form.icon.as_deref(), 18.0, text_color)
                    .unwrap_or_else(|| {
                        div()
                            .text_color(palette.text_dim)
                            .child("🖥")
                            .into_any_element()
                    });
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .w_full()
                    .gap(px(4.0))
                    .child(preview)
            } else {
                div().flex().flex_row().items_center().child(display)
            };
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .w_full()
                .child(value_row)
                .child(div().text_color(palette.text_muted).child("▾"))
        } else {
            crate::ui::input_text(
                display,
                is_empty,
                show_caret,
                marked,
                ("connection-form-caret", idx),
                palette.text_strong,
            )
        };
        let select_id = if is_account_field {
            Some("connection-account-select")
        } else if is_group_field {
            Some("connection-group-select")
        } else if is_icon_field {
            Some("connection-icon-select")
        } else {
            None
        };
        div()
            .id(SharedString::new(format!("form-field-{idx}")))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .when(is_icon_field, |el| el.w(px(72.0)))
            .cursor_pointer()
            .on_click(
                cx.listener(move |this, event: &gpui_kit::ClickEvent, window, cx| {
                    this.connection_form.focused = idx;
                    window.focus(&this.focus_handle, cx);
                    if let Some(select_id) = select_id {
                        let already_open = this
                            .account_dropdown
                            .as_ref()
                            .is_some_and(|dropdown| dropdown.id == select_id);
                        this.account_dropdown = if already_open {
                            None
                        } else {
                            Some(crate::ui::DropdownState {
                                id: select_id,
                                position: event.position(),
                            })
                        };
                    } else {
                        this.account_dropdown = None;
                    }
                    cx.notify();
                }),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(palette.text_muted)
                    .child(ConnectionForm::field_label(idx)),
            )
            .child(
                div()
                    .relative()
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(4.0))
                    .bg(palette.background)
                    .border_1()
                    .border_color(if is_focused {
                        palette.accent
                    } else {
                        palette.border
                    })
                    .text_sm()
                    .text_color(text_color)
                    .child(input_content)
                    .children(show_caret.then(|| {
                        crate::ui::ime_input_handler(cx.entity(), self.focus_handle.clone())
                    })),
            )
            .into_any_element()
    }

    fn render_connection_form(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let palette = Palette::current(cx);
        if !self.show_connection_form {
            return div().into_any_element();
        }
        let form = &self.connection_form;
        let is_editing = self.editing_profile_id.is_some();
        let title = if is_editing {
            t!("home.connection.form_title_edit")
        } else {
            t!("home.connection.form_title_new")
        };

        div()
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(palette.backdrop)
            .occlude()
            .child(
                div()
                    .w(px(440.0))
                    .p(px(18.0))
                    .bg(palette.surface)
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(palette.border_strong)
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_color(palette.text_strong)
                            .text_lg()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .children(self.render_connection_fields(window, cx))
                    .child(if let Some(error) = &form.error {
                        div()
                            .text_xs()
                            .text_color(palette.error)
                            .child(error.clone())
                    } else {
                        div()
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(palette.text_muted)
                            .child(t!("home.connection.form_hint")),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_end()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("form-cancel")
                                    .px(px(12.0))
                                    .py(px(6.0))
                                    .rounded(px(4.0))
                                    .cursor_pointer()
                                    .bg(palette.button)
                                    .text_sm()
                                    .text_color(palette.text_secondary)
                                    .hover(|style| style.bg(palette.hover))
                                    .child(t!("home.common.cancel"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.close_connection_form(cx);
                                    })),
                            )
                            .child(
                                div()
                                    .id("form-save")
                                    .px(px(12.0))
                                    .py(px(6.0))
                                    .rounded(px(4.0))
                                    .cursor_pointer()
                                    .bg(palette.accent)
                                    .text_sm()
                                    .text_color(palette.on_accent)
                                    .hover(|style| style.bg(palette.accent_hover))
                                    .child(if is_editing {
                                        t!("home.connection.save_changes")
                                    } else {
                                        t!("home.connection.save")
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.submit_connection_form(window, cx);
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_group_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = Palette::current(cx);
        let Some(picker) = self.group_picker.as_ref() else {
            return div().into_any_element();
        };
        let profile_id = picker.profile_id;
        let groups: Vec<(uuid::Uuid, String)> = self
            .state
            .groups
            .iter()
            .map(|group| (group.id, group.name.clone()))
            .collect();
        let group_options: Vec<AnyElement> = groups
            .into_iter()
            .map(|(group_id, name)| {
                div()
                    .id(SharedString::new(format!("group-pick-{group_id}")))
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .bg(palette.background)
                    .text_color(palette.text_secondary)
                    .text_sm()
                    .hover(|style| style.bg(palette.border))
                    .child(name)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.assign_profile_to_group(profile_id, Some(group_id), cx);
                    }))
                    .into_any_element()
            })
            .collect();

        div()
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(palette.backdrop)
            .occlude()
            .child(
                div()
                    .w(px(320.0))
                    .p(px(16.0))
                    .bg(palette.surface)
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(palette.border_strong)
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_color(palette.text_strong)
                            .text_lg()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(t!("home.group.move_title")),
                    )
                    .child(
                        div()
                            .id("group-pick-none")
                            .px(px(8.0))
                            .py(px(6.0))
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .bg(palette.background)
                            .text_color(palette.text_secondary)
                            .text_sm()
                            .hover(|style| style.bg(palette.border))
                            .child(t!("home.group.ungrouped"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.assign_profile_to_group(profile_id, None, cx);
                            })),
                    )
                    .children(group_options)
                    .child(
                        div()
                            .id("group-pick-new")
                            .px(px(8.0))
                            .py(px(6.0))
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .text_color(palette.accent_text)
                            .text_sm()
                            .hover(|style| style.bg(palette.border))
                            .child(t!("home.group.new_and_move"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_new_group_for_profile(profile_id, window, cx);
                            })),
                    )
                    .child(
                        div().flex().flex_row().justify_end().child(
                            div()
                                .id("group-pick-cancel")
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(4.0))
                                .cursor_pointer()
                                .bg(palette.button)
                                .text_sm()
                                .text_color(palette.text_secondary)
                                .hover(|style| style.bg(palette.hover))
                                .child(t!("home.common.cancel"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.group_picker = None;
                                    cx.notify();
                                })),
                        ),
                    ),
            )
            .into_any_element()
    }

    fn render_group_dialog(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let palette = Palette::current(cx);
        let Some(dialog) = self.group_dialog.as_ref() else {
            return div().into_any_element();
        };
        let is_rename = dialog.group_id.is_some();
        let title = if is_rename {
            t!("home.group.rename_title")
        } else {
            t!("home.group.new_title")
        };
        let is_empty = dialog.name.is_empty();
        let display = if is_empty {
            t!("home.group.name_placeholder").to_string()
        } else {
            dialog.name.clone()
        };
        let text_color = if is_empty {
            palette.text_dim
        } else {
            palette.text_strong
        };
        let show_caret = self.focus_handle.is_focused(window);

        div()
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(palette.backdrop)
            .occlude()
            .child(
                div()
                    .w(px(340.0))
                    .p(px(16.0))
                    .bg(palette.surface)
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(palette.border_strong)
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_color(palette.text_strong)
                            .text_lg()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .id("group-dialog-input")
                            .relative()
                            .px(px(8.0))
                            .py(px(6.0))
                            .rounded(px(4.0))
                            .bg(palette.background)
                            .border_1()
                            .border_color(palette.accent)
                            .text_sm()
                            .text_color(text_color)
                            .child(crate::ui::input_text(
                                display,
                                is_empty,
                                show_caret,
                                show_caret.then(|| self.ime_marked_range.clone()).flatten(),
                                "group-dialog-caret",
                                palette.text_strong,
                            ))
                            .on_click(cx.listener(|this, _, window, cx| {
                                window.focus(&this.focus_handle, cx);
                                cx.notify();
                            }))
                            .children(show_caret.then(|| {
                                crate::ui::ime_input_handler(cx.entity(), self.focus_handle.clone())
                            })),
                    )
                    .child(if let Some(error) = &dialog.error {
                        div()
                            .text_xs()
                            .text_color(palette.error)
                            .child(error.clone())
                    } else {
                        div()
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(palette.text_muted)
                            .child(t!("home.group.dialog_hint")),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_end()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("group-dialog-cancel")
                                    .px(px(12.0))
                                    .py(px(6.0))
                                    .rounded(px(4.0))
                                    .cursor_pointer()
                                    .bg(palette.button)
                                    .text_sm()
                                    .text_color(palette.text_secondary)
                                    .hover(|style| style.bg(palette.hover))
                                    .child(t!("home.common.cancel"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.group_dialog = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("group-dialog-save")
                                    .px(px(12.0))
                                    .py(px(6.0))
                                    .rounded(px(4.0))
                                    .cursor_pointer()
                                    .bg(palette.accent)
                                    .text_sm()
                                    .text_color(palette.on_accent)
                                    .hover(|style| style.bg(palette.accent_hover))
                                    .child(t!("home.common.save"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.submit_group_dialog(cx);
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }
}

impl EntityInputHandler for HomeView {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let text = self.active_text(window)?;
        crate::ui::ime_text_for_range(text, range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let text = self.active_text(window)?;
        Some(crate::ui::ime_selected_text_range(text))
    }

    fn marked_text_range(
        &self,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        let text = self.active_text(window)?;
        crate::ui::ime_marked_text_range(text, &self.ime_marked_range)
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ime_marked_range = None;
        let focus_handle = self.ime_focus_handle(window);
        window.notify_text_input_changed(&focus_handle);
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
        let text = self.active_text(window)?;
        Some(crate::ui::text_len_utf16(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        if let tabby_core::profile::ProfileOptions::Ssh(ref mut ssh) = profile.options {
            ssh.user = Some("admin".to_string());
            ssh.port = Some(2222);
        }
        let item = ConnectionItem::new(profile);
        assert_eq!(item.summary(), "admin:2222@example.com");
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
        // HomeView without a vault: lookup returns None, store fails.
        // We can't easily construct a HomeView without a GPUI context,
        // so test the underlying logic via a minimal struct.
        struct MinimalHome {
            vault: Option<tabby_core::Vault>,
        }
        impl MinimalHome {
            fn lookup(&self, profile: &Profile) -> Option<tabby_core::Secret> {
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
        let mut vault = tabby_core::Vault::new(path);
        vault.initialize("master-pw").unwrap();

        let profile = Profile::new_ssh("Test".to_string(), "example.com".to_string());
        let secret = tabby_core::Secret::from_string("s3cret");

        // Store.
        vault.put(&profile.id.to_string(), secret).unwrap();

        // Lookup.
        let found = vault.get(&profile.id.to_string());
        assert!(found.is_some());
        assert_eq!(found.unwrap().as_string().unwrap(), "s3cret");
    }

    #[test]
    fn test_vault_locked_lookup_returns_none() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("vault.json");
        let mut vault = tabby_core::Vault::new(path);
        vault.initialize("master-pw").unwrap();
        vault
            .put("k", tabby_core::Secret::from_string("v"))
            .unwrap();

        // Lock clears secrets.
        vault.lock();
        assert!(vault.get("k").is_none());
    }
}
