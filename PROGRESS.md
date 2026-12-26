# Tabby-Rust 项目进度报告

> 生成时间：2026-12-21（更新：SFTP UI 完整功能——多选/排序/过滤/路径编辑/转输队列/冲突处理/预览编辑/权限/收藏夹/终端联动/重连）
> 版本：v0.1.0

## 项目概述

Tabby-Rust 是使用 Rust + GPUI 重写的高性能终端模拟器和 SSH 客户端，旨在提供原生性能、低内存占用和单一二进制分发。

## 已完成里程碑

### ✅ M-A: 终端内核 (100% 完成)

**真实实现**（非占位）：
- `vterm.rs` TerminalCore：alacritty_terminal 0.25.1 包装，VT 解析、回滚、选中、搜索、颜色解析；`word_selection_at` 支持双击选词（含 Unicode 宽字符）
- `view.rs` TerminalView：GPUI canvas 渲染器，单元格网格、键盘输入编码、鼠标选中、滚轮、剪贴板；修复了绘制坐标未基于 canvas bounds origin 的问题；新增增量搜索（Cmd/Ctrl+F，高亮匹配、上下跳转）、括号粘贴（bracketed paste）、OSC 动态标题同步到标签页；选中即复制（copy-on-select）、右键 / 中键粘贴、双击选词、Tab / Shift-Tab 转发（`SendTab` / `SendBackTab` 动作）；按 `TermMode::APP_CURSOR`（DECCKM）编码方向键与 Home/End 为 SS3 序列，兼容 vim 等全屏程序
- `workspace.rs` WorkspaceView：多标签页 + 固定「首页」标签页 + 终端区域 + LocalPtySession（alacritty EventLoop），PTY Wakeup 事件驱动实时重绘；新标签页标题使用本地化「本地终端」并可被 OSC 动态标题替换
- 104 个 rabby-terminal 测试（含 17 个 vterm、11 个 view、8 个 zmodem）

### ✅ M-B: SSH 客户端 (100% 完成)

