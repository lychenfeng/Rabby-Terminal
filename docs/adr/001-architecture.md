# ADR-001: Architecture Decision

## Status
Accepted

## Context
Tabby-Rust is a rewrite of the Tabby terminal emulator using Rust + GPUI.
We need to define the architecture and key design decisions.

## Decision

### Workspace Structure
- Monorepo with Cargo workspace
- Multiple crates for separation of concerns:
  - `tabby-core`: Core models, configuration, profile management
  - `tabby-app`: Main application entry point, GPUI integration
  - `tabby-terminal`: Terminal emulation and rendering
  - `tabby-ssh`: SSH client functionality
  - `tabby-local`: Local shell integration
  - `tabby-serial`: Serial port support
  - `tabby-telnet`: Telnet client
  - `tabby-settings`: Settings UI

### Technology Choices
- **UI**: GPUI Kit components (`gpui-kit`, re-exporting GPU-accelerated GPUI); terminal grid self-painted with GPUI `canvas`
- **Terminal**: alacritty_terminal (VT state machine)
- **PTY**: portable-pty (cross-platform PTY)
- **SSH**: russh (pure Rust SSH)
- **Async**: tokio
- **Serialization**: serde + serde_yaml

### Data Flow
- UI thread: GPUI rendering and input dispatch only
- Session tasks: Background threads/tasks for PTY/SSH
- Terminal grid: Shared state via Arc<Mutex<...>>

## Consequences
- Clean separation of concerns
- Reusable core logic
- Native performance without Electron overhead
- Single binary distribution