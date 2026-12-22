# ADR-003: MCP Server 支持（外部 AI Agent 调用）

## Status
Accepted

## Context

Rabby Terminal 需要允许外部 AI Agent（Claude Code、Cursor、Zed 等）通过
**Model Context Protocol (MCP)** 调用终端能力：列出标签页、读取屏幕内容、打开连接、
执行命令。命令执行必须受可配置的**白名单 / 黑名单**约束，且默认不开放。

约束：
- UI 线程（GPUI 主线程）只能做渲染与输入分发，任何 IO/网络/子进程都不能阻塞它。
- 单一原生进程，无 Node 运行时；MCP 服务需要在应用进程内运行。
- 黑白名单只约束 **MCP 工具调用**，不影响用户在终端里手动敲的命令。
- 命令执行需要精确的 `stdout` / `stderr` / `exit code`（而不是抓屏幕文本）。
- MCP 默认关闭，可在设置界面中开启；界面需要单独的「MCP」菜单/分区，能编辑
  `settings.yaml` 中对应的 MCP 配置。
- 协议仅需 **Streamable HTTP**（HTTP POST + SSE 响应），不需要 stdio。

## Decision

### 1. 架构

```
外部 AI Agent ──HTTP(Bearer)──► rabby-mcp (后台线程 + tokio runtime)
                                  │  rmcp::ServerHandler (tools/list, tools/call)
                                  │  1. 工具级开关校验
                                  │  2. CommandPolicy::check(command) 白/黑名单
                                  ▼
                        McpBackend trait (UiBridge)
                                  │  tokio mpsc + oneshot
                       GPUI 前台任务 cx.spawn 循环
                                  ▼
              WorkspaceView / HomeView / SettingsView / 本地 exec
```

- 新增 `crates/rabby-mcp/`：官方 `rmcp` crate（Apache-2.0）实现 `ServerHandler`，
  `StreamableHttpService` 提供 `/mcp`（Streamable HTTP：POST + SSE），仅绑定
  `127.0.0.1`。
- `rabby-mcp` 通过 `McpBackend` trait 与宿主交互，不依赖 GPUI，可独立单测。
- 宿主 `rabby-app` 实现 `McpBackend`（`mcp_service.rs`）：通过 tokio `mpsc` + `oneshot`
  把读取标签页/屏幕、打开连接等请求转发到 GPUI 前台任务执行。
- 命令执行（`run_command`）不经过 UI：默认在**本地独立子进程**执行（`sh -c` / `cmd /C`），
  捕获精确 `stdout`、`stderr` 与 `exit code`，带超时与输出上限；可选 `tab_id` 指向
  SSH/本地终端标签页时，为前端标签页新建一个 SSH exec 通道（复用 profile 凭据）或本地
  子进程，同样返回精确 stdout/stderr/exit code。
- 设置中新增独立的「MCP」Section；Home 顶部栏提供 MCP 菜单用于快速开启/关闭并跳转
  到 MCP 设置页。

### 2. 工具设计（开箱即用，默认 denylist）

| 工具 | 参数 | 说明 |
|---|---|---|
| `list_tabs` | — | 列出标签页（id、标题、类型、是否活动、尺寸） |
| `get_screen` | `tab_id?`, `max_lines?` | 返回可见屏幕文本（可含回滚行） |
| `run_command` | `command`, `tab_id?`, `timeout_ms?` | 精确 stdout/stderr/exit_code；过黑白名单 |
| `list_profiles` | — | 返回连接 profile 列表（不含密码/私钥） |
| `open_profile` | `profile_id` 或 `name` | 打开连接（受 `allow_session_control` 控制） |
| `new_local_tab` | `title?` | 打开本地终端（受 `allow_session_control` 控制） |
| `select_tab` / `close_tab` | `tab_id` | 切换/关闭标签页（受 `allow_session_control` 控制） |