**真实 russh 集成**：
- `client.rs` SshHandler/SshSession：russh::client::Handler、known_hosts 校验、密码/公钥/键盘交互认证、accept-new 未知主机信任并记录 known_hosts、密码认证失败时回退 keyboard-interactive
- `session.rs`（rabby-app）：后台线程 + 独立 tokio runtime 运行交互式 SSH shell，远程输出/输入/resize 与 TerminalView 双向桥接；支持密码、私钥路径及 ~/.ssh 默认私钥自动探测
- **SFTP 双栏文件管理**（详见 `docs/sftp.md`、ADR-002）：
  - `sftp.rs` SftpClient：`russh-sftp` 包装，提供 `canonicalize` / `list` / `read_file` / `read_file_limited` / `write_file` / `upload` / `download` / `upload_with_progress` / `download_with_progress` / `create_dir` / `remove_file` / `remove_dir` / `remove_dir_all`（递归、跳过符号链接）/ `rename` / `set_permissions` / `set_mtime` / `read_link` / `free_space` / `metadata` / `exists`；`TransferControl` 支持暂停/继续/取消，`TransferOptions` 支持限速与保留 mtime；流式 64 KB 分块、完成后校验大小；`plan_transfer` 仅在目标小于源时续传，不再静默跳过同大小文件
  - `SshSession::open_sftp`：在 SSH 连接上打开 session 通道并请求 `sftp` 子系统，返回 `SftpClient`
  - `sftp_session.rs`：每个 SFTP 标签页一个后台线程 + `current_thread` tokio runtime；命令循环保持响应，`Transfer` 以独立 tokio 任务并发执行（信号量限制 3 个并发）；支持 Transfer / Pause / Resume / Cancel / CancelAll / ResolveConflict / CreateDir / Delete（批量递归）/ Rename / Chmod / ReadFile / WriteFile / Reconnect；响应覆盖 Connection（连接中/已连接/已断开）、Listed（含远程可用空间）、TransferStarted / Progress（整体字节 + 文件计数）/ Conflict / TransferFinished、FileContent / FileSaved；预扫描目录得到总大小与文件数，单文件失败自动重试 2 次；冲突通过 oneshot 等待 UI 决策（覆盖/跳过/保留两者/取消，可应用到本次所有冲突）；断线后线程保持存活等待 `Reconnect`
  - `sftp_view.rs`：GPUI 双栏视图——可编辑路径栏 + 面包屑 + 后退/前进历史；名称/大小/修改时间/权限四列可排序，`uniform_list` 虚拟滚动；隐藏文件开关、实时名称过滤、图标按文件类型显示、符号链接显示目标；`Cmd/Ctrl`/`Shift` 多选与批量上传/下载/删除；右键上下文菜单；拖拽（选中批量、双栏互拖、OS 文件拖入远程上传）；底部可折叠传输队列（进度条、速度、ETA、暂停/继续/取消/重试/移除、清除已完成、全部取消、保留 mtime 与限速选项）；自定义冲突面板与文本预览覆盖层；远程文本预览/编辑（2 MB 上限、二进制检测）与下载后打开；八进制权限修改；快速位置与持久化收藏夹（`sftp-state.json` 同时记录每个主机上次远程路径）；连接状态圆点与重新连接；本地/远程「在终端中打开」与「在文件管理器中显示」；状态栏显示选中汇总/条目数/远程剩余空间/快捷键提示
  - 入口：Home 的 SSH 卡片/列表行 `SFTP` 按钮、右键菜单「打开 SFTP」、已打开 SSH 终端标签页的 `⋯` 下拉菜单 → `SFTP`（复用已解析的凭据）
  - `workspace.rs`：`TabContent` 支持 Terminal / Sftp 两类标签页；`TabSession::Sftp` 关闭时发送 `Shutdown`；新增 `open_local_terminal_at` / `open_ssh_terminal_at` 供 SFTP 联动；SftpView 传入已解析 Profile 与工作区弱引用；标签栏为 SSH 标签页渲染 `⋯` 按钮，经 gpui-kit `dropdown_menu` 提供 `SFTP` 菜单项
  - 已知限制：续传仅按文件大小不校验内容哈希；目录传输跳过符号链接且不保留目录时间戳/权限；预览仅文本 ≤ 2 MB；编辑为整文件覆盖非原子写；不支持远程拖出到 Finder、服务端复制/移动、压缩解压、回收站；终端与 SFTP 标签页未共享连接且断线需手动重连
- **sudo 密码粘贴**（`sudo_password.rs` + `session.rs`）：`SudoPromptMatcher` 识别多语言 `[sudo] password for ...` 提示与 Ubuntu 26.04 sudo-rs 的 `[sudo: authenticate] Password:` 提示（含本地化标签、自定义 `-p`/`SUDO_PROMPT` 与嵌套方括号；匹配前剥离 shell 集成 OSC/CSI 转义序列，支持逐字节分片与行边界重置），远程提示时在终端显示「Tabby · Press Enter to paste saved password」提示；用户按 Enter 即改为发送已保存的 SSH 密码（仅当提示用户与连接用户一致时）
- `forward.rs` PortForward/ForwardSession：本地端口转发（direct-tcpip 通道 + 双向 TCP 复制）
- `jump.rs` JumpHost：跳板机 direct-tcpip 隧道（`connect_via_jumps` 多跳 / `connect_through_jump` 单跳）
- `algorithms.rs` AlgorithmPrefs：KEX/cipher/MAC/host-key 常量 + russh::Preferred 转换
- `login_script.rs` LoginScript：序列命令 + 延迟 + async execute
- `importers.rs` OpenSSH config 解析器 → profiles
- `x11.rs` X11Config + request_x11_forwarding + parse_x11_display
- 69 个 SSH 测试（含 sudo prompt 匹配、`plan_transfer` 续传判定）

### ✅ M-C: 配置与设置 (100% 完成)

- `vault.rs` Vault：Argon2id KDF + XChaCha20-Poly1305 AEAD + blake3 校验 + zeroize（T-C06）
- `settings.rs` SettingsView：外观/终端/SSH/通用分区设置；首页「⚙ 设置」入口 + 「← 返回首页」；设置持久化到 `settings.yaml`
- 外观设置生效（`theme.rs` 映射到 gpui-kit `Theme`）：
  - 主题：深色 / 浅色 / 高对比度（深色 + 语义颜色覆写），通过 `Theme::change` / `Theme::update` 切换，组件与自定义布局统一读取 `cx.theme()` token
  - 标签页位置：顶部 / 底部 / 左侧 / 右侧；水平位置使用 gpui-kit `TabBar`/`Tab`，竖向位置使用 `Sidebar`；「显示标签栏」开关实际控制标签栏显隐
