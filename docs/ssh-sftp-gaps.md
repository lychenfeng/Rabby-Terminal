# SSH / SFTP 功能差距分析

> 对照常规 SSH / SFTP 客户端（Tabby、Termius、Xshell、FinalShell、MobaXterm、FileZilla、WinSCP 等）整理。
> 基准：`main` 分支现有实现（2026-12）。状态说明：`[x]` 已实现并接入界面 / `[~]` 库内已有但未接入或仅部分实现 / `[ ]` 未实现。

## 1. 结论概览

- **SSH 基础链路已可用**：russh 连接、密码 / 公钥 / keyboard-interactive 认证、`~/.ssh/known_hosts` 校验与 accept-new、单跳跳板机（direct-tcpip）、sudo 密码粘贴、多标签复用同一连接（克隆标签）。
- **主要差距**：多个 SSH 高级模块（端口转发、X11、登录脚本、算法偏好）只存在于 `rabby-ssh` 库内，没有接入 Profile、界面和会话流程；SSH 设置页多数选项只是展示；SSH Agent、自动重连、Zmodem 实际传输未实现。
- **SFTP 功能较完整但连接层有缺口**：双栏、队列、冲突处理、预览编辑、书签等已实现；但连接独立于终端、不支持跳板机、认证失败无重试弹窗、只按大小续传、无服务端复制 / 移动 / 压缩解压 / 哈希校验。

## 2. SSH 侧明细

| 能力 | 状态 | 说明 |
|---|---|---|
| SSH2 连接（host/port/user） | [x] | `rabby-ssh/src/client.rs`、`rabby-app/src/session.rs` |
| 密码 / 公钥 / keyboard-interactive 认证 | [x] | 公钥认证带口令；无密钥口令时自动探测 `~/.ssh/id_*` |
| SSH Agent 认证 / Agent 转发（FR-SSH07） | [x] | Agent 认证（Unix `SSH_AUTH_SOCK`、Windows OpenSSH 管道 / Pageant）与 Agent 转发（设置页开关，shell 通道请求并将服务端 agent 通道桥接到本地 agent）均已支持 |
| known_hosts 校验 | [x] | 固定使用 `~/.ssh/known_hosts`；accept-new 记录新主机；密钥变化弹窗替换 |
| known_hosts 路径设置 | [x] | 已用于连接校验、accept-new 记录与主机密钥替换 |
| 连接默认端口 / 默认用户设置 | [x] | profile 未填写时应用设置页的默认端口 / 默认用户 |
| 默认私钥路径设置 | [x] | profile 未指定私钥且无密码时优先尝试设置中的默认私钥路径（文件存在时） |
| SSH 压缩设置 | [x] | 开启后连接协商 zlib compression（直连、跳板机、SFTP 均生效） |
| 跳板机 / Jump Host（FR-SSH06） | [~] | 支持 `[user@]host[:port][,...]` 多跳链（直连、SFTP 均支持），导入 OpenSSH 配置会解析 `ProxyJump` 及 Host 别名；仍不支持为每跳单独配置凭据 |
| 端口转发（FR-SSH08） | [x] | Profile 表单支持本地转发（`本地端口:目标主机:目标端口`）、动态 SOCKS5（`D 本地端口`）与远程转发（`R 远端端口:本机主机:本机端口`），连接建立后自动启动 |
| X11 转发（FR-SSH09） | [~] | `x11.rs` 未接入；实现仅另开 session channel 发送 `x11-req`，缺 xauth cookie 与 x11 通道处理 |
| 登录脚本（FR-SSH10） | [x] | Profile 表单支持多行登录脚本，shell 打开后逐条发送（每条间隔 300ms，期间正常转发终端输出） |
| 算法自定义（FR-SSH15） | [x] | 设置页支持 KEX / cipher / MAC / host key 逗号分隔偏好，已应用于直连、跳板机与 SFTP（含 host key 算法映射） |
| 快速连接 `user@host:port`（FR-SSH13） | [x] | 首页「快速连接」按钮，支持 `user@host:port` 与 `ssh://user@host:port`，以临时 Profile 连接且不保存 |
| OpenSSH config 导入（FR-SSH14） | [~] | 支持 HostName/Port/User/IdentityFile，并映射 `ProxyJump`（含别名解析与链式跳板机）；不支持 WinSCP / Pageant 导入 |
| 会话保活（FR-SSH16） | [~] | 设置页可配置保活间隔与空闲超时（0 关闭）；断线后仍无自动重连 |
| Zmodem（FR-SSH12） | [~] | 仅检测提示 + 桌面通知，无 rz/sz 实际传输 |
| 主机密钥管理界面 | [ ] | 无已知主机列表 / 删除 / 编辑记录入口 |
| SFTP 通过跳板机连接 | [x] | SFTP 连接复用 SSH 建连逻辑，支持跳板机、设置项与 Agent 认证 |
| SFTP 认证失败重试 | [x] | 密码被拒弹出重试对话框；主机密钥变更弹出替换确认；取消后停留断线态可手动重连 |

## 3. SFTP 侧明细

