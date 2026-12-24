# SFTP 双栏文件管理

> 对应功能：FR-SSH11（SFTP 文件浏览 / 上传下载）
> 相关代码：`crates/rabby-ssh/src/sftp.rs`、`crates/rabby-app/src/sftp_session.rs`、`crates/rabby-app/src/sftp_view.rs`、`crates/rabby-app/src/workspace.rs`
> 设计决策：`docs/adr/002-sftp-dual-pane.md`

## 1. 功能概览

Rabby Terminal 的 SFTP 采用**本地 / 远程双栏**布局，打开后作为独立标签页展示，不占用终端标签：

- **左栏**：本地计算机文件系统（默认用户主目录）。
- **右栏**：SSH 远程主机文件系统，通过 SFTP 子系统通道读取。
- **导航**：可编辑路径栏（`Cmd/Ctrl+L`）、面包屑路径、后退 / 前进历史、上级 / 主目录、快速位置与收藏夹菜单。
- **列表**：名称 / 大小 / 修改时间 / 权限四列，可点击表头排序；隐藏文件显隐切换；按名称实时过滤；大目录使用 `uniform_list` 虚拟滚动。
- **多选与批量**：单击单选、`Cmd/Ctrl` 单击多选、`Shift` 单击范围选择、`Cmd/Ctrl+A` 全选；批量上传 / 下载 / 删除。
- **右键菜单**：上传、下载、用系统应用打开、预览 / 编辑、重命名、删除、修改权限、复制路径、在终端中打开、在文件管理器中显示、新建文件夹、刷新等。
- **传输队列**：底部可折叠队列面板，支持多任务并发（最多 3 个同时进行）、整体 + 当前文件进度、速度、ETA、暂停 / 继续 / 取消 / 重试 / 移除、传输选项（保留修改时间、限速）。
- **冲突处理**：目标已存在时弹出自定义冲突面板，可选覆盖 / 跳过 / 保留两者 / 取消传输，并支持「应用到本次传输的所有冲突」。
- **预览与远程编辑**：双击远程文本文件或右键「预览 / 编辑」可查看前 2 MB 文本并在弹窗中编辑保存回远端；「下载并打开」会下载到临时目录并调用系统默认应用。
- **权限与链接**：远程 / 本地文件可修改八进制权限位；符号链接显示为 `名称 -> 目标`。
- **联动**：本地 / 远程「在终端中打开」（本地新开已 `cd` 的终端标签页，远程新开 SSH 标签并自动 `cd`）；「在文件管理器中显示」。
- **连接状态**：顶部显示连接状态圆点（连接中 / 已连接 / 已断开）与「重新连接」按钮；断开后仍可手动重连。
- **持久化**：本地 / 远程收藏夹与每个主机的上次远程路径保存到数据目录 `sftp-state.json`。

## 2. 入口

| 入口 | 位置 | 说明 |
|---|---|---|
| 首页卡片 / 列表行 | SSH 连接项上的 `SFTP` 按钮 | 点击后为该连接新开 SFTP 标签页 |
| 首页右键菜单 | 「打开 SFTP」 | 仅 SSH 连接显示 |
| 已打开的 SSH 终端标签页 | 标签页上的 `⋯` 下拉菜单 → `SFTP` | 复用该标签页已解析的连接凭据（含保险箱账号） |

打开后的标签页标题为 `SFTP · 连接名`，不会替换已有终端会话。

## 3. 界面说明

### 3.1 面板通用结构

左右面板结构一致，自上而下依次为：

1. **标题与工具栏**：面板标题（本地 / `SSH · 连接名`）、后退、前进、上级、主目录、快速位置 / 收藏夹菜单（`FolderOpen` 下拉）、刷新、新建文件夹、重命名、删除、显示 / 隐藏隐藏文件（眼睛图标）、过滤（放大镜图标）。
2. **路径栏**：
   - 非编辑状态显示可点击的面包屑路径，末段为当前目录高亮；右侧铅笔按钮进入编辑。
   - 编辑状态显示输入框，`Enter` 跳转、右侧 ✓ 确认、✕ 取消。本地支持 `~` 与相对路径（相对当前本地目录）；远程支持 `~` 展开为远端主目录。
