# SFTP 双栏文件管理

> 对应功能：FR-SSH11（SFTP 文件浏览 / 上传下载）
> 相关代码：`crates/tabby-ssh/src/sftp.rs`、`crates/tabby-app/src/sftp_session.rs`、`crates/tabby-app/src/sftp_view.rs`、`crates/tabby-app/src/workspace.rs`
> 设计决策：`docs/adr/002-sftp-dual-pane.md`

## 1. 功能概览

Rabby Terminal 的 SFTP 采用**本地 / 远程双栏**布局，打开后作为独立标签页展示，不占用终端标签：

- **左栏**：本地计算机文件系统（默认用户主目录），支持新建文件夹、重命名、删除。
- **右栏**：SSH 远程主机文件系统，通过 SFTP 子系统通道读取，支持新建文件夹、重命名、删除。
- **顶部**：当前连接信息、`上传 →` / `← 下载` 传输按钮与 `取消` 按钮。
- **底部**：传输进度、操作状态、错误信息与快捷键提示。

## 2. 入口

| 入口 | 位置 | 说明 |
|---|---|---|
| 首页卡片 / 列表行 | SSH 连接项上的 `SFTP` 按钮 | 点击后为该连接新开 SFTP 标签页 |
| 首页右键菜单 | 「打开 SFTP」 | 仅 SSH 连接显示 |
| 已打开的 SSH 终端标签页 | 标签页上的 `⋯` 下拉菜单 → `SFTP` | 复用该标签页已解析的连接凭据（含保险箱账号） |

打开后的标签页标题为 `SFTP · 连接名`，不会替换已有终端会话。

`⋯` 下拉菜单为可扩展结构，后续功能作为新的菜单项加入 `WorkspaceView::render_tab_menu` 即可。

## 3. 界面说明

### 3.1 本地面板（左）

- 标题：`💻 本地计算机`。
- 工具栏：`🏠` 返回用户主目录、`↑ 上级`、`+ 文件夹` 新建目录、`✎` 重命名、`🗑` 删除、`⟳` 刷新。
- 路径栏：显示当前本地绝对路径。
- 列表列：图标 / 名称 / 大小 / 权限（Unix 权限位，非 Unix 平台显示 `-`）。
- 目录优先、名称大小写不敏感排序；包含隐藏文件。
- 符号链接会跟随目标判断是否为目录。
- 本地写操作直接通过 `std::fs` 同步执行（新建、重命名、删除）；删除仅支持空目录。

### 3.2 远程面板（右）

- 标题：`🌐 SSH · 连接名`。
- 工具栏：`🏠` 远程主目录、`↑ 上级`、`⟳` 刷新、`＋ 目录` 新建文件夹、`✎` 重命名、`🗑` 删除。
- 路径栏：显示远程绝对路径。
- 列表列：图标 / 名称 / 大小 / 权限。
- 目录优先、名称大小写不敏感排序。
- 进入目录时会调用 SFTP `realpath` 规范化路径；符号链接目录可通过双击进入。

### 3.3 状态栏与焦点

- 底部使用 `StatusBar` 显示传输进度 / 最近一次操作状态；错误信息以红色显示。
- 传输进行中顶部 `取消` 按钮可用，点击后发送 `SftpCommand::CancelTransfer`。
- 当前激活的面板带蓝色边框。
- 点击任意面板标题、路径栏或文件行即可激活并聚焦该面板。
- 所有弹窗（新建文件夹、重命名、删除确认）由窗口 `Root` 托管（`WindowExt::open_dialog` / `open_alert_dialog`），界面文案随语言设置本地化。

## 4. 操作说明

### 4.1 键盘

| 按键 | 行为 |
|---|---|
| `Tab` | 在左 / 右面板间切换激活面板 |
| `↑` / `↓` | 在当前面板移动选中项 |
| `Enter` | 进入当前选中的目录（文件不处理） |
| `Backspace` | 当前面板返回上级目录 |
| 鼠标双击目录 | 进入该目录 |
| 对话框内 `Enter` / `Esc` | 确认 / 取消 |
| 对话框内 `Backspace` | 删除输入字符 |

### 4.2 传输

- **上传**：在左栏选中文件或文件夹，点击顶部 `上传 →`，传输到右栏当前目录，同名覆盖；也可把左栏文件拖到右栏。
- **下载**：在右栏选中文件或文件夹，点击顶部 `← 下载`，传输到左栏当前目录，同名覆盖；也可把右栏文件拖到左栏。
- 文件传输使用异步流式复制（分块读写），不会一次性把整个文件读入内存。
- 传输进度实时显示在底部状态栏（`文件名 · 百分比（已传 / 总量）`），传输进行中可点击顶部 `取消` 中断。
- **断点续传与跳过已完成文件**（基于文件大小）：
  - 目标文件已存在且大小等于源文件 → 视为已完成，直接跳过；
  - 目标文件已存在且大小介于 0 与源文件大小之间 → 从已有字节偏移处续传（upload 使用 `OpenFlags::WRITE` + seek，download 使用 `OpenOptions::write` + seek）；
  - 目标不存在、大小为 0 或大于源文件 → 从头重新传输。
- 文件夹传输递归处理：
  - 上传时为远端逐级创建目录并上传普通文件；
  - 下载时为本地逐级创建目录并下载普通文件；
  - 为避免循环与悬空链接，递归传输会跳过符号链接；
  - 文件夹内每个文件同样应用上述跳过/续传规则。
- 传输完成后自动刷新目标面板（上传刷新右栏、下载刷新左栏）。

### 4.3 目录管理

