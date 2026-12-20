# Tabby-Rust 全功能实现计划

> 基于 `REQUIREMENTS.md` v2.0 与 `AGENTS.md` 架构，覆盖 M-A ~ M-G 全部里程碑。
> 生成时间：2026-12-20

---

## 0. 当前基线

- **Workspace**: `Tabby-Rust/`，git `main` 分支，124 tests 通过
- **占位代码**（需替换）：
  - `tabby-terminal/src/terminal.rs` — 无 VT 解析的占位 TerminalSession
  - `tabby-ssh/src/connection.rs` — 假连接，无 russh 实际调用
  - `tabby-ssh/src/auth.rs` — 全部 stub
  - `tabby-app/src/main.rs` — 欢迎页，无终端
- **可用代码**：
  - `tabby-local` — portable-pty PtySession + shell 检测
  - `tabby-core` — profile/config/tab/split/shell_profile 模型
  - `tabby-settings` — config/hotkeys/theme 模型
  - `tabby-terminal` 辅助模块 — grid/cursor/scrollback/selection/search/ansi_color（简化实现）
- **依赖状态**：
  - `alacritty_terminal = "0.25.1"` 已加入 tabby-terminal（workspace 写 0.26，需对齐）
  - GPUI 本地 clone（path dep，已锁定）
  - russh 0.48.2 / russh-keys 0.48.1 / russh-sftp 2.4.0 可解析
  - serialport 4.10.1 / keyring 4.2.0 / argon2 0.6.0 / chacha20poly1305 0.11.0 / zeroize 1.9.2 / blake3 1.8.9 / telnet 0.2.5 / vtparse 0.7.0 均可解析

---

## 1. 关键架构决策

| # | 决策 | 说明 |
|---|---|---|
| D1 | **双层终端核心** | `TerminalCore`（纯 alacritty_terminal，无 GPUI，可测试）+ `TerminalView`（GPUI 渲染+输入） |
| D2 | **统一字节馈送** | 本地 PTY 用 alacritty `tty::new` + `EventLoop::spawn`；SSH 用 russh channel → `vte::Parser::advance` 喂入同一 TerminalCore |
| D3 | **Listener→UI 用 channel** | `EventListener::send_event` 无 cx → mpsc channel + 合并刷新任务（~60fps throttle） |
| D4 | **新 crate** | `tabby-serial`、`tabby-telnet`、`tabby-sync`；Vault 在 `tabby-core::vault`；扩展点在 `tabby-core::extension` |
| D5 | **锁定版本** | GPUI path dep（已锁）；`alacritty_terminal = "=0.25.1"`；russh `=0.48`；全部 MIT/Apache-2.0 |

---

## 2. 分阶段计划

### Phase 0 — 基础清理（~30 LOC， prerequisite）

**文件**: `Cargo.toml`（workspace）、`crates/tabby-terminal/Cargo.toml`、`crates/tabby-ssh/Cargo.toml`

- 对齐 `alacritty_terminal = "=0.25.1"` 到 `[workspace.dependencies]`
- tabby-terminal 改用 `alacritty_terminal = { workspace = true }`
- 清理未使用依赖警告
- **验证**: `cargo build && cargo test --workspace` 仍 124 pass

---

### Phase 1 — 真实终端核心（M-A 完成）★ 基础，最先做

**依赖**: Phase 0。**阻塞**: Phase 2, 4, 5（全部通过此渲染）

**新建/修改文件**:

| 文件 | 操作 | 说明 |
|---|---|---|
| `crates/tabby-terminal/src/vterm.rs` | NEW ~600 LOC | `TerminalCore` 包装 `Arc<FairMutex<Term<GpuiListener>>>`；`input()`/`resize()`/`scroll()`/`snapshot()`/`cursor()`/`colors()` |
| `crates/tabby-terminal/src/listener.rs` | NEW ~150 LOC | `GpuiListener` impl `EventListener`，推 `Event` 入 mpsc channel |
| `crates/tabby-terminal/src/terminal.rs` | REWRITE ~200 LOC | `TerminalSession` 委托给 `TerminalCore`（保持现有 API 兼容） |
| `crates/tabby-terminal/src/view.rs` | NEW ~800 LOC | GPUI `TerminalView`（Render + Focusable）：paint_quad 背景 + shape_text/ShapedLine::paint 字形 + 键盘/鼠标/滚轮/resize/光标闪烁 |
| `crates/tabby-terminal/src/local_session.rs` | NEW ~200 LOC | `LocalSession::spawn` 用 alacritty `tty::new` + `EventLoop::spawn` |
| `crates/tabby-terminal/src/lib.rs` | MODIFY | 导出新模块 |
| `crates/tabby-terminal/Cargo.toml` | MODIFY | 加 `gpui`、`crossbeam-channel` |
| `crates/tabby-app/src/main.rs` | REWRITE | 替换欢迎页 → 标签栏 + 分屏树 + TerminalView |
| `crates/tabby-app/src/workspace.rs` | NEW ~400 LOC | 标签/分屏管理 + 快捷键绑定 |

