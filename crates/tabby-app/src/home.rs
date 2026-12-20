use gpui::{
    App, Context, FocusHandle, Focusable, InteractiveElement, IntoElement, ParentElement, Render,
    StatefulInteractiveElement, Styled, Window, div, px, rgb,
};
use tabby_core::profile::{Profile, ProfileType};
use tabby_sync::models::Group;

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
    pub search_query: String,
    pub view_mode: HomeViewMode,
}

impl HomeState {
    pub fn new() -> Self {
        Self {
            connections: Vec::new(),
            groups: Vec::new(),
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

/// The Home page GPUI view (FR-H01..H05, FR-A01..A04, FR-G01..G05).
pub struct HomeView {
    state: HomeState,
    focus_handle: FocusHandle,
    /// Callback invoked when a connection is activated (one-click connect).
    on_connect: Option<Box<dyn Fn(&Profile) + 'static>>,
    /// Right-click context menu state (FR-A02).
    context_menu: Option<ContextMenuState>,
    /// Sync status for the status bar (FR-F17).
    sync_status: Option<SyncStatusInfo>,
    /// Vault for credential lookup (FR-HC01/HC02).
    vault: Option<tabby_core::Vault>,
}

/// State for the right-click context menu (FR-A02).
#[derive(Debug, Clone)]
pub struct ContextMenuState {
    /// The connection the menu was opened for.
    pub connection_index: usize,
    /// Screen position of the menu.
    pub position: gpui::Point<gpui::Pixels>,
    /// Whether the menu is currently visible.
    pub visible: bool,
}

/// Context menu actions available for a connection (FR-A02).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextMenuAction {
    Connect,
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
            on_connect: None,
            context_menu: None,
            sync_status: None,
            vault: None,
        }
    }

    pub fn state(&self) -> &HomeState {
        &self.state
    }

    pub fn state_mut(&mut self) -> &mut HomeState {
        &mut self.state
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

    /// Set the sync status shown in the status bar (FR-F17).
    pub fn set_sync_status(&mut self, status: SyncStatusInfo, cx: &mut Context<Self>) {
        self.sync_status = Some(status);
        cx.notify();
    }

    /// Open the context menu for a connection at the given position (FR-A02).
    pub fn open_context_menu(
        &mut self,
        connection_index: usize,
        position: gpui::Point<gpui::Pixels>,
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
    pub fn execute_context_action(&mut self, action: ContextMenuAction, cx: &mut Context<Self>) {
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
                self.connect(&profile);
            }
            ContextMenuAction::Delete => {
                let id = self.state.connections[index].profile.id;
                self.state.remove_profile(id);
                cx.notify();
            }
            ContextMenuAction::Clone => {
                let mut clone = self.state.connections[index].profile.clone();
                clone.id = uuid::Uuid::new_v4();
                clone.name = format!("{} (副本)", clone.name);
                self.state.connections.push(ConnectionItem::new(clone));
                cx.notify();
            }
            ContextMenuAction::Edit | ContextMenuAction::MoveToGroup => {
                // Edit/move-to-group would open a dialog; for now just notify.
                tracing::info!("Context action {:?} requested", action);
            }
        }
    }

    fn connect(&self, profile: &Profile) {
        if let Some(ref f) = self.on_connect {
            f(profile);
        }
    }
}

impl Focusable for HomeView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for HomeView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let connections = self.state.filtered_connections();
        let view_mode = self.state.view_mode;

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x1e1e1e))
            .track_focus(&self.focus_handle)
            // Header
            .child(
                div()
                    .h(px(48.0))
                    .bg(rgb(0x2d2d30))
                    .flex()
                    .flex_row()
                    .items_center()
                    .px(px(16.0))
                    .border_b_1()
                    .border_color(rgb(0x3e3e42))
                    .child(
                        div()
                            .text_color(rgb(0x007acc))
                            .text_lg()
                            .font_weight(gpui::FontWeight::BOLD)
                            .child("⚡ Tabby-Rust Home")
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_color(rgb(0x858585))
                            .text_sm()
                            .child(format!("{} connections", self.state.connections.len()))
                    ),
            )
            // Search bar
            .child(
                div()
                    .p(px(12.0))
                    .child(
                        div()
                            .w_full()
                            .p(px(8.0))
                            .bg(rgb(0x252526))
                            .rounded(px(4.0))
                            .border_1()
                            .border_color(rgb(0x3e3e42))
                            .text_color(rgb(0x858585))
                            .text_sm()
                            .child(if self.state.search_query.is_empty() {
                                "Search connections...".to_string()
                            } else {
                                self.state.search_query.clone()
                            }),
                    ),
            )
            // Connection grid/list
            .child({
                let content: gpui::AnyElement = match view_mode {
                    HomeViewMode::Grid => Self::render_grid(&connections, cx).into_any_element(),
                    HomeViewMode::List => Self::render_list(&connections, cx).into_any_element(),
                };
                div()
                    .id("home-connections")
                    .flex_1()
                    .overflow_y_scroll()
                    .p(px(12.0))
                    .child(content)
            })
            // Empty state
            .child(if connections.is_empty() {
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_color(rgb(0x858585))
                            .text_lg()
                            .child("No connections yet")
                    )
                    .child(
                        div()
                            .text_color(rgb(0x656565))
                            .text_sm()
                            .child("Create a profile or import from OpenSSH config to get started")
                    )
            } else {
                div()
            })
            // Sync status bar (FR-F17)
            .child(self.render_sync_status())
            // Context menu overlay (FR-A02)
            .child(self.render_context_menu(cx))
    }
}

