# Rabby Terminal

A high-performance terminal emulator and SSH client written in Rust with GPUI.

## Overview

Rabby Terminal is a native rewrite of [Tabby](https://github.com/Eugeny/tabby) (formerly Terminus), aiming to provide:

- **Native performance**: GPU-accelerated rendering with GPUI
- **Low memory footprint**: No Electron/Node.js runtime
- **Single binary**: Distributed as a native executable
- **Cross-platform**: macOS, Linux, Windows

## Features

- Terminal emulator with VT220/xterm compatibility (search, bracketed paste, copy-on-select, right/middle-click paste, double-click word selection, application cursor mode)
- Local shell support (bash, zsh, pwsh, cmd)
- SSH client with password and public key authentication, keyboard-interactive fallback, jump hosts, port forwarding and SFTP
- Sudo prompt helper: when the remote prints a sudo password prompt, press Enter to paste the saved SSH password
- **SFTP dual-pane file browser**: local computer on the left, SSH remote host on the right, with multi-select, editable path bar/breadcrumbs and history, sortable list with hidden-file toggle and filter, bookmarks and quick locations, context menus, a concurrent transfer queue (pause/resume/cancel/retry, speed/ETA, conflict resolution, rate limit, mtime preservation), remote text preview/edit, chmod, drag-and-drop (including uploads dropped from the OS), terminal integration and reconnect — with a shortcut from open SSH tabs via the `⋯` tab menu
- Serial and Telnet connections with interactive terminal tabs
- Multi-tab and split-pane support
- Tab bar placement (top / bottom / left / right) and show/hide toggle
- Appearance themes (dark / light / high contrast)
- Configurable terminal font, font size, line height, scrollback, cursor and color schemes
- English / Chinese UI localization (settings language selector, applied live)
- Connection icon picker with built-in OS icons (Linux distributions, macOS, Windows, Android, FreeBSD)
- Configurable profiles and settings, encrypted account vault
- Configuration sync (WebDAV/S3) with client-side encryption
- Home page with grouped connections, search, keyboard navigation and drag-and-drop reordering
- Embedded MCP server (Streamable HTTP, loopback only, Bearer token) for external AI agents: list/inspect tabs, open connections, and run commands with exact stdout/stderr/exit code under a configurable allow/deny policy (deny list by default)

## SFTP File Browser

SFTP opens in its own tab, separate from terminal tabs:

- **Dual panes**: local computer on the left (starts at the user home directory) and the remote SSH host on the right over the SFTP subsystem.
- **Navigation**: editable path bar (`Cmd/Ctrl+L`), clickable breadcrumbs, back/forward history, up/home, quick-location menu and persistent bookmarks (local and per remote host); the last remote path per host is restored on open.
- **Lists**: Name / Size / Modified / Permissions columns with click-to-sort, hidden-file toggle, name filter, SVG file-type icons, symlink target display, and virtualized rendering for large directories.
- **Selection and actions**: single, `Cmd/Ctrl`-click multi-select, `Shift`-click range and `Cmd/Ctrl+A`; right-click context menus for upload/download, open, preview/edit, rename, delete, chmod, copy path, open in terminal and reveal in file manager; double-click opens directories, opens local files with the default app and previews remote files.
- **Transfers**: multi-item queue drawer with up to 3 concurrent transfers, overall and current-file progress, file counts, speed/ETA, pause/resume, cancel, retry, cancel-all and clear-finished. Transfer options include preserving modification time and a bandwidth limit (1/5/10 MB/s).
- **Conflicts and resume**: destination conflicts prompt for overwrite, skip, keep both (`name (1).ext`) or cancel, with an apply-to-all toggle; partial files resume from the existing byte offset (size-based, no content hash) and completed files are size-verified. Folder transfers are recursive (symlinks skipped) with pre-scanned totals and automatic retry.
- **Preview and editing**: preview remote text files up to 2 MB (binary files detected), edit and save them back over SFTP, or download and open in the default app; copy remote paths.
- **Permissions**: change octal permission bits for remote and (on Unix) local files.
- **Drag and drop**: drag items between panes (with multi-selection), or drop files/folders from the OS onto the remote pane to upload.
- **Integration and connection**: open a local/SSH terminal tab already in the selected directory, reveal local items in the file manager, connection status indicator and manual reconnect, with remote free-space reporting when the server supports statvfs.
- **Entry points**: the `SFTP` button on SSH cards/rows on the Home page, the right-click menu item `打开 SFTP`, or the `⋯` dropdown menu on an already-open SSH terminal tab.
- **Keyboard**: `Tab` switches panes, `↑/↓` moves selection, `Enter` opens, `Backspace` goes up, `F2` renames, `Delete` removes, `Cmd/Ctrl+A` selects all, `Cmd/Ctrl+R`/`F5` refreshes, `Cmd/Ctrl+F` filters, `Cmd/Ctrl+Shift+C` copies paths, and typing a character jumps to the next matching entry.

See [docs/sftp.md](docs/sftp.md) for the detailed design, architecture and known limitations.

## MCP Server (AI Agent Integration)

Rabby Terminal can expose its tools to external MCP clients (Claude Code, Cursor, Zed, …) over Streamable HTTP (`POST /mcp` + SSE) bound to loopback only. The server is **off by default**; enable it in **Settings → MCP** (or the `MCP` menu on the Home page).

- **Endpoint**: `http://127.0.0.1:7642/mcp` (port configurable), `Authorization: Bearer <token>`; the token is generated on first enable and stored in the system keychain (copy/regenerate in Settings → MCP).
- **Tools**: `list_tabs`, `get_screen`, `run_command`, `list_profiles`, `open_profile`, `new_local_tab`, `select_tab`, `close_tab`.
- **Command policy**: applies only to the MCP `run_command` tool (typing in the terminal is unaffected). Modes: `denylist` (default), `allowlist`, `read_only`; deny rules always win; compound commands (`;`, `&&`, `||`, `|`, `&`, newlines, `$(...)`, backticks) are checked segment by segment.
- **Exact results**: `run_command` runs each command in its own subprocess (or an SSH exec channel when a tab of an SSH session is given) and returns exact `stdout`, `stderr` and `exit_code`.

Example client registration:

```bash
claude mcp add --transport http rabby http://127.0.0.1:7642/mcp \
  --header "Authorization: Bearer <token>"
```

See [docs/adr/003-mcp-server.md](docs/adr/003-mcp-server.md) for the design.

## Documentation

- [docs/adr/003-mcp-server.md](docs/adr/003-mcp-server.md) — MCP server: architecture, tools, command policy and security
- [docs/sftp.md](docs/sftp.md) — SFTP dual-pane browser: usage, architecture and limitations
- [docs/ci-cd.md](docs/ci-cd.md) — GitLab CI packaging, runners and release flow
- [docs/adr/001-architecture.md](docs/adr/001-architecture.md) — architecture overview
- [docs/adr/002-sftp-dual-pane.md](docs/adr/002-sftp-dual-pane.md) — ADR for the dual-pane SFTP design
- [PROGRESS.md](PROGRESS.md) — milestone progress and test status
- [TASKS.md](TASKS.md) — task breakdown

## Project Structure

```
rabby-terminal/
├── crates/
│   ├── tabby-app/          # Main application binary (rabby-terminal)
│   ├── tabby-core/         # Core models, configuration, vault, i18n, extensions
│   ├── tabby-terminal/     # Terminal emulation and GPUI view
│   ├── tabby-ssh/          # SSH / SFTP client, forwarding, jump hosts, sudo helper
│   ├── tabby-local/        # Local shell PTY
│   ├── tabby-serial/       # Serial port support
│   ├── tabby-telnet/       # Telnet support
│   ├── tabby-sync/         # Encrypted configuration sync (WebDAV/S3)
│   └── tabby-settings/     # Settings models and persistence
├── assets/                 # App icons, OS connection icons
└── docs/                   # Documentation and ADRs
```

## Building

```bash
cargo build
cargo run -p tabby-app        # 构建产物为 rabby-terminal
```

UI 依赖通过 [GPUI Kit](https://gitlab.chenfengly.com/opensource/gpui-kit)（`gpui-kit` crate，固定提自自建 GitLab 镜像）
引入，它统一再导出 GPUI、组件库 `gpui_kit::component` 与图标资源。

### UI 组件与主题

- 所有交互控件（按钮、输入框、下拉选择、开关、对话框、右键菜单、标签栏、侧边栏、状态栏等）统一使用
  `gpui_kit::component` 组件，不在应用代码里直接用 GPUI 原语手写控件。
- 终端网格用 GPUI `canvas` 自绘（无对应组件），其余界面元素均由 GPUI Kit 组件组成。
- 主题使用 GPUI Kit 的语义化 token（`cx.theme()`），`appearance.theme` 的深色 / 浅色 / 高对比度
  在 `theme.rs` 中映射到 `gpui_kit::component::Theme`（高对比度在深色主题上覆写语义颜色）。
- 图标使用 `gpui_kit::assets::IconName`，并以 `gpui_kit::assets::AllAssets` 注册完整图标目录。
- 弹层（新建/编辑连接、分组、账号、SFTP 对话框、删除确认）通过 `WindowExt::open_dialog` /
  `open_alert_dialog` 由窗口 `Root` 托管。
- 界面文案通过 `tabby_core::t!` 按键取词，语言包内嵌于 `crates/tabby-core/locales/`
  （`en.json`、`zh.json`），在设置页「通用」中切换并立即生效。

### 连接图标

连接表单中的「图标」下拉提供 15 个内置操作系统图标（Linux 发行版、macOS、Windows、
Android、FreeBSD，SVG 内嵌于 `assets/icons/os/`，采用 Simple Icons CC0 资源）。
所选图标 id 保存在 `Profile.icon` 并随配置同步；未选择时回退为连接类型字形。

### 调试与 UI 驱动

`tabby-app` crate 提供可选 `driver` feature（二进制名 `rabby-terminal`），可在不移动系统指针的情况下驱动真实窗口并截图：

```bash
printf 'click label:"⚙ Settings"\nscreenshot /tmp/settings.png\n' | \
  GPUI_KIT_DRIVER=stdin GPUI_KIT_DRIVER_SIZE=1100x740 \
  cargo run -p tabby-app --features driver
```

## CI / Releases

`.gitlab-ci.yml` 在推送 `v*` 标签时自动为 Linux（x86_64 / arm64）、macOS（universal arm64 + x86_64）、
Windows（x64 / arm64）构建安装包，上传 Package Registry 并创建 GitLab Release 页面。
Runner 注册与发布流程详见 [docs/ci-cd.md](docs/ci-cd.md)。

## Development

```bash
cargo test              # Run tests
cargo fmt               # Format code
cargo clippy            # Lint
```

## Technology Stack

- **UI**: [GPUI Kit](https://gitlab.chenfengly.com/opensource/gpui-kit) 组件库（基于 [GPUI](https://github.com/zed-industries/zed)，GPU 加速）
- **Terminal**: [alacritty_terminal](https://github.com/alacritty/alacritty)
- **PTY**: [portable-pty](https://github.com/wezterm/wezterm)
- **SSH**: [russh](https://github.com/wormi4ok/russh)
- **Async**: [tokio](https://tokio.rs)

## License

MIT License - see [LICENSE](LICENSE) file for details.

## Acknowledgments

- [Tabby](https://github.com/Eugeny/tabby) - Original terminal emulator (MIT License)
- [GPUI](https://github.com/zed-industries/zed) - UI framework (Apache-2.0)
- [alacritty_terminal](https://github.com/alacritty/alacritty) - Terminal state machine (Apache-2.0)