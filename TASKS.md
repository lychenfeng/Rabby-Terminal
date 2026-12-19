# Tabby-Rust 开发任务拆解

> 依据 `../REQUIREMENTS.md`（v2.0 完整版）与 `../AGENTS.md`（架构）拆分。
> 状态：`[ ]` 未开始 · `[~]` 进行中 · `[x]` 已完成
> **当前状态：尚未开始编码，全部为 `[ ]`**。

## 里程碑（对应 `REQUIREMENTS.md` §18）

- **M-A 终端内核** — 终端模拟器 / 标签分屏 / 本地 Shell
- **M-B SSH 客户端** — SSH 连接、认证、known_hosts
- **M-C 配置与设置** — Profile / 配置 / 快捷键 / 主题 / 安全
- **M-D 扩展连接** — 串口 / Telnet / SFTP / Zmodem / 转发 / X11
- **M-E 平台与打磨** — 托盘 / 菜单 / 拖放 / 通知 / 便携 / 自动更新
- **M-F 配置同步 + Home 首页** — 加密同步（WebDAV / S3）与分组首页
- **M-G 扩展点** — 稳定扩展接口（WASM 后续）

---

## M-A 终端内核

- [x] T-A00 搭建 Cargo workspace + `rust-toolchain.toml` + rustfmt/clippy + `.gitignore`
- [x] T-A01 接入 `alacritty_terminal`：VT 解析 + 网格状态机（FR-T01）
- [~] T-A02 接入 `portable-pty`：本地 PTY 会话（FR-T02）
- [ ] T-A03 GPUI 自定义终端视图：网格自绘 + 等宽字体度量（FR-T10）
- [ ] T-A04 光标形态/闪烁、回滚缓冲、Unicode 宽字符（FR-T03/T04/T05）
- [ ] T-A05 高速输出流控（backpressure）、resize/SIGWINCH（FR-T06/T08）
- [ ] T-A06 选择/复制/粘贴、搜索（FR-T07/T11/T12）
- [ ] T-A07 配色方案（ANSI 16/256/truecolor）（FR-T09）
- [ ] T-A08 多标签页（FR-B01）
- [ ] T-A09 嵌套分屏（FR-B02）
- [ ] T-A10 本地 shell profile 与自动探测（FR-L01/L02）

## M-B SSH 客户端

- [ ] T-B01 接入 `russh`：SSH 连接（host/port/user）（FR-SSH01）
- [ ] T-B02 密码认证 + 公钥认证 + known_hosts 校验（FR-SSH02/03/04）
- [ ] T-B03 SSH profile 字段与连接管理集成（FR-SSH05）
- [ ] T-B04 跳板机 / Agent 转发 / 端口转发 / SFTP（FR-SSH06/07/08/11）
- [ ] T-B05 快速连接、会话保活（FR-SSH13/16）

## M-C 配置与设置

- [ ] T-C01 Profile 模型 + 本地 YAML 持久化（FR-P01/P02、FR-CF05）
- [ ] T-C02 分层配置（平台默认 + 用户覆盖）（FR-CF01）
- [ ] T-C03 设置界面（FR-CF02）
- [ ] T-C04 快捷键系统 + 命令体系（FR-K01/K03）
- [ ] T-C05 主题/明暗配色（FR-TM01/TM03）
- [ ] T-C06 安全存储 vault + OS 钥匙串 + 日志脱敏（FR-SEC01/03/04）

## M-D 扩展连接

- [ ] T-D01 串口连接（FR-C01/C02）
- [ ] T-D02 Telnet 连接（FR-N01）
- [ ] T-D03 Zmodem 传输（FR-SSH12）
- [ ] T-D04 X11 转发、登录脚本、算法自定义、导入器（FR-SSH09/10/14/15）

## M-E 平台与打磨

- [ ] T-E01 托盘、原生菜单、拖放、通知（FR-PL02/03/05/08）
- [ ] T-E02 Portable 模式、URL 协议、自动更新（FR-PL04/06/07）
- [ ] T-E03 NFR 优化：性能/内存/启动/可访问性

## M-F 配置同步 + Home 首页

### 数据模型与加密
- [ ] T-F01 `Group` / `Profile` / `Secret` 模型 + serde
- [ ] T-F02 Argon2id KDF + AEAD + zeroize（FR-E01..E08，除钥匙串外）
- [ ] T-F03 系统钥匙串集成（keyring，含降级）

### 同步后端与流程
- [ ] T-F04 `Backend` trait + 本地目录后端（FR-SY03）
- [ ] T-F05 WebDAV 后端（FR-SY01）
- [ ] T-F06 S3 兼容后端（FR-SY02）
- [ ] T-F07 对象布局 / manifest / 历史快照（FR-O01..O03）
- [ ] T-F08 同步流程：启用/推送/拉取/冲突/离线（FR-F01..F07）
- [ ] T-F09 跨设备还原 + 幂等合并（FR-R01..R03）

### Home 首页
- [ ] T-F10 GPUI 应用壳 + Home 落地页（FR-H01）
- [ ] T-F11 分组分区布局（网格/列表、未分组、空状态）（FR-H02..H05）
- [ ] T-F12 连接项渲染与一键连接（FR-A01）
- [ ] T-F13 搜索/过滤/键位导航（FR-A03/A04）
- [ ] T-F14 分组管理（增删改/拖拽/排序/图标颜色）（FR-G01..G05）
- [ ] T-F15 右键上下文菜单（FR-A02）
- [ ] T-F16 与凭据集成（FR-HC01/HC02）
- [ ] T-F17 同步状态可视化与错误提示

## M-G 扩展点

- [ ] T-G01 版本化扩展接口（命令/快捷键/Profile Provider/设置页/主题）（FR-EXT01）
- [ ] T-G02 扩展发现与加载机制（FR-EXT02）
- [ ] T-G03 版本兼容与沙箱权限模型（FR-EXT03/04）
- [ ] T-G04 WASM 插件运行时（后续里程碑）

---

## 验证与提交约定

- 每完成一个可独立验证的任务：`cargo build` + `cargo test` 通过后再提交。
- 建议的提交粒度：每个里程碑内按主题小步提交（例如「feat(sync): Argon2id+AEAD」）。
- 提交信息遵循 Conventional Commits：`feat(scope): ...` / `fix(scope): ...` / `docs: ...`。