impl HomeView {
    /// Render the sync status bar at the bottom (FR-F17).
    fn render_sync_status(&self) -> impl gpui::IntoElement {
        let Some(status) = self.sync_status.as_ref() else {
            return div().into_any_element();
        };

        let (dot_color, text_color) = if status.is_error {
            (rgb(0xf14c4c), rgb(0xf14c4c))
        } else if status.enabled {
            (rgb(0x4ec9b0), rgb(0x4ec9b0))
        } else {
            (rgb(0x858585), rgb(0x858585))
        };

        let label = if status.enabled {
            format!("同步已启用 · {}", status.message)
        } else {
            format!("同步未启用 · {}", status.message)
        };

        div()
            .h(px(24.0))
            .bg(rgb(0x252526))
            .flex()
            .flex_row()
            .items_center()
            .px(px(12.0))
            .gap(px(6.0))
            .border_t_1()
            .border_color(rgb(0x3e3e42))
            .child(
                div()
                    .w(px(8.0))
                    .h(px(8.0))
                    .rounded_full()
                    .bg(dot_color),
            )
            .child(
                div()
                    .text_color(text_color)
                    .text_xs()
                    .child(label),
            )
            .into_any_element()
    }

    /// Render the context menu overlay when visible (FR-A02).
    fn render_context_menu(&self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let Some(menu) = self.context_menu.as_ref() else {
            return div().into_any_element();
        };
        if !menu.visible {
            return div().into_any_element();
        }

        let actions = [
            (ContextMenuAction::Connect, "连接"),
            (ContextMenuAction::Edit, "编辑"),
            (ContextMenuAction::Clone, "克隆"),
            (ContextMenuAction::MoveToGroup, "移动到分组"),
            (ContextMenuAction::Delete, "删除"),
        ];

        div()
            .absolute()
            .left(menu.position.x)
            .top(menu.position.y)
            .w(px(160.0))
            .bg(rgb(0x2d2d30))
            .rounded(px(6.0))
            .border_1()
            .border_color(rgb(0x3e3e42))
            .flex()
            .flex_col()
            .py(px(4.0))
            .shadow_lg()
            .children(actions.into_iter().map(|(action, label)| {
                let id: gpui::SharedString =
                    gpui::SharedString::new(format!("ctx-action-{}", label));
                div()
                    .id(id)
                    .px(px(12.0))
                    .py(px(6.0))
                    .cursor_pointer()
                    .text_color(rgb(0xcccccc))
                    .text_sm()
                    .hover(|style| style.bg(rgb(0x007acc)))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.execute_context_action(action, cx);
                    }))
            }))
            .into_any_element()
    }
}

impl HomeView {
    fn render_grid<'a>(
        connections: &[&ConnectionItem],
        _cx: &mut Context<Self>,
    ) -> impl gpui::IntoElement {
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(px(12.0))
            .children(connections.iter().map(|conn| Self::render_card(conn)))
    }

    fn render_list<'a>(
        connections: &[&ConnectionItem],
        _cx: &mut Context<Self>,
    ) -> impl gpui::IntoElement {
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .children(connections.iter().map(|conn| Self::render_row(conn)))
    }

    fn render_card(conn: &ConnectionItem) -> impl gpui::IntoElement {
        div()
            .w(px(220.0))
            .p(px(12.0))
            .bg(rgb(0x252526))
            .rounded(px(6.0))
            .border_1()
            .border_color(rgb(0x3e3e42))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_color(rgb(0x007acc))
                            .text_lg()
                            .child(conn.type_icon()),
                    )
                    .child(
                        div()
                            .text_color(rgb(0xcccccc))
                            .text_base()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(conn.profile.name.clone()),
                    ),
            )
            .child(
                div()
                    .text_color(rgb(0x858585))
                    .text_sm()
                    .child(conn.summary()),
            )
    }

    fn render_row(conn: &ConnectionItem) -> impl gpui::IntoElement {
        div()
            .w_full()
            .p(px(8.0))
            .bg(rgb(0x252526))
            .rounded(px(4.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .child(
                div()
                    .text_color(rgb(0x007acc))
                    .child(conn.type_icon()),
            )
            .child(
                div()
                    .text_color(rgb(0xcccccc))
                    .text_base()
                    .child(conn.profile.name.clone()),
            )
            .child(div().flex_1())
            .child(
                div()
                    .text_color(rgb(0x858585))
                    .text_sm()
                    .child(conn.summary()),
            )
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
        state.add_profile(Profile::new_ssh("Dev Box".to_string(), "dev.example.com".to_string()));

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
        vault.put("k", tabby_core::Secret::from_string("v")).unwrap();

        // Lock clears secrets.
        vault.lock();
        assert!(vault.get("k").is_none());
    }
}