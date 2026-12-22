# Rabby Terminal

[English](README.md) | [简体中文](README.zh-CN.md)

使用 Rust 与 GPUI 编写的高性能终端模拟器及 SSH 客户端。

## 概述

Rabby Terminal 是 [Tabby](https://github.com/Eugeny/tabby)（原名 Terminus）的原生重写版本，目标特性：

- **原生性能**：基于 GPUI 的 GPU 加速渲染
- **低内存占用**：无需 Electron/Node.js 运行时
- **单一二进制**：以原生可执行文件分发
- **跨平台**：macOS、Linux、Windows

## 功能特性

- 兼容 VT220/xterm 的终端模拟器（搜索、括号粘贴、选中即复制、右键/中键粘贴、双击选词、应用光标模式）
- 本地 Shell 支持（bash、zsh、pwsh、cmd）
- SSH 客户端，支持密码与公钥认证、keyboard-interactive 回退、跳板机、端口转发与 SFTP
- Sudo 密码助手：当远端输出 sudo 密码提示时，按 Enter 自动粘贴已保存的 SSH 密码
- **SFTP 双栏文件浏览器**：左侧本地电脑、右侧 SSH 远端主机；支持多选、可编辑路径栏/面包屑与历史导航、可排序列表（隐藏文件开关与过滤）、书签与快捷位置、右键菜单、并发传输队列（暂停/继续/取消/重试、速度/ETA、冲突处理、限速、保留修改时间）、远端文本预览/编辑、chmod、拖放（包括从操作系统拖入上传）、终端联动与重连——并可从已打开的 SSH 标签页通过 `⋯` 标签菜单快速进入
- 串口与 Telnet 连接，提供交互式终端标签页（**基础支持，尚未经过详细测试**）
- 多标签页与分屏支持
- 标签栏位置（顶部/底部/左侧/右侧）与显示/隐藏开关
- 外观主题（深色/浅色/高对比度）
- 可配置的终端字体、字号、行高、回滚行数、光标与配色方案
- 中英文界面本地化（设置页语言选择，实时生效）
- 连接图标选择器，内置操作系统图标（Linux 发行版、macOS、Windows、Android、FreeBSD）
- 可配置的连接档案与设置、加密账号保险箱
- 配置同步（WebDAV/S3），客户端加密
- 首页支持连接分组、搜索、键盘导航与拖拽排序
- 内置 MCP 服务器（Streamable HTTP，仅监听回环地址，Bearer Token），供外部 AI 代理使用：列出/查看标签页、打开连接，并在可配置的允许/拒绝策略（默认拒绝列表）下执行命令并返回精确的 stdout/stderr/退出码

> **注意：** 串口和 Telnet 目前仅提供基础支持，尚未经过详细测试，可能存在不够完善的地方，欢迎反馈问题。

## SFTP 文件浏览器

SFTP 在独立标签页中打开，与终端标签页分开：

- **双栏**：左侧为本地电脑（从用户主目录开始），右侧通过 SFTP 子系统连接远端 SSH 主机。
- **导航**：可编辑路径栏（`Cmd/Ctrl+L`）、可点击的面包屑、前进/后退历史、上一级/主目录、快捷位置菜单与持久化书签（本地与按远端主机分别保存）；打开时恢复每个主机上次的远端路径。
- **列表**：名称 / 大小 / 修改时间 / 权限列，点击列头排序，隐藏文件开关、名称过滤、SVG 文件类型图标、符号链接目标显示，以及面向大目录的虚拟化渲染。
- **选择与操作**：单击、`Cmd/Ctrl` 点击多选、`Shift` 点击范围选择与 `Cmd/Ctrl+A` 全选；右键菜单支持上传/下载、打开、预览/编辑、重命名、删除、chmod、复制路径、在终端中打开以及在文件管理器中显示；双击打开目录、用默认程序打开本地文件、预览远端文件。
- **传输**：多项目队列抽屉，最多 3 个并发传输；显示总进度与当前文件进度、文件计数、速度/ETA；支持暂停/继续、取消、重试、全部取消与清除已完成项。传输选项包括保留修改时间与带宽限制（1/5/10 MB/s）。
- **冲突与续传**：目标冲突时可选择覆盖、跳过、保留两者（`name (1).ext`）或取消，并支持应用到全部；未完成文件按已有字节偏移续传（基于文件大小，不做内容哈希），完成后校验文件大小。文件夹递归传输（跳过符号链接），预先统计总量并自动重试。
- **预览与编辑**：预览最大 2 MB 的远端文本文件（自动识别二进制文件），编辑后通过 SFTP 保存，或下载后用默认程序打开；可复制远端路径。
- **权限**：修改远端（以及 Unix 上的本地）文件的八进制权限位。
- **拖放**：在双栏间拖动项目（支持多选），或从操作系统把文件/文件夹拖到远端栏上传。
- **联动与连接**：在所选目录中打开本地/SSH 终端标签页、在文件管理器中显示本地项目、连接状态指示与手动重连；当服务器支持 statvfs 时显示远端剩余空间。
- **入口**：首页 SSH 卡片/行上的 `SFTP` 按钮、右键菜单中的 `打开 SFTP`，或已打开的 SSH 终端标签页的 `⋯` 下拉菜单。
- **键盘**：`Tab` 切换栏、`↑/↓` 移动选择、`Enter` 打开、`Backspace` 返回上级、`F2` 重命名、`Delete` 删除、`Cmd/Ctrl+A` 全选、`Cmd/Ctrl+R`/`F5` 刷新、`Cmd/Ctrl+F` 过滤、`Cmd/Ctrl+Shift+C` 复制路径，输入字符可跳转到下一个匹配项。

详细设计、架构与已知限制见 [docs/sftp.md](docs/sftp.md)。

## MCP 服务器（AI 代理集成）

Rabby Terminal 可通过 Streamable HTTP（`POST /mcp` + SSE，仅绑定回环地址）把工具暴露给外部 MCP 客户端（Claude Code、Cursor、Zed 等）。服务器**默认关闭**；可在 **设置 → MCP**（或首页（Home）的 `MCP` 菜单）中开启。

- **端点**：`http://127.0.0.1:7642/mcp`（端口可配置），`Authorization: Bearer <token>`；令牌在首次开启时生成并保存在系统密钥链中（可在 设置 → MCP 中复制/重新生成）。
- **工具**：`list_tabs`、`get_screen`、`run_command`、`list_profiles`、`open_profile`、`new_local_tab`、`select_tab`、`close_tab`。
- **命令策略**：仅作用于 MCP 的 `run_command` 工具（在终端中手动输入不受影响）。模式：`denylist`（默认）、`allowlist`、`read_only`；拒绝规则始终优先；复合命令（`;`、`&&`、`||`、`|`、`&`、换行、`$(...)`、反引号）按段逐一检查。
- **精确结果**：`run_command` 在独立子进程中执行每条命令（若给定标签页属于 SSH 会话，则通过 SSH exec 通道执行），返回精确的 `stdout`、`stderr` 与 `exit_code`。

客户端注册示例：

```bash
claude mcp add --transport http rabby http://127.0.0.1:7642/mcp \
  --header "Authorization: Bearer <token>"
```

设计说明见 [docs/adr/003-mcp-server.md](docs/adr/003-mcp-server.md)。

## 文档

- [docs/adr/003-mcp-server.md](docs/adr/003-mcp-server.md) — MCP 服务器：架构、工具、命令策略与安全
- [docs/sftp.md](docs/sftp.md) — SFTP 双栏浏览器：用法、架构与限制
- [docs/ci-cd.md](docs/ci-cd.md) — GitLab CI 打包、Runner 与发布流程
- [docs/adr/001-architecture.md](docs/adr/001-architecture.md) — 架构概览
- [docs/adr/002-sftp-dual-pane.md](docs/adr/002-sftp-dual-pane.md) — 双栏 SFTP 设计 ADR
- [docs/xcode-setup.md](docs/xcode-setup.md) — macOS Xcode 许可证与 Metal 工具链配置
- [PROGRESS.md](PROGRESS.md) — 里程碑进度与测试状态
- [TASKS.md](TASKS.md) — 任务拆分

## 项目结构

```
rabby-terminal/
├── crates/
│   ├── rabby-app/          # 主应用二进制（rabby-terminal）
│   ├── rabby-core/         # 核心模型、配置、保险箱、i18n、扩展
│   ├── rabby-terminal/     # 终端模拟与 GPUI 视图
│   ├── rabby-ssh/          # SSH / SFTP 客户端、端口转发、跳板机、sudo 助手
│   ├── rabby-local/        # 本地 Shell PTY
│   ├── rabby-serial/       # 串口支持
│   ├── rabby-telnet/       # Telnet 支持
│   ├── rabby-sync/         # 加密配置同步（WebDAV/S3）
│   ├── rabby-settings/     # 设置模型与持久化
│   └── rabby-mcp/          # 内置 MCP 服务器
├── assets/                 # 应用图标、系统连接图标
└── docs/                   # 文档与 ADR
```

## 构建

```bash
cargo build
cargo run -p rabby-app        # 构建产物为 rabby-terminal
```

UI 依赖通过 [GPUI Kit](https://github.com/longbridge/gpui-kit)（`gpui-kit` crate，固定到上游 GitHub 仓库的某个提交）引入，它统一再导出 GPUI、组件库 `gpui_kit::component` 与图标资源。

### UI 组件与主题

- 所有交互控件（按钮、输入框、下拉选择、开关、对话框、右键菜单、标签栏、侧边栏、状态栏等）统一使用 `gpui_kit::component` 组件，不在应用代码里直接用 GPUI 原语手写控件。
- 终端网格用 GPUI `canvas` 自绘（无对应组件），其余界面元素均由 GPUI Kit 组件组成。
- 主题使用 GPUI Kit 的语义化 token（`cx.theme()`），`appearance.theme` 的深色 / 浅色 / 高对比度在 `theme.rs` 中映射到 `gpui_kit::component::Theme`（高对比度在深色主题上覆写语义颜色）。
- 图标使用 `gpui_kit::assets::IconName`，并以 `gpui_kit::assets::AllAssets` 注册完整图标目录。
- 弹层（新建/编辑连接、分组、账号、SFTP 对话框、删除确认）通过 `WindowExt::open_dialog` / `open_alert_dialog` 由窗口 `Root` 托管。
- 界面文案通过 `tabby_core::t!` 按键取词，语言包内嵌于 `crates/rabby-core/locales/`（`en.json`、`zh.json`），在设置页「通用」中切换并立即生效。

### 连接图标

连接表单中的「图标」下拉提供 15 个内置操作系统图标（Linux 发行版、macOS、Windows、Android、FreeBSD，SVG 内嵌于 `assets/icons/os/`，采用 Simple Icons CC0 资源）。
所选图标 id 保存在 `Profile.icon` 并随配置同步；未选择时回退为连接类型字形。

### 调试与 UI 驱动

`rabby-app` crate 提供可选 `driver` feature（二进制名 `rabby-terminal`），可在不移动系统指针的情况下驱动真实窗口并截图：

```bash
printf 'click label:"⚙ Settings"\nscreenshot /tmp/settings.png\n' | \
  GPUI_KIT_DRIVER=stdin GPUI_KIT_DRIVER_SIZE=1100x740 \
  cargo run -p rabby-app --features driver
```

## CI / 发布

推送 `v*` 标签时，`.gitlab-ci.yml` 会自动为 Linux（x86_64 / arm64）、macOS（arm64 与 x86_64 分开打包）、Windows（x64 / arm64）构建安装包，上传到 Package Registry 并创建 GitLab Release 页面。Runner 注册与发布流程详见 [docs/ci-cd.md](docs/ci-cd.md)。

## 开发

```bash
cargo test              # 运行测试
cargo fmt               # 格式化代码
cargo clippy            # Lint
cargo deny check licenses   # 校验第三方依赖许可证（需要 cargo-deny）
```

## 技术栈

- **UI**：[GPUI Kit](https://github.com/longbridge/gpui-kit) 组件库（基于 [GPUI](https://github.com/zed-industries/gpui)，GPU 加速）
- **终端**：[alacritty_terminal](https://github.com/alacritty/alacritty)
- **PTY**：[portable-pty](https://github.com/wezterm/wezterm)
- **SSH**：[russh](https://github.com/warp-tech/russh)
- **异步**：[tokio](https://tokio.rs)

## 许可证

Rabby Terminal 采用 MIT 许可证，详见 [LICENSE](LICENSE)。
第三方归属声明与许可证文本见 [NOTICE](NOTICE) 和 [THIRD-PARTY-LICENSES.md](THIRD-PARTY-LICENSES.md)；
`THIRD-PARTY-LICENSES.md` 由 `scripts/ci/generate-third-party-licenses.py` 基于 `Cargo.lock` 生成。

## 致谢

- [Tabby](https://github.com/Eugeny/tabby) — 原始终端模拟器（MIT 许可证）
- [GPUI Kit](https://github.com/longbridge/gpui-kit) — UI 组件与图标资源（Apache-2.0）
- [GPUI](https://github.com/zed-industries/gpui) — UI 框架（Apache-2.0）
- [alacritty_terminal](https://github.com/alacritty/alacritty) — 终端状态机（Apache-2.0）
