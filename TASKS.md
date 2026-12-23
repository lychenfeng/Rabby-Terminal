# Tabby-Rust 开发任务拆解

> 依据 `../REQUIREMENTS.md`（v2.0 完整版）与 `../AGENTS.md`（架构）拆分。
> 状态：`[ ]` 未开始 · `[~]` 进行中 · `[x]` 已完成
> **当前状态：M-A/M-B/M-C/M-D/M-E(大部分)/M-F(核心+Home+设置页同步)/M-G(部分)/M-H(MCP 服务) 已完成，470 测试通过（4 ignored）**。

## 里程碑（对应 `REQUIREMENTS.md` §18）

- **M-A 终端内核** — 终端模拟器 / 标签分屏 / 本地 Shell
- **M-B SSH 客户端** — SSH 连接、认证、known_hosts
- **M-C 配置与设置** — Profile / 配置 / 快捷键 / 主题 / 安全
- **M-D 扩展连接** — 串口 / Telnet / SFTP / Zmodem / 转发 / X11
- **M-E 平台与打磨** — 托盘 / 菜单 / 拖放 / 通知 / 便携 / 自动更新
- **M-F 配置同步 + Home 首页** — 加密同步（WebDAV / S3）与分组首页
- **M-G 扩展点** — 稳定扩展接口（WASM 后续）
- **M-H MCP 服务** — 外部 AI Agent 经 Streamable HTTP 调用工具，黑白名单命令策略

---

## M-A 终端内核

- [x] T-A00 搭建 Cargo workspace + `rust-toolchain.toml` + rustfmt/clippy + `.gitignore`
- [x] T-A01 接入 `alacritty_terminal`：VT 解析 + 网格状态机（FR-T01）— **真实实现**（vterm.rs TerminalCore）
- [x] T-A02 接入 `portable-pty`：本地 PTY 会话（FR-T02）
- [x] T-A03 GPUI 自定义终端视图：网格自绘 + 等宽字体度量（FR-T10）— **view.rs TerminalView**；支持可配置行间距（默认 1.4×）、字号/字体实时更新
- [x] T-A04 光标形态/闪烁、回滚缓冲、Unicode 宽字符（FR-T03/T04/T05）
- [x] T-A05 高速输出流控（backpressure）、resize/SIGWINCH（FR-T06/T08）
- [x] T-A06 选择/复制/粘贴、搜索（FR-T07/T11/T12）— **增量搜索、括号粘贴、选中即复制、右键/中键粘贴、双击选词；Tab/Shift-Tab 转发；按应用光标模式（DECCKM）编码方向键与 Home/End**
- [x] T-A07 配色方案（ANSI 16/256/truecolor）（FR-T09）— **内置预设已接入设置页并运行时生效（Default / Monokai / Dracula / Solarized Dark）**
- [x] T-A08 多标签页（FR-B01）— **workspace.rs 多标签 + 固定首页标签页，支持新建/切换/关闭**
- [x] T-A09 嵌套分屏（FR-B02）
- [x] T-A10 本地 shell profile 与自动探测（FR-L01/L02）

## M-B SSH 客户端

