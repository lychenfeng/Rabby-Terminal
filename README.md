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
- Multi-tab and split-pane support
- Tab bar placement (top / bottom / left / right) and show/hide toggle
- Appearance themes (dark / light / high contrast)
- Configurable terminal font, font size, line height, scrollback, cursor and color schemes
- Configurable profiles and settings
- Configuration sync (WebDAV/S3) with client-side encryption
- Home page with grouped connections

## Project Structure

```
Tabby-Rust/
├── crates/
│   ├── tabby-app/          # Main application binary
│   ├── tabby-core/         # Core models and configuration
│   ├── tabby-terminal/     # Terminal emulation (future)
│   ├── tabby-ssh/          # SSH client (future)
│   ├── tabby-local/        # Local shell (future)
│   ├── tabby-serial/       # Serial port (future)
│   ├── tabby-telnet/       # Telnet (future)
│   └── tabby-settings/     # Settings UI (future)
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