- 左右面板均提供 `+ 文件夹` / `+ 目录`、`✎` 重命名、`🗑` 删除。
- 本地写操作直接调用 `std::fs`，远程写操作通过 `SftpCommand` 发送到后台 SFTP 会话。
- 删除前弹出二次确认（`AlertDialog`），确认后刷新对应面板。

## 5. 架构与数据流

### 5.1 SFTP 客户端（`tabby-ssh`）

- `SshSession::open_sftp()`：在现有 SSH 连接上打开 session 通道，请求 `sftp` 子系统（`request_subsystem(true, "sftp")`），再构造 `SftpClient`。
- `SftpClient` 封装 `russh-sftp`：
  - `canonicalize` / `list` / `metadata` / `exists`
  - `read_file` / `write_file`
  - `upload` / `download` / `upload_with_progress` / `download_with_progress`（流式、可取消、按大小续传/跳过，返回 `TransferOutcome`）
  - `create_dir` / `remove_file` / `remove_dir` / `rename`
- `list` 返回 `SftpEntry { name, is_dir, is_symlink, size, modified, permissions }`，并对符号链接额外读取目标元数据以判断是否为目录。

### 5.2 后台会话（`sftp_session.rs`）

每个 SFTP 标签页对应一个独立后台线程和 `current_thread` tokio runtime：

1. 使用 `SshLaunchConfig::from_profile` 提取 host/port/user/密码或私钥（账号凭据已由 `resolve_profile_account` 从已解锁保险箱解析）。
2. `SshSession::connect_accepting_new_hosts` 建立 SSH 连接并完成认证（未知主机写入 known_hosts，已变更主机密钥仍拒绝）。
3. `open_sftp()` 建立 SFTP 子系统通道。
4. `canonicalize(".")` 获取远程主目录并加载首个目录列表。
5. 循环接收 UI 命令，串行执行并返回响应；传输期间通过 `tokio::select!` 监听 `CancelTransfer` / `Shutdown`。

命令与响应：

```rust
enum SftpCommand {
    List(String),
    Download { remote: String, local: String, is_dir: bool },
    Upload { local: String, remote: String, is_dir: bool },
    CreateDir(String),
    Remove { path: String, is_dir: bool },
    Rename { old: String, new: String },
    CancelTransfer,
    Shutdown,
}

enum SftpResponse {
    Listed { path: String, entries: Vec<SftpEntry> },
    OperationDone { message: String, refresh: SftpRefresh },
    Error { context: String, message: String, refresh: SftpRefresh },
    Progress { name: String, transferred: u64, total: u64 },
    Status { message: String },
}
```

`SftpRefresh` 标记操作后需要刷新哪个面板（`None` / `Remote` / `Local`）。关闭标签页会发送 `Shutdown`，后台线程取消进行中的传输、关闭 SFTP 会话并断开 SSH。

### 5.3 视图（`sftp_view.rs`）

- 维护本地与远程两套状态：路径、条目、选中项、加载状态；远程额外维护 `connected` 与 `home`；另维护 `transfer_in_progress` 控制「取消」按钮。
- 本地目录列表通过 `cx.background_spawn` 在线程池中读取 `std::fs::read_dir`，不阻塞 UI 线程；结果按请求路径校验，避免旧任务覆盖新目录。
- 本地新建/重命名/删除直接在视图回调中调用 `std::fs`，完成后刷新本地列表。
- 远程列表通过通道异步返回，`handle_response` 更新视图并按需刷新目标面板；`Progress` 更新底部状态栏进度，`OperationDone`/`Error` 结束传输状态。
- 左右列表项均实现 `on_drag`，对侧列表实现 `on_drop`：拖到对侧即触发上传/下载。
- 对话框状态：新建文件夹、重命名、删除确认；输入校验不通过时保留对话框并显示错误。

### 5.4 工作区集成（`workspace.rs`）

- `TabContent` 支持 `Terminal(Entity<TerminalView>)` 与 `Sftp(Entity<SftpView>)` 两种内容。
- `TabSession::Sftp` 持有命令发送端，关闭标签页时发送 `Shutdown`。
- SSH 终端标签页在 `TabEntry.ssh_profile` 保存已解析的 Profile，供 `⋯` 菜单直接打开 SFTP。
- 标签栏（水平 `TabBar` / 竖向 `Sidebar`）为 SSH 标签页渲染 `⋯` 按钮，通过 gpui-kit `dropdown_menu` 提供 `SFTP` 菜单项；新增菜单项在 `workspace.rs` 的标签渲染处追加 `PopupMenuItem` 即可。

## 6. 已知限制与后续可扩展点

- 续传/跳过仅基于**文件大小**判断，不校验内容哈希：目标文件恰好同大小但内容不同会被跳过；目标比源大时从头覆盖。
- 单标签页内命令串行执行，大文件传输期间同标签页其他操作需排队。
- 文件夹递归传输跳过符号链接，不保证权限/时间戳保留。
- 本地删除仅支持空目录；本地/远程均不支持批量操作。
- 暂不支持文件名过滤搜索、隐藏文件显隐切换。
- 远程权限位只读展示，不支持修改；不展示 owner/group/mtime 列。
- 终端标签页与 SFTP 标签页各自建立 SSH 连接，未共享连接。
- 键盘焦点需要先点击面板；打开标签页后不会自动抢占焦点。

## 7. 测试覆盖

- `tabby-ssh::sftp::tests`：条目与元数据结构测试；`plan_transfer` 的续传 / 重启 / 跳过已完成判定测试。
- `tabby-app::sftp_view::tests`：远程路径拼接与上级路径、文件名校验、大小格式化、权限格式化、本地目录排序、列表选中移动。
- 全量验证命令：`cargo test --workspace`。
