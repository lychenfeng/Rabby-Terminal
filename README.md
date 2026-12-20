# Rabby Terminal

A high-performance terminal emulator and SSH client written in Rust with GPUI.

## Overview

Rabby Terminal is a native rewrite of [Tabby](https://github.com/Eugeny/tabby) (formerly Terminus), aiming to provide:

- **Native performance**: GPU-accelerated rendering with GPUI
- **Low memory footprint**: No Electron/Node.js runtime
- **Single binary**: Distributed as a native executable
- **Cross-platform**: macOS, Linux, Windows

## Features

- Terminal emulator with VT220/xterm compatibility
- Local shell support (bash, zsh, pwsh, cmd)
- SSH client with password and public key authentication
- **SFTP dual-pane file browser**: local computer on the left, SSH remote host on the right, with file/folder upload and download, remote directory management, and a shortcut from open SSH tabs via the `⋯` tab menu
- Multi-tab and split-pane support
- Tab bar placement (top / bottom / left / right) and show/hide toggle
- Appearance themes (dark / light / high contrast)
- Configurable terminal font, font size, line height, scrollback, cursor and color schemes
- Configurable profiles and settings
- Configuration sync (WebDAV/S3) with client-side encryption
- Home page with grouped connections

## SFTP File Browser

SFTP opens in its own tab, separate from terminal tabs:

- **Left pane**: local computer file system (starts at the user home directory).
- **Right pane**: remote SSH host file system over the SFTP subsystem.
- **Transfers**: select a file or folder in one pane and click `上传 →` (upload to remote) or `← 下载` (download to local). Folder transfers are recursive; symlinks are skipped.
- **Remote management**: create folder, rename and delete (with confirmation).
- **Entry points**: the `SFTP` button on SSH cards/rows on the Home page, the right-click menu item `打开 SFTP`, or the `⋯` dropdown menu on an already-open SSH terminal tab.
- **Keyboard**: `Tab` switches panes, `↑/↓` moves selection, `Enter` enters a directory, `Backspace` goes to the parent directory, double-click enters a directory.

See [docs/sftp.md](docs/sftp.md) for the detailed design, architecture and known limitations.

## Documentation

- [docs/sftp.md](docs/sftp.md) — SFTP dual-pane browser: usage, architecture and limitations
- [docs/adr/002-sftp-dual-pane.md](docs/adr/002-sftp-dual-pane.md) — ADR for the dual-pane SFTP design
- [PROGRESS.md](PROGRESS.md) — milestone progress and test status
- [TASKS.md](TASKS.md) — task breakdown

## Project Structure

```
rabby-terminal/
├── crates/
│   ├── tabby-app/          # Main application binary
│   ├── tabby-core/         # Core models and configuration
│   ├── tabby-terminal/     # Terminal emulation (future)
│   ├── tabby-ssh/          # SSH client (future)
│   ├── tabby-local/        # Local shell (future)
│   ├── tabby-serial/       # Serial port support
│   ├── tabby-telnet/       # Telnet support
│   ├── tabby-sync/         # Encrypted configuration sync (WebDAV/S3)
│   └── tabby-settings/     # Settings UI
├── assets/                 # Icons, fonts, themes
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