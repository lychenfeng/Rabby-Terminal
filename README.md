# Tabby-Rust

A high-performance terminal emulator and SSH client written in Rust with GPUI.

## Overview

Tabby-Rust is a native rewrite of [Tabby](https://github.com/Eugeny/tabby) (formerly Terminus), aiming to provide:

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
Tabby-Rust/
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
cargo run -p tabby-app
```

## Development

```bash
cargo test              # Run tests
cargo fmt               # Format code
cargo clippy            # Lint
```

## Technology Stack

- **UI**: [GPUI](https://github.com/zed-industries/zed) (GPU-accelerated)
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