- [x] T-B01 接入 `russh`：SSH 连接（host/port/user）（FR-SSH01）— **真实 russh 集成**（client.rs + session.rs 交互式 shell）
- [x] T-B02 密码认证 + 公钥认证 + known_hosts 校验（FR-SSH02/03/04）— **含 accept-new 首次信任记录、keyboard-interactive 回退，以及 sudo 提示时按 Enter 粘贴已保存 SSH 密码（`sudo_password.rs`）**
- [x] T-B03 SSH profile 字段与连接管理集成（FR-SSH05）— **Home 点击连接 → 新标签页交互式 SSH 会话；表单支持跳板机与 OS 图标选择（`Profile.icon`）**
- [x] T-B04 跳板机 / Agent 转发 / 端口转发 / SFTP（FR-SSH06/07/08/11）— **SFTP/转发/跳板已实现**（sftp.rs/forward.rs/jump.rs）
  - [x] SFTP 子系统通道与 `SftpClient`（流式上传/下载、符号链接目录识别、目录排序）
  - [x] 独立 SFTP 标签页 + 本地/远程双栏界面（`sftp_session.rs` + `sftp_view.rs`，详见 `docs/sftp.md`）
  - [x] 文件/文件夹递归上传下载（跳过符号链接），上传 / 下载按钮与目标面板自动刷新
  - [x] 远程新建文件夹 / 重命名 / 批量递归删除（确认）；本地同样支持新建/重命名/批量递归删除
  - [x] 入口：Home 卡片/行「SFTP」按钮、右键「打开 SFTP」、已连接 SSH 标签页 `⋯` 下拉菜单 → `SFTP`
  - [x] 完整 SFTP UI：可编辑路径栏/面包屑/前进后退历史、四列排序、隐藏文件开关、名称过滤、多选与批量上传/下载/删除、右键菜单、`uniform_list` 虚拟滚动、文件类型图标、符号链接目标显示
  - [x] 传输队列：最多 3 并发、整体/文件进度、速度/ETA、暂停/继续/取消/重试/全部取消/清除已完成、保留 mtime、限速、单文件失败自动重试、完成大小校验、目录预扫描、冲突处理（覆盖/跳过/保留两者/取消 + 应用全部）
  - [x] 文本预览/远程编辑（2 MB 上限、二进制检测、下载并打开）、八进制权限修改、快速位置与持久化收藏夹/上次远程路径、连接状态与手动重连、远程剩余空间
  - [x] 本地↔远程拖拽（多选）与 OS 拖入上传；本地/远程「在终端中打开」与文件管理器显示
  - [x] 从 SSH 终端标签页打开 SFTP 时共享连接；SFTP 支持跳板机、密码重试与主机密钥变更弹窗、目录权限/mtime 保留、原子编辑与远端变更检测、自动聚焦（续传仍不校验内容哈希；不支持远程拖出到 Finder、服务端复制/移动、压缩解压等）
- [x] T-B05 快速连接、会话保活（FR-SSH13/16）— **parse_ssh_url + keepalive**

## M-C 配置与设置

- [x] T-C01 Profile 模型 + 本地 YAML 持久化（FR-P01/P02、FR-CF05）
- [x] T-C02 分层配置（平台默认 + 用户覆盖）（FR-CF01）
- [x] T-C03 设置界面（FR-CF02）— **settings.rs（GPUI 分区设置视图，首页「⚙ 设置」入口 + settings.yaml 持久化）**；外观（主题/标签页位置/显示标签栏）与终端（字体/字号/行间距/回滚/光标/配色）设置均已生效；通用分区支持语言选择（FR-CF06）
- [x] T-C04 快捷键系统 + 命令体系（FR-K01/K03）
- [x] T-C05 主题/明暗配色（FR-TM01/TM03）— **深色 / 浅色 / 高对比度映射到 gpui-kit `Theme`（app/theme.rs），组件与界面统一读取 `cx.theme()` token**
- [x] T-C06 安全存储 vault + OS 钥匙串 + 日志脱敏（FR-SEC01/03/04）— **vault.rs（Argon2id+XChaCha20-Poly1305+zeroize）**
- [x] T-C07 账号列表与管理 — **rabby-core/account.rs + account_service.rs AccountVault + settings.rs「账号」分区**：新建/编辑/删除账号，密码 / 私钥认证；账号与密码整体使用主密码加密保存在本地 `accounts.vault`（Argon2id + XChaCha20-Poly1305），支持解锁/锁定
- [x] T-C08 多语言（FR-CF06）— **`tabby_core::i18n` 按键取词，内嵌 `locales/en.json` / `zh.json`，设置页通用分区切换语言并即时刷新；缺失键回退英文**

## M-D 扩展连接