- 终端设置全部实时应用到已打开与新建的标签页：字体、字号、回滚行数、光标形状、光标闪烁、配色方案
  - 新增「行间距」配置项 `terminal.line_height`（1.0×–2.5×，步长 0.1，默认 1.4；旧配置缺省自动补默认值）
  - 通用字体项 `Monospace` 会按平台映射为 Menlo / Consolas / DejaVu Sans Mono，避免字体缺失告警
  - `TerminalCore` 运行时支持切换配色方案与回滚历史，修复快照忽略配色方案的问题
- `rabby-core`：`Group` 模型迁入 `group.rs`，`AppConfig` 持久化 `profiles` + `groups`
- 10 个 vault 测试；账号模型 `account.rs`（密码/私钥认证）；rabby-core 共 74 个测试
- 设置页「账号」分区：账号列表、新建/编辑/删除；账号与密码整体经主密码派生密钥加密存入 `accounts.vault`（Argon2id + XChaCha20-Poly1305），`settings.yaml` 不保存账号明文；支持解锁/锁定保险箱
- **多语言（FR-CF06）**：`rabby-core/i18n.rs` 按键取词的轻量本地化，语言包内嵌 `locales/en.json` / `zh.json`，缺失键回退英文；设置页「通用」提供语言选择，切换后 `i18n::set_language` 立即生效并刷新窗口；默认语言来自 `settings.yaml` 的 `general.language`
- **连接图标选择**：连接表单新增「图标」下拉，内置 15 个 Simple Icons OS SVG（`assets/icons/os/`，`icons.rs` 内嵌并通过 gpui-kit `Icon` 渲染），保存到 `Profile.icon` 并随配置/同步包往返；未选择时回退为连接类型字形

### ✅ M-D: 扩展连接 (75% 完成)

- `rabby-serial` crate：SerialSession（波特率/数据位/校验/停止位/流控）+ 后台读线程（T-D01）
- `rabby-telnet` crate：TelnetSession + RFC 854 IAC 解析 + 选项协商（T-D02）
- `zmodem.rs` ZmodemMonitor：rz/sz/流头检测（T-D03，P2 best-effort）
- 算法/登录脚本/导入器/X11（T-D04，见 M-B）
- 15 个 serial/telnet 测试 + 8 个 zmodem 测试
- **应用集成**：串口/Telnet 已接入交互式终端标签页（`workspace.rs` `build_serial_tab`/`build_telnet_tab` + `session.rs` `run_serial_session`/`run_telnet_session`）；Home 新建/编辑连接表单支持 SSH/串口/Telnet 类型切换（串口端口/波特率/数据位/校验/停止位/流控）；窗口内边距设置生效
- **跳板机**：`jump.rs` 实现 `direct-tcpip` 隧道（`connect_via_jumps` 多跳 + `connect_through_jump` 单跳），`SshSession::connect_over_stream` 经隧道握手，上游会话由 `keepalive` 保持；Home SSH 表单新增跳板机字段（`[user@]host[:port]`）
- **Zmodem 检测**：输出流接入 `ZmodemMonitor`，检测到 rz/sz 时终端内提示并发送桌面通知（完整 rz/sz 传输仍待补）

### 🔄 M-E: 平台与打磨 (部分完成)
- `tray.rs` 已接入主程序（托盘菜单：新建标签/设置/退出），`notifications.rs` 已用于 Zmodem 与更新通知（文件拖放待补）
- `portable.rs` + `url_handler.rs`（启动参数 `rabby-terminal://` URL 分发）+ `updater.rs`（启动时检查更新并通知）
- **待完成**：T-E03 NFR 优化（性能/内存/启动/可访问性）

### ✅ M-F: 配置同步 + Home (核心完成)

