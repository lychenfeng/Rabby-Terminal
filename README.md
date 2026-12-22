# Rabby Terminal

[English](README.md) | [简体中文](README.zh-CN.md)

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
- Serial and Telnet connections with interactive terminal tabs (**basic support; not yet thoroughly tested**)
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

> **Note:** Serial and Telnet support is basic and has not yet been thoroughly tested. Expect rough edges and please report any issues.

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
- **Entry points**: the `SFTP` button on SSH cards/rows on the Home page, the right-click menu item `Open SFTP`, or the `⋯` dropdown menu on an already-open SSH terminal tab.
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
- [docs/xcode-setup.md](docs/xcode-setup.md) — macOS Xcode license and Metal toolchain setup
- [PROGRESS.md](PROGRESS.md) — milestone progress and test status
- [TASKS.md](TASKS.md) — task breakdown

## Project Structure

```
rabby-terminal/
├── crates/
│   ├── rabby-app/          # Main application binary (rabby-terminal)
│   ├── rabby-core/         # Core models, configuration, vault, i18n, extensions
│   ├── rabby-terminal/     # Terminal emulation and GPUI view
│   ├── rabby-ssh/          # SSH / SFTP client, forwarding, jump hosts, sudo helper
│   ├── rabby-local/        # Local shell PTY
│   ├── rabby-serial/       # Serial port support
│   ├── rabby-telnet/       # Telnet support
│   ├── rabby-sync/         # Encrypted configuration sync (WebDAV/S3)
│   ├── rabby-settings/     # Settings models and persistence
│   └── rabby-mcp/          # Embedded MCP server
├── assets/                 # App icons, OS connection icons
└── docs/                   # Documentation and ADRs
```

## Building

```bash
cargo build
cargo run -p rabby-app        # Builds the rabby-terminal binary
```

The UI dependency is provided by [GPUI Kit](https://github.com/longbridge/gpui-kit) (the `gpui-kit` crate, pinned to a specific upstream commit on GitHub), which re-exports GPUI, the `gpui_kit::component` component library and the icon assets.

### UI Components and Theme

- All interactive controls (buttons, inputs, selects, switches, dialogs, context menus, tab bars, sidebars, status bars, etc.) use `gpui_kit::component` components; controls are not hand-written with raw GPUI primitives in application code.
- The terminal grid is self-painted with a GPUI `canvas` (there is no corresponding component); all other UI elements are composed of GPUI Kit components.
- Themes use GPUI Kit semantic tokens (`cx.theme()`); `appearance.theme` dark / light / high-contrast is mapped to `gpui_kit::component::Theme` in `theme.rs` (high contrast overrides semantic colors on top of the dark theme).
- Icons use `gpui_kit::assets::IconName`, and the full icon catalog is registered via `gpui_kit::assets::AllAssets`.
- Overlays (new/edit connection, group, account, SFTP dialogs, delete confirmation) are hosted by the window `Root` through `WindowExt::open_dialog` / `open_alert_dialog`.
- UI strings are looked up by key via `tabby_core::t!`; language packs are embedded in `crates/rabby-core/locales/` (`en.json`, `zh.json`) and switch live in the General settings page.

### Connection Icons

The icon picker in the connection form offers 15 built-in OS icons (Linux distributions, macOS, Windows, Android, FreeBSD; SVGs embedded in `assets/icons/os/`, from Simple Icons CC0 resources).
The selected icon id is stored in `Profile.icon` and synced with the configuration; when none is selected, the connection type glyph is used as fallback.

### Debugging and UI Driver

The `rabby-app` crate provides an optional `driver` feature (binary `rabby-terminal`) that can drive a real window and take screenshots without moving the system pointer:

```bash
printf 'click label:"⚙ Settings"\nscreenshot /tmp/settings.png\n' | \
  GPUI_KIT_DRIVER=stdin GPUI_KIT_DRIVER_SIZE=1100x740 \
  cargo run -p rabby-app --features driver
```

## CI / Releases

`.gitlab-ci.yml` automatically builds installers for Linux (x86_64 / arm64), macOS (arm64 and x86_64 packaged separately) and Windows (x64 / arm64) when a `v*` tag is pushed, uploads them to the Package Registry and creates a GitLab Release page. See [docs/ci-cd.md](docs/ci-cd.md) for runner registration and the release flow.

## Development

```bash
cargo test              # Run tests
cargo fmt               # Format code
cargo clippy            # Lint
cargo deny check licenses   # Verify third-party licenses (requires cargo-deny)
```

## Technology Stack

- **UI**: [GPUI Kit](https://github.com/longbridge/gpui-kit) component library (based on [GPUI](https://github.com/zed-industries/gpui), GPU accelerated)
- **Terminal**: [alacritty_terminal](https://github.com/alacritty/alacritty)
- **PTY**: [portable-pty](https://github.com/wezterm/wezterm)
- **SSH**: [russh](https://github.com/warp-tech/russh)
- **Async**: [tokio](https://tokio.rs)

## License

Rabby Terminal is licensed under the MIT License - see [LICENSE](LICENSE) for details.
Third-party attributions and license texts are in [NOTICE](NOTICE) and [THIRD-PARTY-LICENSES.md](THIRD-PARTY-LICENSES.md);
`THIRD-PARTY-LICENSES.md` is generated from `Cargo.lock` by `scripts/ci/generate-third-party-licenses.py`.

## Acknowledgments

- [Tabby](https://github.com/Eugeny/tabby) - Original terminal emulator (MIT License)
- [GPUI Kit](https://github.com/longbridge/gpui-kit) - UI components and icon assets (Apache-2.0)
- [GPUI](https://github.com/zed-industries/gpui) - UI framework (Apache-2.0)
- [alacritty_terminal](https://github.com/alacritty/alacritty) - Terminal state machine (Apache-2.0)