- [x] T-D01 串口连接（FR-C01/C02）— **rabby-serial crate + 应用内交互式标签页 + Home 串口表单（端口/波特率/数据位/校验/停止位/流控）**；FR-C03..C06（readline/hex/换行转换/自动重连）待补
- [x] T-D02 Telnet 连接（FR-N01）— **rabby-telnet crate（RFC 854 IAC）+ 应用内交互式标签页 + Home Telnet 表单**；NAWS 等选项协商待补
- [~] T-D03 Zmodem 传输（FR-SSH12）— **zmodem.rs 检测已接入 SSH/串口/Telnet 输出流并提示+桌面通知（P2）；完整 rz/sz 传输待补**
- [~] T-D04 X11 转发、登录脚本、算法自定义、导入器（FR-SSH09/10/14/15）— **已接入**：登录脚本、本地转发与动态 SOCKS5 转发、OpenSSH `ProxyJump` 映射、多跳跳板机、SSH 设置项生效（含 keepalive / 算法偏好）、Agent 认证与 Agent 转发、快速连接；**未接入**：X11 转发（`x11.rs`）、remote 端口转发（`R`）

## M-E 平台与打磨

- [x] T-E01 托盘、原生菜单、拖放、通知（FR-PL02/03/05/08）— **tray.rs 已接入主程序（新建标签/设置/退出）；notifications.rs 已接入 Zmodem/更新通知（文件拖放待补）**
- [x] T-E02 Portable 模式、URL 协议、自动更新（FR-PL04/06/07）— **portable.rs + url_handler.rs（启动参数 URL 分发）+ updater.rs（启动检查更新并通知）**
- [ ] T-E03 NFR 优化：性能/内存/启动/可访问性

## M-F 配置同步 + Home 首页

### 数据模型与加密
- [x] T-F01 `Group` / `Profile` / `Secret` 模型 + serde — **rabby-sync/models.rs**
- [x] T-F02 Argon2id KDF + AEAD + zeroize（FR-E01..E08，除钥匙串外）— **rabby-sync/crypto.rs + vault.rs**
- [x] T-F03 系统钥匙串集成（keyring，含降级）— **rabby-sync/keychain.rs**

### 同步后端与流程
- [x] T-F04 `Backend` trait + 本地目录后端（FR-SY03）— **rabby-sync/backend.rs**
- [x] T-F05 WebDAV 后端（FR-SY01）— **rabby-sync/webdav.rs**：PUT/GET/DELETE、MKCOL 自动建目录、HEAD/`exists`、PROPFIND Multistatus XML 解析与递归 `list`、Basic / Bearer 认证
- [x] T-F06 S3 兼容后端（FR-SY02）— **rabby-sync/s3.rs**：自定义 endpoint/region/path-style 校验、`exists`（HeadObject）、list/put/get/delete；模拟 S3 测试覆盖
- [x] T-F07 对象布局 / manifest / 历史快照（FR-O01..O03）— **rabby-sync/layout.rs**
- [x] T-F08 同步流程：启用/推送/拉取/冲突/离线（FR-F01..F07）— **rabby-sync/flow.rs**：`pull` 通过 `exists` 区分空远端与网络/认证错误；`sync` 按稳定 ID 合并后回传；历史保留数可配置
- [x] T-F09 跨设备还原 + 幂等合并（FR-R01..R03）— **flow.rs `restore_into()` 直接合入本地负载 + `merge_payloads()`**