- `rabby-sync` crate：models/crypto/backend/layout/keychain/flow
  - Argon2id + XChaCha20-Poly1305 + blake3 + zeroize（T-F01/F02）
  - Backend trait + LocalDirBackend（T-F04）；WebDAV（PROPFIND XML 递归 list / MKCOL / exists / Basic+Bearer）与 S3 兼容（endpoint/region/path-style / HeadObject exists）完整实现
  - 对象布局 + manifest + 历史快照 + 修剪（T-F07）
  - 钥匙串 + 文件降级（T-F03）
  - 同步流程：enable/push/pull/sync（按稳定 ID 合并回传）+ 可配置历史保留 + 离线错误可见（T-F08）
  - 跨设备还原 `restore_into` + 幂等合并（T-F09）
  - 设置页「同步」分区：WebDAV / S3 兼容 / 本地目录配置，测试连接、立即同步、从远端还原；后端凭据存钥匙串，主密码仅内存；首页状态栏同步状态联动（T-F18）
  - 账号同步：SyncPayload 新增 accounts + 账号密钥 SecretRecord（随包 AEAD 加密）；合并/还原幂等，还原后写回本地加密账号保险箱（新设备自动以主密码初始化）（T-F19）
  - SSH 连接表单可选择已保存账号（点击或 ←/→ 切换），连接时从已解锁保险箱解析用户名/密码或私钥及口令（T-F19）
- **UI 组件化迁移**：全部界面改用 `gpui-kit` 组件库（`Button`、`Input`/`InputState`、`Select`/`SelectState`、`Switch`、`Dialog`/`AlertDialog`、`PopupMenu`/`ContextMenu`、`TabBar`、`Sidebar`、`StatusBar`、`Empty`、`Alert`、`GroupBox`、`Label`、图标 `AllAssets`）：
  - 删除自绘输入框/光标/IME/下拉菜单实现（移除 `ui.rs`），由 `InputState`/`SelectState` 接管文本编辑、IME 与键盘交互
  - 新建连接、新建/重命名分组、移动到分组、账号表单、SFTP 新建目录/重命名/删除确认均改由窗口 `Root` 托管的对话框
  - 首页连接卡片/行右键菜单改用 `ContextMenuExt`；同步状态与 SFTP 状态栏改用 `StatusBar`
  - `main.rs` 使用 `gpui_kit::open_window` 与 `gpui_kit::assets::AllAssets`；新增 `--features driver` 用于真实窗口驱动与截图验证
- `home.rs` HomeView/HomeState：
  - 默认启动落地页，作为标签栏固定「⌂ 首页」标签，与终端标签共存
  - 首次启动自动导入 `~/.ssh/config`；支持手动导入
  - 新建/编辑/克隆/删除连接；连接类型支持 SSH / 串口 / Telnet，表单含名称、类型、图标、分组、账号、主机/端口/用户/私钥/密码/跳板机或串口参数
  - 搜索框按名称/主机/IP/用户/分组实时过滤，`↑↓` 选择、`Enter` 连接、`Esc` 清空；选中项随过滤自动更新
  - 分组分区展示、未分组区、空状态引导；分组新建/重命名/删除、移动到分组选择器；分组与归属持久化到 `config.yaml`
  - 网格/列表视图切换；连接卡片/行支持拖拽排序与拖入分组/未分组；右键上下文菜单（连接/打开 SFTP（仅 SSH）/编辑/克隆/移动到分组/删除）；SSH 卡片/行提供 SFTP 快捷按钮
- rabby-sync 70 个测试（含 WebDAV / S3 本地模拟服务集成测试）+ rabby-app 75 个测试（2 ignored）+ rabby-core 74 个测试

### ✅ M-H: MCP 服务（外部 AI Agent 接入）