3. **过滤栏**（打开过滤时显示）：输入即按名称大小写不敏感过滤当前目录；右侧 ✕ 清除并关闭过滤。
4. **列表表头**：名称 / 大小 / 修改时间 / 权限，可点击任意列排序，当前排序列显示 `▲` / `▼`。目录始终排在文件之前。
5. **条目列表**：文件类型 SVG 图标、名称（目录为强调色，符号链接附带 `-> 目标`）、大小、修改时间（`YYYY-MM-DD HH:MM` 本地时区）、权限位（`rwxr-xr-x`）。激活面板带主题色边框。每个存在上级目录的面板在列表最顶部显示 `..` 行，双击返回上级（右键打开面板菜单）。

### 3.2 本地面板（左）

- 默认打开用户主目录；后台线程池读取 `std::fs::read_dir`，不阻塞 UI。
- 本地写操作直接调用 `std::fs`：新建文件夹、重命名、递归删除（目录使用 `remove_dir_all`）、Unix 平台修改权限。
- 双击文件用系统默认应用打开（macOS `open` / Linux `xdg-open` / Windows `explorer`）。

### 3.3 远程面板（右）

- 连接建立后调用 SFTP `realpath` 规范化路径；若存在上次访问路径则自动跳转（仅首次恢复一次）。
- 进入目录、刷新、增删改、上传完成后自动刷新当前目录；服务器支持 `statvfs@openssh.com` 时在状态栏显示远程可用 / 总空间。
- 符号链接目录可通过双击进入（列表时跟随目标判断是否为目录）。
- 列表响应携带当前目录 `SftpEntry`（含 `link_target`、`modified`、`permissions`）。

### 3.4 顶部栏与状态栏

- **顶部栏**：`SFTP` 标识、连接名、`user@host:port`、连接状态圆点与文字；断开时出现「重新连接」按钮；右侧为 `上传 →`、`← 下载`、`队列 (N)` 开关。
- **状态栏**：左侧显示最近操作结果 / 错误（错误红色）；右侧显示两侧选中项合计（数量 + 总大小）、两侧可见条目总数、远程可用空间与快捷键提示。
- 传输队列面板位于双栏下方、状态栏上方，可折叠；空队列显示「暂无传输任务」。

### 3.5 弹层

- **新建 / 重命名 / 删除确认**、**权限修改**、**文本编辑** 由窗口 `Root` 托管（`WindowExt::open_dialog` / `open_alert_dialog`），标题按本地 / 远程区分。
- **冲突处理**、**文件预览** 为响应驱动的视图内覆盖层（`occlude` 拦截下层交互），按钮式操作，支持 `Esc` 取消冲突 / 关闭预览。

## 4. 操作说明

### 4.1 键盘

| 按键 | 行为 |
|---|---|
| `Tab` | 在左 / 右面板间切换激活面板 |
| `↑` / `↓` | 在当前面板移动选中项（单播选中，自动滚动到可见区域） |
| `Enter` | 进入选中目录；本地文件用默认应用打开；远程文件预览 |
| `Backspace` | 当前面板返回上级目录 |
| `Cmd/Ctrl+↑` | 当前面板返回上级目录 |
| `F2` | 重命名选中项（仅单选） |
| `Delete` | 删除选中项（弹出确认；多选时批量删除） |
| `Cmd/Ctrl+A` | 全选当前面板可见条目 |
| `Cmd/Ctrl+R` / `F5` | 刷新当前面板 |
| `Cmd/Ctrl+L` | 编辑当前面板路径 |
| `Cmd/Ctrl+F` | 打开 / 关闭当前面板过滤框 |
| `Cmd/Ctrl+Shift+C` | 复制选中项路径到剪贴板 |
| `Esc` | 取消冲突对话框 / 关闭预览 / 关闭队列面板 / 清除过滤 |
| 字母 / 数字键（无修饰键） | 在当前面板可见条目中循环跳转到以该字符开头的下一项 |
| 对话框内 `Enter` / `Esc` | 确认 / 取消 |

> 快捷键仅在 SFTP 视图持有键盘焦点时生效；点击面板标题、路径栏、文件行或行空白区域会聚焦视图。路径 / 过滤输入框或对话框聚焦时由输入组件处理按键。

