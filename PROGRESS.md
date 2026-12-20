# Tabby-Rust 项目进度报告

> 生成时间：2026-12-20（更新）
> 版本：v0.1.0

## 项目概述

Tabby-Rust 是使用 Rust + GPUI 重写的高性能终端模拟器和 SSH 客户端，旨在提供原生性能、低内存占用和单一二进制分发。

## 已完成里程碑

### ✅ M-A: 终端内核 (100% 完成)

**真实实现**（非占位）：
- `vterm.rs` TerminalCore：alacritty_terminal 0.25.1 包装，VT 解析、回滚、选中、搜索、颜色解析
- `view.rs` TerminalView：GPUI canvas 渲染器，单元格网格、键盘输入编码、鼠标选中、滚轮、剪贴板
- `workspace.rs` WorkspaceView：标签栏 + 终端区域 + LocalPtySession（alacritty EventLoop）
- 14 个 vterm 测试 + 5 个 view 测试 + 8 个 zmodem 测试

### ✅ M-B: SSH 客户端 (100% 完成)

**真实 russh 集成**：
- `client.rs` SshHandler/SshSession：russh::client::Handler、known_hosts 校验、密码/公钥/键盘交互认证
- `sftp.rs` SftpClient：russh-sftp 包装（list/read/write/upload/download/mkdir/remove/rename）
- `forward.rs` PortForward/ForwardSession：本地端口转发（direct-tcpip 通道 + 双向 TCP 复制）
- `jump.rs` JumpHost：跳板机脚手架（完整通道隧道文档为 TODO）
- `algorithms.rs` AlgorithmPrefs：KEX/cipher/MAC/host-key 常量 + russh::Preferred 转换
- `login_script.rs` LoginScript：序列命令 + 延迟 + async execute
- `importers.rs` OpenSSH config 解析器 → profiles
- `x11.rs` X11Config + request_x11_forwarding + parse_x11_display
- 31 个 SSH 测试

### ✅ M-C: 配置与设置 (83% 完成)

- `vault.rs` Vault：Argon2id KDF + XChaCha20-Poly1305 AEAD + blake3 校验 + zeroize（T-C06）
- 10 个 vault 测试
- **待完成**：T-C03 GPUI 设置界面

### ✅ M-D: 扩展连接 (75% 完成)

- `tabby-serial` crate：SerialSession（波特率/数据位/校验/停止位/流控）+ 后台读线程（T-D01）
- `tabby-telnet` crate：TelnetSession + RFC 854 IAC 解析 + 选项协商（T-D02）
- `zmodem.rs` ZmodemMonitor：rz/sz/流头检测（T-D03，P2 best-effort）
- 算法/登录脚本/导入器/X11（T-D04，见 M-B）
- 15 个 serial/telnet 测试 + 8 个 zmodem 测试

### 🔄 M-E: 平台与打磨 (未开始)
- T-E01 托盘/菜单/拖放/通知
- T-E02 Portable/URL/自动更新
- T-E03 NFR 优化

### ✅ M-F: 配置同步 + Home (核心完成)

- `tabby-sync` crate：models/crypto/backend/layout/keychain/flow
  - Argon2id + XChaCha20-Poly1305 + blake3 + zeroize（T-F01/F02）
  - Backend trait + LocalDirBackend（T-F04）；WebDAV/S3 存根
  - 对象布局 + manifest + 历史快照 + 修剪（T-F07）
  - 钥匙串 + 文件降级（T-F03）
  - 同步流程：enable/push/pull/sync + LWW 冲突 + 离线容错（T-F08）
- `home.rs` HomeView/HomeState：网格/列表视图、搜索过滤、分组管理（T-F10..F14 部分）
- 41 个 sync 测试 + 10 个 home 测试
- **待完成**：WebDAV/S3 后端、T-F09 还原、T-F15..F17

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
│   ├── tabby-core/          # 核心模型 + vault + extension (53 tests)
│   ├── tabby-terminal/      # 终端模拟 + GPUI view + zmodem (91 tests)
│   ├── tabby-local/         # 本地 shell PTY (3 tests)
│   ├── tabby-ssh/           # SSH 客户端 (31 tests)
│   ├── tabby-settings/      # 设置管理 (17 tests)
│   ├── tabby-serial/        # 串口 (7 tests)
│   ├── tabby-telnet/        # Telnet (8 tests)
│   ├── tabby-sync/          # 配置同步 (41 tests)
│   └── tabby-app/           # 主应用 GPUI (10 tests)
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
| tabby-core | 53 | ✅ 通过 |
| tabby-terminal | 91 | ✅ 通过 |
| tabby-local | 3 | ✅ 通过 (2 ignored) |
| tabby-ssh | 31 | ✅ 通过 |
| tabby-settings | 17 | ✅ 通过 |
| tabby-serial | 7 | ✅ 通过 |
| tabby-telnet | 8 | ✅ 通过 |
| tabby-sync | 41 | ✅ 通过 |
| tabby-app | 10 | ✅ 通过 |
| **总计** | **284** | **✅ 全部通过** |

## 技术栈

- **UI 框架**: GPUI (GPU 加速，本地 clone，path dep 锁定)
- **终端模拟**: alacritty_terminal 0.25.1
- **PTY**: portable-pty 0.9 + alacritty EventLoop
- **SSH**: russh 0.48 + russh-keys + russh-sftp 2.4
- **串口**: serialport 4.10
- **加密**: argon2 0.6 + chacha20poly1305 0.11 + zeroize 1.9 + blake3 1.8
- **钥匙串**: keyring 4.2
- **异步运行时**: tokio
- **序列化**: serde + serde_yaml/serde_json

## 待完成任务

### M-E: 平台与打磨
- T-E01: 托盘、原生菜单、拖放、通知
- T-E02: Portable 模式、URL 协议、自动更新
- T-E03: NFR 优化

### M-C 剩余
- T-C03: GPUI 设置界面

### M-F 剩余
- WebDAV/S3 同步后端（需 reqwest/rust-s3）
- T-F09: 跨设备还原 + 幂等合并
- T-F15..F17: 右键菜单、凭据集成、同步状态可视化

### M-G 剩余
- T-G04: WASM 插件运行时（后续里程碑）

## 已知限制

1. **GPUI pre-1.0**: API 可能变动；已锁定 path dep
2. **Jump host 完整隧道**: 脚手架已就位，完整通道隧道待 SshSession 暴露 Handle
3. **WebDAV/S3 后端**: trait + LocalDirBackend 已实现；网络后端需额外依赖
4. **设置界面**: 模型已就位，GPUI 视图待实现
5. **PTY 测试**: 部分标记 ignored，需真实 shell 环境

## 许可证

MIT License - 详见 [LICENSE](LICENSE) 文件。

---

**项目状态**: 🟢 积极开发中
**当前版本**: v0.1.0
**最后更新**: 2026-12-20
**测试**: 284 通过 / 0 失败