- `rabby-core/src/mcp.rs`：`McpSettings` + `CommandPolicy` 纯逻辑策略引擎——命令按 shell 控制操作符（`;` `&&` `||` `|` `&` 换行）与命令替换（`$(...)`、反引号）切段逐段校验；`deny` 始终优先于 `allow`；`denylist`（默认）/ `allowlist` / `read_only` 三种模式；glob 匹配程序名与整段命令；环境变量前缀与完整路径归一化；解析失败保守拒绝；16 个单测
- `crates/rabby-mcp/`（新 crate，`rmcp` 3.16 + `axum` + `tokio`）：`RabbyMcpServer` 实现 `ServerHandler`，暴露 8 个工具（`list_tabs` / `get_screen` / `run_command` / `list_profiles` / `open_profile` / `new_local_tab` / `select_tab` / `close_tab`）；`RunningMcpServer` 在独立线程 + tokio runtime 中以 **Streamable HTTP（POST + SSE）** 仅监听 `127.0.0.1`；Bearer Token 鉴权中间件（常量时间比较、401）、`allowed_hosts` 防 DNS rebinding、`allowed_origins` 拒绝浏览器跨站 Origin；`/health` 探活
- `exec.rs`：`exec_local` 以独立子进程（`sh -c` / `cmd /C`，独立进程组）执行命令，捕获精确 `stdout` / `stderr` / `exit code`（含信号名），带超时与进程组 `SIGKILL`、1 MiB 输出上限
- `crates/rabby-ssh/src/client.rs`：`SshSession::exec_capture` 经 SSH exec 通道返回精确 stdout/stderr/exit code（`ExecOutput`）；`rabby-app/src/session.rs` 提取 `connect_ssh_session` 复用跳板机连接
- `rabby-app/src/mcp_service.rs`：`UiBackend` 实现 `McpBackend`，通过 tokio `mpsc` + `oneshot` 把 UI 操作转发到 GPUI 前台任务（不阻塞 UI 线程）；`run_command` 指定 SSH 标签页时在独立线程上远程 exec，否则本地执行；`McpController` 按设置启停/重启服务；token 存系统钥匙串（`mcp-token`），首次启用自动生成
- `rabby-app/src/workspace.rs`：`mcp_tabs` / `mcp_screen_text` / `switch_tab_by_str` / `close_tab_by_str` / `mcp_ssh_launch`；`rabby-terminal/src/vterm.rs` `text_lines` 支持可见区或回滚历史读取
- 设置界面新增独立「MCP」分区：启用开关、传输（仅 Streamable HTTP）、端口、地址、令牌（显示/复制/重新生成）、策略模式、`run_command` 与会话控制开关、白名单/黑名单多行编辑、运行状态与客户端配置示例；`settings.yaml` 的 `mcp` 字段全部可在界面配置（旧配置缺省自动补默认）
- Home 顶部栏新增「MCP」菜单按钮：显示开关状态，一键开启/关闭并进入「MCP 设置」
- 测试：rabby-core mcp 16 + rabby-mcp 9 单测与 9 个端到端测试（鉴权/工具列表/黑白名单/复合命令/allowlist/运行时策略变更/Origin/Host 校验）
- ADR：`docs/adr/003-mcp-server.md`

### ✅ M-G: 扩展点 (60% 完成)

- `extension.rs` ExtensionHost：命令/Profile Provider/设置页/主题/快捷键注册（T-G01）
- `extension_loader.rs`：manifest 发现 + semver 兼容检查 + 原生扩展注册（T-G02）
- SemVer + check_compatibility（T-G03）
- 9 个 extension loader 测试
- **待完成**：T-G04 WASM 运行时（后续里程碑）

## 项目结构

```
Tabby-Rust/
├── crates/
│   ├── rabby-core/          # 核心模型 + account + group/config + vault + i18n + extension + mcp 策略 (90 tests)
│   ├── rabby-terminal/      # 终端模拟 + GPUI view + zmodem (105 tests)
│   ├── rabby-local/         # 本地 shell PTY (3 tests, 2 ignored)
│   ├── rabby-ssh/           # SSH / SFTP 客户端 + sudo 密码助手 (69 tests)
│   ├── rabby-settings/      # 设置管理 (21 tests)
│   ├── rabby-serial/        # 串口 (7 tests)
│   ├── rabby-telnet/        # Telnet (8 tests)
│   ├── rabby-sync/          # 配置同步 (70 tests)
│   ├── rabby-mcp/           # 嵌入式 MCP 服务（Streamable HTTP + 命令策略执行）(18 tests)
│   └── rabby-app/           # 主应用 GPUI (77 tests, 2 ignored)
├── assets/
├── docs/adr/
├── Cargo.toml               # Workspace
├── IMPLEMENTATION_PLAN.md   # 全功能实现计划
├── TASKS.md                 # 任务清单
└── PROGRESS.md              # 本报告
```