### 4.2 鼠标与多选

- **单击条目**：单选并聚焦；**`Cmd/Ctrl+单击`**：切换该条目选中状态；**`Shift+单击`**：从锚点到当前条目范围选中。
- **双击目录**：进入目录。**双击本地文件**：系统默认应用打开。**双击远程文件**：打开预览覆盖层。
- **右键条目 / 列表空白**：打开上下文菜单；右键未选中条目会先将其设为选中。
- **拖拽**：本地列表项拖到右侧远程列表 → 上传到远程当前目录；远程列表项拖到左侧本地列表 → 下载到本地当前目录；拖拽选中项时一起传输全部选中项。
- **外部拖入**：从 Finder / 文件管理器拖入文件或文件夹到远程列表 → 上传到远程当前目录（支持目录递归）；拖到本地面板会提示使用右侧面板上传。
- **表头点击**：按名称 / 大小 / 修改时间 / 权限排序，再次点击切换升降序。

### 4.3 右键菜单

- **本地面板（条目）**：上传到远程、用系统默认应用打开、重命名、删除、修改权限、复制路径、在终端中打开、在文件管理器中显示。
- **远程面板（条目）**：下载到本地、预览 / 编辑、重命名、移动到目录、创建副本、删除、修改权限、复制路径、在终端中打开（选中目录则进入该目录，否则当前目录）。
- **面板空白**：新建文件夹、刷新、显示 / 隐藏隐藏文件、编辑路径、收藏当前目录、在终端中打开、本地另含「在文件管理器中显示」；离线时仅显示「重新连接」。

### 4.4 传输

- **发起**：多选后点击顶部 `上传 →` / `← 下载`；拖拽；外部拖入；预览中「下载并打开」。
- **队列行为**：
  - 每个选中项作为一个 `TransferItem` 进入队列，最多 3 个任务同时传输，其余显示「排队中」并等待空位（等待期间可取消）。
  - 队列行显示方向图标、名称、状态（排队中 / 传输中 / 已暂停 / 已完成 / 已取消 / 失败）、进度条、已传 / 总量、文件计数（目录传输）、当前文件名、实时速度与 ETA。
  - **暂停 / 继续**：运行时暂停在下一个 64 KB 分块边界等待，继续后从当前位置续传，不丢失进度；暂停期间可取消。
  - **取消**：中断当前任务，已写入的部分文件保留，之后重试可利用部分文件续传。
  - **重试**：失败 / 已取消（以及暂停后可取消）任务可重新入队，重新分配传输 ID。
  - **清除已完成**、**全部取消**、逐条移除记录。
- **传输选项**（队列标题栏齿轮下拉，对之后新入队的任务生效）：
  - 保留修改时间（默认开启）：上传完成后通过 SFTP `setstat` 设置远端 mtime；下载完成后使用本地 `File::set_modified` 设置 mtime。
  - 限速：不限速 / 1 MB/s / 5 MB/s / 10 MB/s（按已传字节与耗时在分块间节流）。
- **冲突处理**：
  - 上传时远端目标同名文件存在，或下载时本地目标同名文件存在 → 弹出冲突面板，显示源 / 目标大小与修改时间。
  - 覆盖：继续写目标（目标小于源时从已有字节偏移续传，否则从头覆盖；同大小也会重新完整传输）；跳过：跳过该文件并计入完成进度；保留两者：自动生成 `name (1).ext` 风格的新文件名再传；取消传输：中止整个任务。
  - 「应用到本次传输的所有冲突」开关：当前选择会成为该任务后续冲突的默认决策。
  - 目录冲突不弹窗，直接合并（递归创建并逐个文件处理冲突）。
- **断点续传与完成校验**：
  - 目标文件存在且大小介于 `0` 与源大小之间 → 从已有偏移续传（upload 使用 `OpenFlags::WRITE` + seek，download 使用 `OpenOptions::write` + seek）。
  - 不再按大小静默跳过同大小文件；是否跳过由冲突对话框的「跳过」决定。
  - 每个文件传输完成后校验已传字节数是否等于源大小，不一致则失败。
  - 单文件失败自动重试最多 2 次（共 3 次尝试），仍失败则任务标记失败并显示错误。
