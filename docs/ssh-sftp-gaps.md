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
| SSH Agent 认证 / Agent 转发（FR-SSH07） | [ ] | 未读取 `SSH_AUTH_SOCK`，无 Pageant / Windows OpenSSH Agent，无 `agent-forward` 通道请求 |
| known_hosts 校验 | [x] | 固定使用 `~/.ssh/known_hosts`；accept-new 记录新主机；密钥变化弹窗替换 |
| known_hosts 路径设置 | [ ] | 设置页显示 `known_hosts_path`，实际连接未使用 |
| 连接默认端口 / 默认用户设置 | [ ] | 设置页展示，连接实际使用 profile 值 / 22 / 当前系统用户 |
| 默认私钥路径设置 | [ ] | 设置页展示，连接只按 profile 或自动探测 |
| SSH 压缩设置 | [ ] | 设置页开关存在，未传入 russh `Preferred.compression` |
| 跳板机 / Jump Host（FR-SSH06） | [~] | 单跳 `[user@]host[:port]` 已接入终端会话；每跳复用目标凭据，不支持多跳链 / 单独凭据；导入 OpenSSH 配置时未映射 `ProxyJump` |
| 端口转发（FR-SSH08） | [~] | `forward.rs` 仅实现本地转发监听；remote / dynamic 只有配置构造函数；未接入 Profile / UI / 会话 |
| X11 转发（FR-SSH09） | [~] | `x11.rs` 未接入；实现仅另开 session channel 发送 `x11-req`，缺 xauth cookie 与 x11 通道处理 |
| 登录脚本（FR-SSH10） | [~] | `login_script.rs` 有执行器；Profile 字段、表单配置、连接后执行均未接入 |
| 算法自定义（FR-SSH15） | [~] | `algorithms.rs::to_preferred()` 未被连接代码使用 |
| 快速连接 `user@host:port`（FR-SSH13） | [~] | `parse_ssh_url` 未被界面使用；首页搜索仅过滤已保存连接 |
| OpenSSH config 导入（FR-SSH14） | [~] | 支持 HostName/Port/User/IdentityFile；`ProxyJump` 已解析未映射；不支持 WinSCP / Pageant 导入 |
| 会话保活（FR-SSH16） | [~] | keepalive 固定 30s / inactivity 300s，不可配置；断线后无自动重连 |
| Zmodem（FR-SSH12） | [~] | 仅检测提示 + 桌面通知，无 rz/sz 实际传输 |
| 主机密钥管理界面 | [ ] | 无已知主机列表 / 删除 / 编辑记录入口 |
| SFTP 通过跳板机连接 | [ ] | `sftp_session.rs::connect_session` 忽略 `jump_host`，直接连接目标主机 |
| SFTP 认证失败重试 | [ ] | 失败直接显示错误并断开，无密码输入弹窗 |

## 3. SFTP 侧明细

| 能力 | 状态 | 说明 |
|---|---|---|
| 双栏文件浏览 / 上传下载 | [x] | 本地 + 远程双栏、虚拟滚动、排序/过滤/隐藏文件/多选 |
| 传输队列 / 冲突处理 / 续传 | [x] | 最多 3 并发、进度/速度/ETA、暂停/继续/取消/重试、覆盖/跳过/保留两者、限速、保留 mtime |
| 续传内容校验 | [ ] | 仅按文件大小判断，无哈希/校验和 |
| 目录传输元数据 | [~] | 跳过符号链接；不保留目录权限 / 时间戳 |
| 服务端操作 | [~] | 仅支持重命名；无服务端复制 / 移动 / 压缩解压 / 回收站 |
| 拖放 | [~] | 支持 OS 拖入远程与双栏互拖；不支持远程文件拖出到 Finder / 资源管理器；外部拖到本地面板不复制 |
| 终端与 SFTP 连接共享 | [ ] | 每个 SFTP 标签页独立建连，与 SSH 终端标签页不共享连接 |
| 断线重连 | [~] | 仅手动「重新连接」，无自动重连 / 后台保活 |
| 预览 / 编辑 | [~] | 文本 ≤ 2 MB；整文件覆盖写、非原子、无并发修改检测；无图片 / 十六进制预览 |
| 权限与元数据 | [~] | 支持八进制权限修改；不显示/修改 owner/group，不支持递归 chmod、创建或编辑符号链接 |
| 文件浏览辅助 | [~] | 无本地/远程文件系统监听自动刷新、列宽拖动、网格/缩略图、递归搜索、大小/日期高级过滤 |
| 传输计划 | [ ] | 无计划任务、目录镜像同步、按规则过滤、全局带宽限制 |
| 焦点 | [~] | 打开 SFTP 标签页后不自动抢占键盘焦点 |

## 4. 实施优先级

1. **接通已有模块（成本低、收益直接）**：SSH 设置项实际生效、OpenSSH `ProxyJump` 映射、SFTP 跳板机、登录脚本、本地端口转发。
2. **连接体验**：SFTP 与终端共享 SSH 连接、SFTP 密码重试弹窗、主机密钥替换确认、自动重连、SFTP 自动聚焦。
3. **SSH 常用高级能力**：ssh-agent 认证与转发、可配置 keepalive、快速连接输入框、算法自定义界面、X11 转发、Zmodem 实际传输。
4. **SFTP 进阶**：哈希校验续传、服务端复制/移动、压缩解压、远程拖出、owner/group、公开目录元数据、自动刷新。

## 5. 后续实现记录

> 每完成一项在此追加记录，并同步更新 `TASKS.md` / `PROGRESS.md`。

- （待更新）
