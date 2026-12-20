# ADR-002: SFTP 双栏文件管理

## Status
Accepted

## Context

Tabby-Rust 需要提供 SFTP 文件浏览与上传下载功能（FR-SSH11），同时保持 UI 线程不阻塞，
并为已打开的 SSH 标签页提供可扩展的标签操作菜单。

## Decision

1. **独立标签页 + 本地/远程双栏布局**
   - SFTP 打开后作为独立标签页，与终端标签页并存。
   - 左侧为本地计算机面板，右侧为 SSH 远程面板，顶部提供 `上传 →` / `← 下载`，符合常见 SFTP 客户端操作习惯。
   - 当前激活面板通过蓝色边框区分，`Tab` 在左右面板间切换。

2. **每个 SFTP 标签页一个后台线程**
   - 后台线程使用独立 `current_thread` tokio runtime 完成 SSH 连接、SFTP 子系统通道与传输。
   - UI 与后台通过 `SftpCommand` / `SftpResponse` 无界通道通信，命令串行执行。
   - 关闭标签页发送 `Shutdown`，确保 SFTP 会话与 SSH 连接被清理。

3. **本地目录在后台线程池读取**
   - 本地列表通过 GPUI `background_spawn` 执行 `std::fs::read_dir`，避免阻塞 UI。
   - 结果按请求路径做陈旧结果校验。

4. **远程管理操作集中在右栏**
   - 新建文件夹、重命名、删除通过对话框完成，删除需要二次确认。
   - 写操作完成后按 `SftpRefresh` 精确刷新本地或远程对应面板。

5. **SSH 标签页的可扩展下拉菜单**
   - SSH 终端标签页在 `TabEntry.ssh_profile` 保存解析后的 Profile。
   - 标签栏为 SSH 标签页渲染 `⋯` 按钮，菜单项集中在 `WorkspaceView::render_tab_menu`，首个菜单项为 `SFTP`，后续功能可按同样方式追加。

## Consequences

- 本地与远程文件操作路径直观，上传下载为双向直接操作，不需要路径输入弹窗。
- UI 线程保持非阻塞；每个 SFTP 标签页拥有独立连接与运行时。
- 每个标签页内部操作串行，大文件传输期间其他 SFTP 操作需要排队（后续可通过多任务或分块并发优化）。
- 当前未实现传输进度/取消、拖拽传输、本地写操作与连接复用，已在 `docs/sftp.md` 中记录为限制。