- **文件夹传输**：
  - 上传 / 下载前先递归扫描目录，统计总文件数与总字节数，用于整体进度与文件计数。
  - 递归时跳过符号链接，避免循环与悬空链接。
  - 上传时远端逐级创建目录，下载时本地逐级创建目录（`create_dir_all`）。
  - 上传完成后自动刷新远程面板；下载完成后自动刷新本地面板。

### 4.5 目录管理

- 左右面板均支持新建文件夹、重命名（单选）、批量删除。
- 删除之前弹出二次确认（多选时提示数量，文件夹提示包含其中内容）。
- 远程删除通过 `SftpCommand::Delete` 一次发送多个目标；目录使用 `SftpClient::remove_dir_all` 递归删除（符号链接按链接本身删除，不跟随）。
- 本地目录使用 `std::fs::remove_dir_all` 递归删除；不进入系统回收站，删除不可撤销。
- **修改权限**：右键条目 →「修改权限」弹出八进制输入框（预填当前 `mode & 0o777`），校验 `0000–7777`；远程通过 `set_permissions` 调用 SFTP `setstat`（保留文件类型位），本地仅在 Unix 平台通过 `PermissionsExt` 生效，非 Unix 返回不支持提示。

### 4.6 预览与远程编辑

- 双击远程文件 / 右键「预览 / 编辑」→ 发送 `ReadFile`，最多读取 2 MB：
  - 文本文件：等宽小字只读预览，可滚动；超过 2 MB 显示截断警告；含 NUL 字节或非法 UTF-8 判定为二进制，仅提示大小，不渲染内容。
  - 二进制 / 不可读：显示提示或错误信息。
- 预览面板按钮：复制路径、下载并打开（下载到系统临时目录 `rabby-terminal-sftp/`，完成后用默认应用打开）、编辑（文本文件可用）、关闭。
- **编辑**：打开多行文本编辑器（`Textarea`，18 行），保存后发送 `WriteFile`。保存前检查远端文件大小与 mtime 是否与打开时一致，不一致则拒绝覆盖并提示重新加载；写入先创建同目录临时文件、保留原权限位，再重命名覆盖（服务端不支持覆盖重命名时回退原位覆盖）。截断文件（> 2 MB）禁止编辑。二进制文件预览显示前 8 KB 十六进制转储，常见图片格式（PNG / JPEG / GIF / WebP / BMP / ICO / TIFF，≤ 2 MB）直接内嵌预览。成功后刷新远程列表并提示「已保存 {path}」。

### 4.7 快速位置、收藏夹与持久化

- 每个面板工具栏的文件夹下拉菜单提供：
  - 快速路径：本地为主目录 / 桌面 / 文档 / 下载 / 根目录（仅列出存在的路径）；远程为主目录 / `/` / `/etc` / `/var/www` / `/tmp` / `/usr/local` / `/opt`。
  - 收藏夹：已收藏的本地 / 远程路径（按当前主机 `host_label` 区分）。
  - 「收藏当前目录」/「取消收藏当前目录」。
- 持久化文件：`<data_dir>/sftp-state.json`，字段：
  ```json
  {
    "local_bookmarks": ["/Users/me/code"],
    "remote_bookmarks": { "me@host:22": ["/var/www"] },
    "last_remote": { "me@host:22": "/var/www/app" }
  }
  ```
  每次远程列目录后记录该主机上次路径；下次打开该主机的 SFTP 标签页首次列出主目录后自动跳转到该路径。

### 4.8 终端与文件管理器联动

- **本地「在终端中打开」**：新开本地终端标签页，命令为 `cd '<path>' && exec "${SHELL:-/bin/sh}"`（Windows 为 `cd /d '<path>' && cmd`），通过 `WorkspaceView::open_local_terminal_at`。
- **远程「在远程终端中打开」**：新开该 SSH Profile 的终端标签页，并在 shell 通道就绪前向输入队列发送 `cd '<dir>'\n`（`WorkspaceView::open_ssh_terminal_at`，单引号转义 `shell_quote`）。
- **「在文件管理器中显示」**：macOS `open -R`；其他平台打开所在目录。
- 需要 SFTP 标签页由工作区创建（保存 `WeakEntity<WorkspaceView>` 与已解析的 `Profile`），若脱离工作区则不执行联动。