| 能力 | 状态 | 说明 |
|---|---|---|
| 双栏文件浏览 / 上传下载 | [x] | 本地 + 远程双栏、虚拟滚动、排序/过滤/隐藏文件/多选 |
| 传输队列 / 冲突处理 / 续传 | [x] | 最多 3 并发、进度/速度/ETA、暂停/继续/取消/重试、覆盖/跳过/保留两者、限速、保留 mtime |
| 续传内容校验 | [ ] | 仅按文件大小判断，无哈希/校验和 |
| 目录传输元数据 | [~] | 跳过符号链接；文件与目录权限均保留，开启选项时保留文件与目录 mtime（目录按子目录优先）；仍跳过符号链接 |
| 服务端操作 | [~] | 支持重命名、移动到指定目录（rename）与创建远程副本（SFTP 流式复制文件/目录，保留权限与 mtime）；无压缩解压 / 回收站 |
| 拖放 | [~] | 支持 OS 拖入远程上传、拖入本地面板复制、双栏互拖；不支持远程文件拖出到 Finder / 资源管理器 |
| 终端与 SFTP 连接共享 | [x] | 从 SSH 终端标签页菜单打开 SFTP 时复用其连接；首页 / 独立打开的 SFTP 仍单独建连，共享连接失效时回退到独立连接 |
| 断线重连 | [~] | 仅手动「重新连接」，无自动重连 / 后台保活 |
| 预览 / 编辑 | [~] | 文本 ≤ 2 MB（截断文件禁止编辑）；二进制文件支持十六进制预览（前 8 KB）；PNG/JPG/GIF/WebP/BMP/ICO/TIFF 图片 ≤ 2 MB 直接预览；保存改为同目录临时文件写入后重命名（服务端不支持覆盖重命名时回退原位覆盖），并检测编辑期间远端大小 / mtime 变化 |
| 权限与元数据 | [~] | 支持八进制权限修改；不显示/修改 owner/group，不支持递归 chmod、创建或编辑符号链接 |
| 文件浏览辅助 | [~] | 无本地/远程文件系统监听自动刷新、列宽拖动、网格/缩略图、递归搜索、大小/日期高级过滤 |
| 传输计划 | [ ] | 无计划任务、目录镜像同步、按规则过滤、全局带宽限制 |
| 焦点 | [x] | 打开或切换到 SFTP 标签页时自动聚焦文件视图 |

## 4. 实施优先级

1. **接通已有模块（成本低、收益直接）**：SSH 设置项实际生效、OpenSSH `ProxyJump` 映射、SFTP 跳板机、登录脚本、本地端口转发。
2. **连接体验**：SFTP 与终端共享 SSH 连接、SFTP 密码重试弹窗、主机密钥替换确认、自动重连、SFTP 自动聚焦。
3. **SSH 常用高级能力**：ssh-agent 认证与转发、可配置 keepalive、快速连接输入框、算法自定义界面、X11 转发、Zmodem 实际传输。
4. **SFTP 进阶**：哈希校验续传、服务端复制/移动、压缩解压、远程拖出、owner/group、公开目录元数据、自动刷新。

## 5. 后续实现记录

> 每完成一项在此追加记录，并同步更新 `TASKS.md` / `PROGRESS.md`。

### 2026-12 已实现（`feat/ssh-gaps` 分支）

- `docs: add SSH/SFTP feature gap analysis`
- `feat(ssh): apply SSH settings to connections (ports, user, known_hosts, key, compression)`
- `fix(sftp): support jump hosts and SSH connection options`
- `feat(ssh): import ProxyJump and support multi-hop jump chains`
- `feat(ssh): run profile login script after the shell opens`
- `feat(ssh): support local port forwarding configured per profile`
- `feat(ssh): authenticate with local SSH agent identities`
- `feat(sftp): focus the file view when opening or switching to an SFTP tab`
- `feat(sftp): reuse the SSH tab connection when opening SFTP`
- `feat(sftp): preserve directory permissions and timestamps on recursive transfers`
- `feat(sftp): prompt for SSH password retry and changed host keys`
- `feat(sftp): atomic remote edit with concurrent modification check`
- `feat(ssh): configurable keepalive interval and inactivity timeout`
- `feat(ssh): configurable algorithm preferences`
- `feat(ssh): add quick connect dialog for user@host:port`
- `feat(sftp): show hex preview for binary remote files`
- `feat(sftp): copy externally dropped paths into the local pane`
- `feat(ssh): support SSH agent forwarding setting`
- `feat(sftp): preserve file permissions on upload and download`
- `feat(ssh): support dynamic SOCKS5 port forwarding (D port)`
- `feat(sftp): preview remote image files`
- `feat(ssh): support remote port forwarding (R)`
- `feat(sftp): move remote files to another directory`
- `feat(sftp): duplicate remote files and directories`
- `fix(ssh): box pending session in auth failure to reduce error size`
- `fix(sftp): remove needless borrow in copy error path`

仍待实现：X11 转发、Zmodem 实际传输、SSH 自动重连、SFTP 哈希校验续传、压缩解压、远程拖出到 Finder、owner/group 编辑、目录变更监听自动刷新等。