### Home 首页
- [x] T-F10 GPUI 应用壳 + Home 落地页（FR-H01）— **home.rs HomeView，作为固定首页标签页；首次启动自动导入 ~/.ssh/config**
- [x] T-F11 分组分区布局（网格/列表、未分组、空状态）（FR-H02..H05）— **按分组分区展示，「未分组」区 + 空状态引导**
- [x] T-F12 连接项渲染与一键连接（FR-A01）— **点击卡片/行新开标签页；SSH 卡片/行含「SFTP」快捷入口；含新建 SSH 连接表单、导入 SSH 配置、本地终端**
- [x] T-F13 搜索/过滤/键位导航（FR-A03/A04）— 搜索框实时过滤 + ↑↓ 选择、Enter 连接、Esc 清空
- [~] T-F14 分组管理（增删改/拖拽/排序/图标颜色）（FR-G01..G05）— 增删改/分组指派/持久化 + 连接卡片/行拖拽排序、拖入分组/未分组已实现；分组本身的拖拽排序与分组图标/颜色设置界面待补
- [x] T-F15 右键上下文菜单（FR-A02）— **home.rs ContextMenuState + 连接/打开 SFTP（仅 SSH）/编辑/克隆/移动到分组/删除动作**
- [x] T-F16 与凭据集成（FR-HC01/HC02）— **home.rs vault lookup/store；连接表单支持保存密码/私钥**
- [x] T-F17 同步状态可视化与错误提示 — **home.rs SyncStatusInfo status bar**（设置页同步结果与首页状态栏联动）
- [x] T-F18 设置页同步配置与操作 — **settings.rs「同步」分区**：WebDAV / S3 兼容 / 本地目录切换、后端与主密码输入、测试连接 / 立即同步 / 从远端还原、后端凭据存钥匙串（含降级告警）、启用/自动同步开关
- [x] T-F19 账号与 SSH 连接联动 — **profile.rs `account_id` + home.rs 连接表单账号选择器（点击/←→ 切换）+ connect 时从已解锁保险箱解析账号凭据（支持私钥口令）+ 账号/密钥随同步包加密同步与还原（新设备还原时自动创建本地加密保险箱）**

## M-G 扩展点

- [x] T-G01 版本化扩展接口（命令/快捷键/Profile Provider/设置页/主题）（FR-EXT01）— **extension.rs ExtensionHost**
- [x] T-G02 扩展发现与加载机制（FR-EXT02）— **extension_loader.rs（manifest 发现 + 兼容检查）**
- [x] T-G03 版本兼容与沙箱权限模型（FR-EXT03/04）— **SemVer + check_compatibility**
- [ ] T-G04 WASM 插件运行时（后续里程碑）

---

## M-H MCP 服务（外部 AI Agent 接入）

- [x] T-H01 命令策略引擎（`rabby-core/mcp.rs`）— **`McpSettings` + `check_command`：控制操作符/命令替换逐段校验、deny 优先、denylist/allowlist/read_only、glob 匹配、环境前缀与全路径归一化；16 个单测**
- [x] T-H02 MCP 服务端（`rabby-mcp`）— **`rmcp` 3.16 + Streamable HTTP（POST + SSE）仅监听 127.0.0.1，8 个开箱即用工具，Bearer Token 鉴权 + allowed_hosts/allowed_origins 防护；9 单测 + 9 端到端测试**
- [x] T-H03 精确命令执行 — **`exec_local` 独立进程组捕获精确 stdout/stderr/exit code（超时强杀、输出上限）；SSH 标签页经 `SshSession::exec_capture` 远程 exec 返回 `ExecOutput`**
- [x] T-H04 应用接入 — **`rabby-app/mcp_service.rs`（`UiBackend` + `McpController`，UI 请求经通道转发到 GPUI 前台任务；token 存钥匙串）；WorkspaceView MCP 方法与 `TerminalCore::text_lines`**
- [x] T-H05 设置界面与菜单 — **设置页独立「MCP」分区（启用/端口/令牌/策略/黑白名单/权限开关/状态/客户端示例）；Home 顶部栏「MCP」菜单一键开关并跳转 MCP 设置；`settings.yaml` 的 `mcp` 字段全部可界面配置；中英文 i18n**
- [x] T-H06 文档 — **`docs/adr/003-mcp-server.md`**

---

## 验证与提交约定

- 每完成一个可独立验证的任务：`cargo build` + `cargo test` 通过后再提交。
- 建议的提交粒度：每个里程碑内按主题小步提交（例如「feat(sync): Argon2id+AEAD」）。
- 提交信息遵循 Conventional Commits：`feat(scope): ...` / `fix(scope): ...` / `docs: ...`。