### 4.9 连接状态与重连

- 后台会话发送 `SftpResponse::Connection { state, message }`：`Connecting` / `Connected` / `Disconnected`。
- 顶部圆点与文字实时反映状态；断开时显示「重新连接」按钮（及离线右键菜单项）。
- 从 SSH 终端标签页的 `⋯ → SFTP` 打开时会复用该标签页的 SSH 连接（仅在共享连接不可用时回退为独立建连）；首页或右键菜单打开的 SFTP 仍使用独立连接。
- 认证失败时弹出密码重试对话框（提交 `SftpCommand::Password`）；主机密钥变更时弹出替换确认（提交 `HostKeyDecision`）；取消后进入 `Disconnected` 状态。
- 连接失败后后台线程保持存活等待 `SftpCommand::Reconnect` 或 `Shutdown`；点击重连会重新解析凭据、建立 SSH 与 SFTP 通道并列出主目录。
- 已连接时可以再次发送 `Reconnect`：取消所有进行中的传输、关闭当前 SFTP / SSH 并重新连接。

## 5. 架构与数据流

### 5.1 SFTP 客户端（`rabby-ssh`）

- `SshSession::open_sftp()`：在现有 SSH 连接上打开 session 通道，请求 `sftp` 子系统，返回 `SftpClient`。
- `SftpClient` 封装 `russh-sftp`：
  - 浏览：`canonicalize` / `list` / `metadata` / `exists` / `read_link` / `free_space`（`statvfs@openssh.com`）
  - 读写：`read_file` / `read_file_limited(path, max_bytes) -> (data, truncated, total_size)` / `write_file`
  - 传输：`upload` / `download` / `upload_with_progress` / `download_with_progress`（流式 64 KB 分块、可暂停 / 取消、限速、可选保留 mtime、完成后校验大小、按大小续传；返回 `TransferOutcome`）
  - 管理：`create_dir` / `remove_file` / `remove_dir` / `remove_dir_all`（递归，不跟随符号链接）/ `rename` / `set_permissions` / `set_mtime`
- 传输控制类型：
  - `TransferControl { cancel, paused }`：`pause` / `resume` / `cancel` / `is_paused` / `is_cancelled`；传输循环在分块间 `wait_if_paused()`，暂停时异步等待。
  - `TransferOptions { rate_limit_bps: Option<u64>, preserve_mtime: bool }`。
- `list` 返回 `SftpEntry { name, is_dir, is_symlink, size, modified, permissions, link_target }`，对符号链接读取目标元数据判断目录并记录目标路径。
- `plan_transfer(existing_size, source_size)`：仅当目标大小大于 0 且小于源大小时 `Resume(size)`，否则 `Restart`（不再静默跳过同大小文件）。
- 限速实现：`throttle` 依据已传字节与开始时间，在分块写入后 sleep 补足目标耗时。

### 5.2 后台会话（`sftp_session.rs`）

每个 SFTP 标签页对应一个独立后台线程和 `current_thread` tokio runtime：

1. 解析凭据并建立 SSH（未知主机写入 known_hosts，已变更主机密钥仍拒绝）。
2. `open_sftp()` 建立 SFTP 通道；`canonicalize(".")` 获取远程主目录。
3. 外层循环：发送 `Connection::Connecting` → 连接成功发送 `Connected` 并进入命令循环；失败发送 `Disconnected { message }` 并等待 `Reconnect` / `Shutdown`（其余命令忽略，`List` 返回空列表以免界面卡在加载中）。
4. 命令循环收到命令即处理；`Transfer` 会 `tokio::spawn` 独立任务并发执行；`List` 等浏览命令在传输期间继续响应。

命令与响应：