- 所有工具默认可用；`allow_commands=true`、`allow_session_control=true` 默认开启，
  策略 `denylist` 默认开启，默认黑名单为 `DEFAULT_MCP_DENY`（`rm -rf *`、`sudo`、`su`、
  `shutdown`、`reboot`、`dd`、`mkfs*`、`chmod -R 777 *`、`format *` 等）。白名单在
  `allowlist` 模式下才作为默认拒绝列表使用（白名单为空时全部拒绝）。
- `deny` 始终优先于 `allow`。
- 命令按 shell 控制操作符（`;`、`&&`、`||`、`|`、`&`、换行、子 shell）切分，**每段独立
  校验**；支持 glob 匹配程序名与整段命令；环境变量前缀（`FOO=bar cmd`）被剥离后校验
  程序名；无法静态解析的结构在 allowlist 模式下拒绝。

### 3. 传输与安全

- 使用 `rmcp` 3.x 的 `transport-streamable-http-server`（`StreamableHttpService` +
  `LocalSessionManager`），`axum` 路由 `/mcp`。
- 默认只监听 `127.0.0.1:<port>`（默认 `7642`，可配置）。
- Bearer Token 鉴权：开启 MCP 时根据 keychain 中保存的 token（没有则自动生成 64 位
  十六进制随机串）校验 `Authorization: Bearer <token>`，失败返回 401；token 不入
  `settings.yaml` 明文。
- `StreamableHttpServerConfig` 设置 `allowed_hosts` 为 `127.0.0.1:<port>`、`localhost:<port>`，
  启用 Origin 校验（拒绝浏览器跨站 Origin），防 DNS rebinding。
- 默认关闭：`settings.yaml` 中 `mcp.enabled: false`，用户在设置页开启后启动服务；
  修改配置后自动重启服务。

### 4. 配置（`settings.yaml`）

```yaml
mcp:
  enabled: false
  port: 7642
  transport: streamable-http   # 仅支持 streamable-http（POST + SSE）
  policy: denylist             # denylist | allowlist | read_only
  allow_commands: true
  allow_session_control: true
  allow: []                    # 白名单（allowlist 模式生效）
  deny:                        # 默认值见 DEFAULT_MCP_DENY
    - "rm -rf *"
    - sudo
    - shutdown
```

`McpSettings` 定义在 `rabby-core`（纯逻辑，可单测），`AppSettings` 通过
`#[serde(default)] pub mcp: McpSettings` 接入（旧配置自动补默认）。

### 5. 设置界面

- `SettingsSection::Mcp`：启用开关、传输（仅 Streamable HTTP）、端口、地址、Bearer Token
  （显示/复制/重新生成，存系统钥匙串）、策略模式下拉、`run_command` 与会话控制开关、
  白名单/黑名单多行编辑（`Textarea`）、运行状态与客户端连接示例。更改设置后服务自动启停/重启，
  策略变更实时生效。
- Home 顶部栏新增「MCP」按钮/菜单：显示当前开关状态，可一键开启/关闭并跳转到 MCP 设置。

## Consequences

- 外部 Agent 可经 `http://127.0.0.1:7642/mcp` + `Authorization: Bearer <token>` 接入；
  Claude Code 可用 `claude mcp add --transport http rabby http://127.0.0.1:7642/mcp --header "Authorization: Bearer <token>"`。
- 黑白名单只作用于 MCP 的 `run_command`，不影响终端内人工输入。
- `run_command` 每次调用创建独立子进程（不依赖终端屏幕文本），因此能给出精确
  stdout/stderr/exit code；对于 SSH 场景通过新建 exec 通道（`SshSession::exec_capture`）实现。
  每条命令在独立进程组中运行，超时后整组 `SIGKILL`，单流输出上限 1 MiB。
- 白名单/黑名单只作用于 MCP 的 `run_command` 工具；终端内人工输入不受影响。
- 不实现 stdio 传输（用户明确仅需 SSE/HTTP Stream）。