## 测试统计

| Crate | 测试数 | 状态 |
|-------|--------|------|
| rabby-core | 90 | ✅ 通过 |
| rabby-terminal | 105 | ✅ 通过 |
| rabby-local | 3 | ✅ 通过 (2 ignored) |
| rabby-ssh | 69 | ✅ 通过 |
| rabby-settings | 23 | ✅ 通过 |
| rabby-serial | 7 | ✅ 通过 |
| rabby-telnet | 8 | ✅ 通过 |
| rabby-sync | 70 | ✅ 通过 |
| rabby-mcp | 18 | ✅ 通过 |
| rabby-app | 77 | ✅ 通过 (2 ignored) |
| **总计** | **470** | **✅ 全部通过 (4 ignored)** |

## 技术栈

- **UI 框架**: GPUI Kit（`gpui-kit` crate，固定提交自自建 GitLab 镜像，统一再导出 GPUI、组件库与图标资源）
- **终端模拟**: alacritty_terminal 0.25.1
- **PTY**: portable-pty 0.9 + alacritty EventLoop
- **SSH**: russh 0.48 + russh-keys + russh-sftp 2.4
- **串口**: serialport 4.10
- **加密**: argon2 0.6 + chacha20poly1305 0.11 + zeroize 1.9 + blake3 1.8
- **钥匙串**: keyring 4.2
- **异步运行时**: tokio
- **序列化**: serde + serde_yaml/serde_json
- **本地化**: `tabby_core::i18n`（编译期内嵌 `en.json` / `zh.json`）

### 本轮新增实现
- 串口/Telnet 应用内交互式标签页与 Home 表单
- 终端搜索、括号粘贴、OSC 动态标题、窗口内边距
- 终端选中即复制、右键/中键粘贴、双击选词、Tab/Shift-Tab 转发、应用光标模式（DECCKM）方向键编码
- Home 搜索键盘导航（↑↓/Enter/Esc）与选中高亮、连接卡片/行拖拽排序、拖入分组/未分组
- 跳板机 direct-tcpip 隧道与表单字段
- SFTP 传输进度/取消、本地↔远程拖拽传输、双栏新建/重命名/删除、基于文件大小的续传与跳过已完成文件
- sudo 提示自动粘贴已保存的 SSH 密码（按 Enter 触发）
- 多语言 UI（英文 / 中文）与连接 OS 图标选择器
- 品牌更名为 Rabby Terminal、应用图标与托盘图标、GitLab CI 打包发布流水线
- 托盘菜单接入、启动 URL 分发、启动检查更新通知、Zmodem 检测提示
- 嵌入式 MCP 服务：Streamable HTTP（POST + SSE）+ Bearer Token + 黑白名单命令策略 + 精确 stdout/stderr/exit code + 设置页 MCP 分区 + Home MCP 菜单

## 待完成任务

### M-A / M-F 体验打磨
- T-F14: 分组拖拽排序、分组图标/颜色设置（连接的拖拽排序与拖入分组已实现）
- 本地终端新标签标题自动编号


### M-E: 平台与打磨
- T-E01 剩余: 文件拖放（drag & drop）
- T-E03: NFR 优化（性能/内存/启动/可访问性）

### M-G 剩余
- T-G04: WASM 插件运行时（后续里程碑）

## 2026-12 SSH / SFTP 增量（`feat/ssh-gaps` 分支）

- SSH：设置页默认端口/用户/私钥/known_hosts 路径/压缩实际生效；本地端口转发（Profile 每行 `本地端口:目标主机:目标端口`）；登录脚本（多行、连接后逐条发送）；Agent 认证（Unix `SSH_AUTH_SOCK` / Windows OpenSSH 管道与 Pageant）；OpenSSH `ProxyJump` 映射与多跳跳板机链。
- SFTP：从 SSH 标签页打开时复用 SSH 连接；支持跳板机；密码重试与主机密钥变更弹窗；递归传输保留文件/目录权限与 mtime（开启保留时间选项）；远程编辑原子写入 + 并发修改检测；二进制十六进制预览；OS 文件拖入本地面板复制；打开/切换标签自动聚焦。
- 后续增量：SSH 设置页可配置 keepalive / 空闲超时、算法偏好（KEX/cipher/MAC/host key）、Agent 转发；首页快速连接对话框；动态 SOCKS5（`D 端口`）与远程端口转发（`R`）；SFTP 图片预览、移动与创建副本。
- 详细差距与待办见 `docs/ssh-sftp-gaps.md`。