```rust
pub enum SftpCommand {
    List(String),
    Transfer(TransferRequest),              // id, direction, local, remote, is_dir, options
    PauseTransfer { id },
    ResumeTransfer { id },
    CancelTransfer { id },
    CancelAllTransfers,
    ResolveConflict { id, resolution },     // choice + apply_to_all
    CreateDir(String),
    Delete { targets: Vec<RemoteTarget> },  // 批量；目录递归删除
    Rename { old, new },
    Chmod { path, mode },
    ReadFile { path, request_id },
    WriteFile { path, content, request_id },
    Reconnect,
    Shutdown,
}

pub enum SftpResponse {
    Listed { path, entries, free_space },
    Connection { state, message },
    OperationDone { message, refresh },
    Error { context, message, refresh },
    TransferStarted { id, name, total_bytes, total_files },
    Progress { id, name, transferred, total_bytes, files_done, files_total },
    Conflict { id, name, source_size, dest_size, source_modified, dest_modified },
    TransferFinished { id, outcome, message, refresh },
    FileContent { request_id, path, content, size, truncated, binary, error },
    FileSaved { request_id, path, error },
}
```

- `SessionShared` 持有 `Arc<SftpClient>`、输出通道、`controls: HashMap<TransferId, Arc<TransferControl>>`、`conflicts: HashMap<TransferId, oneshot::Sender<ConflictResolution>>` 与 `Semaphore(3)`。
- `run_transfer_task`：先轮询获取并发槽位（等待期间允许取消），然后按方向执行上传 / 下载：
  - 预扫描得到 `Vec<TransferFile>`（源路径、目标路径、大小、显示名）与要创建的目录列表，发送 `TransferStarted`（总字节 / 总文件数）。
  - 每个文件依次检查冲突：存在同名目标时若没有默认决策，则创建 oneshot、注册到 `conflicts`、发送 `Conflict` 并 `await` UI 的 `ResolveConflict`；`apply_to_all` 写入任务级默认决策。
  - 进度回调合并为 `Progress`（已完成文件字节 + 当前文件字节、总字节、已完成 / 总文件数），最多每 100 ms 上报一次。
  - 单文件失败重试最多 2 次；完成后发送 `TransferFinished`（Completed / Cancelled / Failed）并携带应刷新的面板。
- 取消任务会同时从 `conflicts` 移除 sender，使阻塞在冲突确认的传输立即收到取消；`Shutdown` / 重连时调用 `cancel_all` 并清空冲突表。
- `file_saved` / `file_content` 通过 `tokio::spawn` 执行，不阻塞命令循环。

### 5.3 视图（`sftp_view.rs`）

- 本地与远程状态成对维护：路径、原始条目、可见条目（排序 + 过滤 + 隐藏文件处理后）、多选集合（`BTreeSet<String>`）、锚点、加载状态、排序状态、隐藏文件开关、过滤文本与输入实体、路径编辑状态与输入实体、后退 / 前进历史、收藏夹、`UniformListScrollHandle`；远程额外维护 `remote_home`、`remote_free_space`、`remote_connected`、`connection`。
- 输入实体（路径 / 过滤）按需在需要时（具备 `Window` 的点击或快捷键处理中）创建并经 `cx.subscribe_in` 订阅 `InputEvent::Change` / `PressEnter`；名称类对话框的 `DialogInput` 沿用原有按需创建方式。
- 列表使用 `uniform_list` + `cx.processor` 虚拟滚动，行高固定 26 px；行内组合点击、右键选中、拖拽（`DraggedFile { pane, names }`）与上下文菜单（`ContextMenuExt`）；列表容器支持内部拖放与 `ExternalPaths` 外部拖入。
- 传输队列状态：`TransferItem` 记录方向、路径、选项、状态、已传 / 总量、文件计数、当前文件、消息、平滑速度（0.6 旧值 + 0.4 新样本）、上次采样时间；`TransferStarted` / `Progress` / `TransferFinished` 更新对应行；暂停 / 继续 / 取消 / 重试通过命令通道下发，重试会分配新 `TransferId` 避免旧任务清理竞争。
- 冲突队列 `Vec<ConflictState>` 按到达顺序逐个展示；`ResolveConflict` 后弹出下一项。
- 预览状态 `PreviewState` 携带 `request_id` 与路径，`FileContent` 只有当 `request_id` 和路径都匹配时才写入，避免切换文件时旧响应覆盖新预览。
- 预览编辑通过 `TextareaState` 对话框实现，保存发送 `WriteFile`。
- 工作区联动通过可选 `WeakEntity<WorkspaceView>` 与 `Profile` 调用 `open_local_terminal_at` / `open_ssh_terminal_at`。
- 收藏夹与上次远程路径读写 `<data_dir>/sftp-state.json`（`SftpPersistedState`，`serde_json`）。