**关键 API**: `Term::new`、`EventLoop::new/spawn/channel`、`tty::new`、`Msg::Input/Resize/Shutdown`、`Grid::display_iter`、`Term::resize/cursor_style/colors`、`vte::Parser::advance`、GPUI `paint_quad/shape_text/track_focus/on_key_down/on_mouse_down/on_scroll/ClipboardItem`

**测试**:
- vterm 单元测试（headless）：喂 ANSI 序列断言网格/颜色/光标/宽字符
- 保持现有 64 terminal tests 绿
- PTY 集成测试（`#[ignore]`，真实 shell）
- 手动：`cargo run -p tabby-app` → zsh 交互、ls/cd、resize、复制粘贴

**范围**: ~10-13 文件，~2500-4000 LOC

---

### Phase 2 — 真实 SSH 客户端（M-B）★ 依赖 Phase 1

**依赖**: Phase 1。**可并行**: Phase 3, 4

| 文件 | 操作 | 说明 |
|---|---|---|
| `crates/tabby-ssh/src/client.rs` | NEW ~400 LOC | `SshHandler` impl `russh::client::Handler`，`check_server_key` 委托 known_hosts；`connect()` + 认证 |
| `crates/tabby-ssh/src/shell_bridge.rs` | NEW ~300 LOC | channel_open_session + pty + shell；tokio task 双向搬运 |
| `crates/tabby-ssh/src/connection.rs` | REWRITE | 真实 `SshSession` 包装 russh Handle + shell bridge |
| `crates/tabby-ssh/src/auth.rs` | REWRITE | 真实认证（russh-keys） |
| `crates/tabby-ssh/src/known_hosts.rs` | MODIFY | 加 `verify_host_key` / `add_host_key` |
| `crates/tabby-core/src/profile.rs` | MODIFY | T-B03：扩展 SshOptions（agent_forward/forwards/x11/algorithms/login_script/keepalive） |
| `crates/tabby-ssh/src/forward.rs` | NEW ~300 LOC | T-B04：local/remote/dynamic 端口转发 |
| `crates/tabby-ssh/src/jump.rs` | NEW ~200 LOC | T-B04：跳板机 |
| `crates/tabby-ssh/src/agent.rs` | NEW ~150 LOC | T-B04：Agent 转发 |
| `crates/tabby-ssh/src/sftp.rs` | NEW ~300 LOC | T-B04：SFTP（russh-sftp） |
| `crates/tabby-ssh/src/quick_connect.rs` | NEW ~150 LOC | T-B05：`user@host:port` 解析 |
| `crates/tabby-ssh/src/lib.rs` | MODIFY | 导出新模块 |
| `crates/tabby-ssh/Cargo.toml` | MODIFY | 加 `russh-sftp`、`tokio-util`、`futures` |

**测试**: known_hosts 解析/校验；quick-connect 解析；forward 配置 serde；russh 集成（`#[ignore]`，本地 sshd）

**范围**: ~10-12 文件，~2000-3000 LOC

---

### Phase 3 — 设置界面 + Vault（M-C 完成）★ 依赖模型；可并行 Phase 2/4

**依赖**: 现有模型。**阻塞**: Phase 6（sync 用 vault）

| 文件 | 操作 | 说明 |
|---|---|---|
| `crates/tabby-settings/src/ui.rs` | NEW ~700 LOC | T-C03：GPUI 设置视图（外观/终端/SSH/快捷键/安全） |
| `crates/tabby-settings/Cargo.toml` | MODIFY | 加 `gpui` |
| `crates/tabby-core/src/vault.rs` | NEW ~500 LOC | T-C06：Vault（Argon2id KDF + XChaCha20-Poly1305 AEAD + zeroize） |
| `crates/tabby-core/src/keyring.rs` | NEW ~200 LOC | T-C06/F03：OS 钥匙串 + 降级 |
| `crates/tabby-core/src/redact.rs` | NEW ~150 LOC | T-C06/FR-SEC04：日志脱敏 tracing layer |
| `crates/tabby-core/src/lib.rs` | MODIFY | 导出 vault/keyring/redact |
| `crates/tabby-core/Cargo.toml` | MODIFY | 加 keyring/argon2/chacha20poly1305/zeroize |

**测试**: vault 加解密/锁定/解锁；错误密码拒绝；zeroize 验证；keyring 降级；脱敏过滤

**范围**: ~7-9 文件，~1500-2500 LOC

---

### Phase 4 — 串口 + Telnet + Zmodem + D04（M-D）★ 依赖 Phase 1；可并行 2/3