## 已知限制

1. **GPUI pre-1.0**: API 可能变动；通过 `gpui-kit` 固定 git rev 锁定
2. **UI 文本渲染**: 依赖 `gpui-kit` 内置的 GPUI 平台后端与字体系统（`font-kit`）；Linux 需安装对应系统库（见 `docs/ci-cd.md`）
3. **Jump host**: 已实现多跳 direct-tcpip 隧道；跳板机复用目标连接凭据（暂不支持为每一跳单独配置凭据）
4. **sudo 密码粘贴**: 仅当 sudo 提示的用户名与已保存 SSH 连接用户一致时提供粘贴（sudo-rs 提示不显示用户名，按连接用户处理）；不适用于 `sudo -u` 其他用户或传统 sudo 的自定义提示格式
5. **串口/Telnet UI**: 已接入交互式标签页与 Home 表单；Telnet NAWS 选项协商、串口 P2 功能（readline/hex/换行转换/自动重连）未实现
6. **PTY 测试**: 部分标记 ignored，需真实 shell 环境
7. **拖拽排序**: 连接卡片/行可拖拽排序与拖入分组；分组本身的不支持拖拽排序，分组图标/颜色模型已存在但界面未提供
8. **SSH 密码保存**: 连接表单直接输入的密码明文存储于 `config.yaml`；推荐使用设置页「账号」中的保险箱账号
9. **同步范围**: 当前同步包包含 Profiles（含 `icon`）、Groups、加密账号保险箱中的账号（accounts）与账号密钥；独立旧 Vault 文件中的凭据尚未接入
10. **同步后端凭据降级**: 系统钥匙串不可用时，WebDAV/S3 后端凭据降级为 0600 权限本地文件，后续应做本地加密
11. **窗口内边距**: 已应用到工作区根布局
12. **SFTP 传输能力**: 支持并发队列（最多 3 个同时）、进度条/速度/ETA、暂停/继续/取消/重试/全部取消、限速与保留 mtime 选项、冲突处理（覆盖/跳过/保留两者/取消 + 应用到本次全部）、完成后校验大小、单文件失败自动重试 2 次；续传仅按文件大小不校验内容哈希，同大小文件通过冲突对话框显式选择，不自动跳过；传输期间可正常浏览远程目录
13. **SFTP 文件夹传输**: 预扫描统计总大小/文件数；递归传输跳过符号链接；文件可选保留 mtime，目录权限/时间戳不保留
14. **SFTP 本地面板**: 支持新建文件夹/重命名/批量递归删除/过滤/隐藏文件切换/Unix 权限修改
15. **SFTP 交互与视图**: 支持可编辑路径栏与面包屑、后退/前进历史、四列排序、`uniform_list` 虚拟滚动、多选与批量操作、右键菜单、双栏拖拽与 OS 拖入上传、文本预览与远程编辑（≤ 2 MB，非原子整文件写）、快捷位置与持久化收藏夹、上次远程路径恢复、本地/远程在终端打开与文件管理器显示、状态栏信息、连接状态与手动重连
16. **SFTP 连接复用**: 每个 SFTP 标签页独立建立 SSH 连接，未与终端标签页共享连接；断线后需手动点击「重新连接」，无自动重连
17. **SFTP 其他限制**: 不支持远程文件拖出到 Finder、服务端复制/移动（仅重命名）、压缩解压、回收站、哈希校验、owner/group 编辑、本地文件系统监听刷新、可拖动列宽与网格/缩略图视图
18. **本地化**: 界面主要文案已本地化；终端搜索框占位符等少数位置仍为英文硬编码

## 许可证

MIT License - 详见 [LICENSE](LICENSE) 文件。

---

**项目状态**: 🟢 积极开发中
**当前版本**: v0.1.0
**最后更新**: 2026-12-20
**测试**: 431 通过 / 0 失败 / 4 ignored