### 5.4 工作区集成（`workspace.rs`）

- `TabContent` 支持 `Terminal(Entity<TerminalView>)` 与 `Sftp(Entity<SftpView>)` 两种内容。
- `TabSession::Sftp` 持有命令发送端，关闭标签页时发送 `Shutdown`。
- `build_sftp_tab` 构造 `SftpView` 时传入已解析的 `Profile` 与 `cx.entity().downgrade()` 作为工作区引用。
- 新增 `WorkspaceView::open_local_terminal_at(path)` 与 `open_ssh_terminal_at(profile, dir)` 及辅助 `shell_quote`。
- SSH 终端标签页在 `TabEntry.ssh_profile` 保存已解析的 Profile，供 `⋯` 菜单直接打开 SFTP。
- 标签栏（水平 `TabBar` / 竖向 `Sidebar`）为 SSH 标签页渲染 `⋯` 按钮，通过 gpui-kit `dropdown_menu` 提供 `SFTP` 菜单项。

## 6. 已知限制与后续可扩展点

- **续传不校验内容**：仅按文件大小续传，无哈希校验；同大小文件不再静默跳过，覆盖会完整重传。完成后仅校验传输字节数等于源大小。
- **文件夹传输**：递归跳过符号链接；文件可选保留 mtime；递归传输保留文件与目录权限位（Unix 本地侧生效），并在开启保留修改时间时按「子目录优先」恢复目录 mtime（根目录同样处理）；上传重试依赖目标部分文件续传。
- **连接**：从 SSH 终端标签页菜单打开时会共享该连接；首页等入口打开的 SFTP 仍独立建连；共享连接失效时会回退为独立连接。断线后需手动点击「重新连接」，无后台自动重连（认证失败 / 主机密钥变更已有弹窗交互）。
- **预览 / 编辑**：仅支持 ≤ 2 MB 文本预览（截断文件不可编辑），二进制文件支持前 8 KB 十六进制预览，图片不渲染内嵌图像；保存已改为临时文件 + 重命名（失败回退原位覆盖）并检测远端大小 / mtime 变化，但仍无合并编辑或历史版本。
- **拖拽**：支持从 OS 拖入远程面板上传、拖入本地面板复制到当前目录（递归复制，跳过符号链接并阻止把目录复制进自身）；支持双栏内部拖拽；不支持把远程文件拖出到 Finder / 桌面（可直接「下载到本地」或「下载并打开」）。
- **终端联动**：远程终端在新 SSH 标签页中排队发送 `cd` 命令；未复用已打开的 SSH 终端标签页。
- **权限**：远程权限可修改八进制位；本地仅 Unix 生效；不显示 / 修改 owner / group。
- **未提供**：压缩与解压、回收站、递归目录搜索与大目录递归大小统计、文件哈希 / 校验和、文件系统监听自动刷新、可拖动调整列宽、网格 / 缩略图视图、远程拖出到 OS；移动通过 SFTP rename 跨目录实现，复制通过 SFTP 流式读写（非服务端扩展）。
- **大目录**：列表渲染已虚拟化；排序 / 过滤在视图状态中维护可见条目快照。
- **焦点**：打开或切换到 SFTP 标签页时会自动聚焦文件视图；失去焦点后需重新点击面板或条目。

## 7. 测试覆盖

- `rabby-ssh::sftp::tests`：条目与元数据结构、`plan_transfer` 续传 / 重启判定（含同大小重启）、`TransferControl` 暂停 / 继续 / 取消状态机。
- `rabby-app::sftp_view::tests`：远程路径拼接与上级路径、文件名校验、大小格式化、权限格式化、排序 / 过滤 / 隐藏文件、本地目录排序辅助。
- 全量验证命令：`cargo test --workspace`。