**依赖**: Phase 1（TerminalCore）

| 文件 | 操作 | 说明 |
|---|---|---|
| `crates/tabby-serial/` | NEW crate | T-D01：串口会话（serialport 4.10） |
| `crates/tabby-telnet/` | NEW crate | T-D02：Telnet 会话（telnet 0.2 或自实现） |
| `crates/tabby-terminal/src/zmodem.rs` | NEW ~400 LOC | T-D03：Zmodem 检测（vtparse）+ 基础 sz 捕获 |
| `crates/tabby-ssh/src/algorithms.rs` | NEW ~150 LOC | T-D04/FR-SSH15：算法映射 → russh::Preferred |
| `crates/tabby-ssh/src/login_script.rs` | NEW ~150 LOC | T-D04/FR-SSH10：登录脚本 |
| `crates/tabby-ssh/src/importers.rs` | NEW ~250 LOC | T-D04/FR-SSH14：OpenSSH config 解析 |
| `crates/tabby-ssh/src/x11.rs` | NEW ~150 LOC | T-D04/FR-SSH09：X11 转发 |
| workspace `Cargo.toml` | MODIFY | 加 tabby-serial/tabby-telnet 成员 |

**测试**: 串口环回（`#[ignore]`）；telnet 协商；zmodem 检测；OpenSSH config 解析；算法映射

**范围**: ~8-10 文件，~1500-2500 LOC

---

### Phase 5 — 平台与打磨（M-E）★ 依赖 Phase 1（app shell）

| 文件 | 操作 | 说明 |
|---|---|---|
| `crates/tabby-app/src/tray.rs` | NEW ~250 LOC | T-E01/FR-PL02：系统托盘（tray-icon crate） |
| `crates/tabby-app/src/context_menu.rs` | NEW ~300 LOC | T-E01/FR-PL03：GPUI overlay 上下文菜单 |
| `crates/tabby-app/src/workspace.rs` | MODIFY | T-E01/FR-PL05：拖放 |
| `crates/tabby-app/src/notifications.rs` | NEW ~150 LOC | T-E01/FR-PL08：桌面通知 |
| `crates/tabby-app/src/portable.rs` | NEW ~120 LOC | T-E02/FR-PL04：Portable 模式 |
| `crates/tabby-app/src/url_handler.rs` | NEW ~150 LOC | T-E02/FR-PL06：tabby:// 协议 |
| `crates/tabby-app/src/updater.rs` | NEW ~200 LOC | T-E02/FR-PL07：版本检查+通知 |
| `crates/tabby-terminal/src/view.rs` | MODIFY | T-E03/NFR：渲染合并、减少分配、yes 基准 |

**范围**: ~7-9 文件，~1000-2000 LOC

---

### Phase 6 — 配置同步 + Home（M-F）★ 依赖 Phase 3

| 文件 | 操作 | 说明 |
|---|---|---|
| `crates/tabby-sync/` | NEW crate | T-F01..F09 |
| `src/models.rs` | ~300 LOC | Group/Profile/Secret/Manifest + serde |
| `src/crypto.rs` | ~350 LOC | Argon2id + XChaCha20-Poly1305 + blake3 + zeroize |
| `src/keychain.rs` | ~200 LOC | 后端凭据存钥匙串 + 降级 |
| `src/backend.rs` | ~250 LOC | `Backend` trait + LocalDirBackend |
| `src/webdav.rs` | ~300 LOC | WebDAV（reqwest） |
| `src/s3.rs` | ~350 LOC | S3 兼容（rust-s3 或 aws-sdk） |
| `src/layout.rs` | ~150 LOC | 对象布局 + manifest + 历史快照 |
| `src/flow.rs` | ~400 LOC | 启用/推送/拉取/冲突/离线 |
| `src/restore.rs` | ~250 LOC | 幂等还原 |
| `crates/tabby-app/src/home.rs` | NEW ~1000 LOC | T-F10..F17：Home 首页 GPUI |

**测试**: crypto 往返/错误密码/zeroize；backend trait（LocalDir 真实，WebDAV/S3 mock）；flow 启用/推送/拉取/冲突；restore 幂等

**范围**: ~12-16 文件，~3000-4500 LOC

---

### Phase 7 — 扩展点（M-G）★ 依赖 Phase 3；可并行 Phase 6

| 文件 | 操作 | 说明 |
|---|---|---|
| `crates/tabby-core/src/extension.rs` | NEW ~300 LOC | T-G01：版本化扩展接口 |
| `crates/tabby-core/src/extension_loader.rs` | NEW ~250 LOC | T-G02：发现与加载 |
| `crates/tabby-core/src/extension_compat.rs` | NEW ~150 LOC | T-G03：版本兼容 + 沙箱权限模型 |
| `docs/adr/002-extension-points.md` | NEW | 设计文档 |
| `crates/tabby-app` | MODIFY | 接入 ExtensionHost（dogfooding） |

**测试**: 扩展注册；版本兼容拒绝；loader 发现；示例扩展（AC-10）

**范围**: ~5-7 文件，~800-1500 LOC

---

## 3. 并行化矩阵

| Phase | 依赖 | 可并行 |
|---|---|---|
| 0（清理） | — | — |
| 1（终端核心） | 0 | —（基础，串行） |
| 2（SSH） | 1 | 3, 4 |
| 3（设置+vault） | 模型 | 2, 4 |
| 4（串口/telnet/zmodem） | 1 | 2, 3 |
| 5（平台） | 1 | 2, 3, 4 |
| 6（sync+home） | 3 | 7 |
| 7（扩展点） | 3 | 6 |

**关键路径**: 0 → 1 → 2 → 6

---

## 4. 风险与缓解

| 风险 | 缓解 |
|---|---|
| GPUI pre-1.0 API 变动 | 锁定 path dep；渲染藏在 TerminalCore 后，GPUI 变动只影响 view.rs |
| alacritty 0.25.1 vs workspace 0.26 | Phase 0 对齐到 `=0.25.1` |
| `EventListener::send_event` 无 cx | mpsc channel + 合并刷新任务 |
| Term 锁竞争 / 阻塞 UI | 不跨 await 持锁；`try_lock_unfair()` 读；合并刷新；yes 基准 |
| russh 0.48 agent 转发成熟度 | 实现时验证；缺则手动 agent channel 或标记 deferred |
| Zmodem 协议复杂 | P2 best-effort：检测 + 基础 sz 捕获 + 通知 |
| GPUI 无托盘/上下文菜单 | tray-icon crate + GPUI overlay（anchored.rs） |
| keyring Linux 需 D-Bus | 降级：加密本地文件 + 明确告警（FR-E05） |
| WebDAV/S3 离线不可测 | Backend trait + LocalDirBackend 全测试；真实后端 `#[ignore]` |
| 线程模型（PTY/SSH/tokio/GPUI） | PTY=专用线程+mpsc；SSH=tokio；GPUI=主线程；非主线程不调 cx |

---

## 5. 范围汇总

| Phase | 文件 | LOC | 交付物 |
|---|---|---|---|
| 0 | 2-3 | ~30 | 依赖对齐，构建干净 |
| 1 | 10-13 | 2500-4000 | **真实终端**（alacritty + GPUI view + 标签/分屏） |
| 2 | 10-12 | 2000-3000 | **真实 SSH**（russh + 认证 + known_hosts + 跳板/转发/agent/SFTP + 快速连接） |
| 3 | 7-9 | 1500-2500 | 设置 UI + vault + 钥匙串 + 日志脱敏 |
| 4 | 8-10 | 1500-2500 | 串口 + Telnet + Zmodem(检测) + 算法/登录脚本/导入器/X11 |
| 5 | 7-9 | 1000-2000 | 托盘 + 菜单 + 拖放 + 通知 + 便携 + URL + 更新器 + NFR |
| 6 | 12-16 | 3000-4500 | 同步（模型+加密+后端+流程+还原）+ Home UI |
| 7 | 5-7 | 800-1500 | 扩展点 + loader + 兼容 + 文档 |
| **总计** | **~60-80** | **~13,000-21,000** | 全部里程碑 M-A..M-G |

---

## 6. 执行纪律

每阶段完成后：
1. `cargo build && cargo test --workspace` 绿
2. `cargo clippy --all-targets -- -D warnings` 过
3. Conventional Commits 提交
4. 更新 `TASKS.md` 勾选 + `PROGRESS.md`
5. P2 项（Zmodem、X11、sixel、连字）标记 best-effort stub

---

## 7. 任务映射（TASKS.md → Phase）

| TASKS.md 任务 | Phase |
|---|---|
| T-A00..A10（M-A 终端内核） | Phase 0 + 1 |
| T-B03（SSH profile 集成） | Phase 2 |
| T-B04（跳板/agent/转发/SFTP） | Phase 2 |
| T-B05（快速连接/保活） | Phase 2 |
| T-C03（设置界面） | Phase 3 |
| T-C06（vault + 钥匙串 + 脱敏） | Phase 3 |
| T-D01（串口） | Phase 4 |
| T-D02（Telnet） | Phase 4 |
| T-D03（Zmodem） | Phase 4 |
| T-D04（X11/登录脚本/算法/导入器） | Phase 4 |
| T-E01（托盘/菜单/拖放/通知） | Phase 5 |
| T-E02（便携/URL/更新） | Phase 5 |
| T-E03（NFR 优化） | Phase 5 |
| T-F01..F09（同步） | Phase 6 |
| T-F10..F17（Home 首页） | Phase 6 |
| T-G01..G04（扩展点） | Phase 7 |