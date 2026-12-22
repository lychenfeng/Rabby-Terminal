# CI/CD 与发布说明

> 应用名称：**Rabby Terminal**（二进制 `rabby-terminal`）。

本项目的 `.gitlab-ci.yml` 会在推送 `v*` 标签时自动构建各平台安装包，并创建 GitLab Release 页面。

## 流水线结构

| 阶段 | 作业 | 触发条件 | 产物 |
| --- | --- | --- | --- |
| `check` | `check:linux` | MR / 分支 / 手动 Web 触发 | `cargo fmt --check`、`clippy`、`cargo test`、`cargo deny check licenses`（当前 `allow_failure: true`） |
| `package` | `package:linux:x86_64` | `v*` 标签 / 手动 Web 触发 | `rabby-terminal-linux-x86_64.tar.gz`、`rabby-terminal-linux-amd64.deb` |
| `package` | `package:linux:arm64` | `v*` 标签 / 手动 Web 触发 | `rabby-terminal-linux-aarch64.tar.gz`、`rabby-terminal-linux-arm64.deb` |
| `package` | `package:macos` | `v*` 标签 / 手动 Web 触发 | `rabby-terminal-macos-arm64.dmg` / `.zip`、`rabby-terminal-macos-x86_64.dmg` / `.zip`（arm64 与 x86_64 分开打包） |
| `package` | `package:windows:x64` | `v*` 标签 / 手动 Web 触发 | `rabby-terminal-windows-x64.zip`，Runner 装有 Inno Setup 6 时另出 `rabby-terminal-windows-x64-setup.exe` |
| `package` | `package:windows:arm64` | `v*` 标签 / 手动 Web 触发 | `rabby-terminal-windows-arm64.zip`，Runner 装有 Inno Setup 6 时另出 `rabby-terminal-windows-arm64-setup.exe` |
| `release` | `release` | `v*` 标签 | 创建 GitLab Release，链接指向 Package Registry 中的安装包 |

各 `package` 作业完成后会把 `dist/` 下的文件上传到 **Generic Package Registry**（`rabby-terminal/<标签名>/<文件名>`），
因此 Release 里的下载链接在作业 artifacts 过期（30 天）后依然有效。

## 前置条件：注册 Runner

自建 GitLab CE 需要自行注册 Runner。下面给出推荐配置；Runner 的 tag 必须与 `.gitlab-ci.yml`
顶部的变量一致（默认：`linux`、`linux-arm64`、`macos`、`windows`、`windows-arm64`）。
如果你的 Runner tag 不同，直接修改 `.gitlab-ci.yml` 里的 `*_RUNNER_TAG` 变量，或在
**Settings → CI/CD → Variables** 里覆盖同名变量。

注册命令示例（token 在项目的 **Settings → CI/CD → Runners** 页面获取）：

```bash
gitlab-runner register \
  --url https://gitlab.chenfengly.com \
  --token <RUNNER_TOKEN> \
  --executor docker \
  --docker-image rust:bookworm \
  --tag-list linux
```

### Linux x86_64（tag: `linux`）

- 推荐 Docker executor，作业内使用官方 `rust:bookworm` 镜像（多架构镜像，arm64 也可用）。
- 无需特权模式。Runner 需要能访问 `gitlab.chenfengly.com` 和 crates.io（或配置了 crates 镜像）。
- 作业的 `before_script` 会自动 `apt-get install` GPUI / tray-icon / serialport / font-kit 所需系统库，
  不需要手工预装。

如果 Runner 访问不了 crates.io，可在 Runner 宿主机的 `~/.cargo/config.toml`（或在项目的
`.cargo/config.toml`）里配置国内镜像，例如：

```toml
[source.crates-io]
replace-with = "ustc"

[source.ustc]
registry = "sparse+https://mirrors.ustc.edu.cn/crates.io-index/"
```

### Linux arm64（tag: `linux-arm64`）

- 需要 **aarch64 Linux** 的 Runner（Docker 或 shell 均可），脚本按宿主架构原生编译。
- 官方 `rust:bookworm` 镜像提供 arm64 版本，直接复用同一份镜像配置即可。

### macOS（tag: `macos`）

必须运行在真实的 Mac 上（shell executor），并在 Runner 用户的 `PATH` 中准备好：

- **完整 Xcode**（GPUI 的 Metal 渲染器构建脚本需要 `xcrun metal`），并已执行：
  ```bash
  sudo xcode-select -s /Applications/Xcode.app/Contents/Developer
  xcrun metal --version   # 验证可用
  ```
- Rust（rustup）：`cargo build` 前脚本会自动执行 `rustup target add aarch64-apple-darwin x86_64-apple-darwin`
- CMake（`aws-lc-sys` 构建需要）、Git、curl（系统自带）

注册：

```bash
gitlab-runner register \
  --url https://gitlab.chenfengly.com \
  --token <RUNNER_TOKEN> \
  --executor shell \
  --tag-list macos
```

默认使用 ad-hoc 签名（`codesign --sign -`），安装后首次打开需在 Finder 右键“打开”，或执行
`xattr -dr com.apple.quarantine /Applications/Rabby Terminal.app` 去除隔离标记。

如需正式签名与公证，在 Runner 环境变量中提供：

- `MACOS_SIGN_IDENTITY`：Developer ID Application 证书名（脚本会用 `--options runtime --timestamp` 签名）
- `MACOS_NOTARY_PROFILE`：`xcrun notarytool store-credentials` 创建的 keychain profile 名（脚本会自动提交公证并 staple `.dmg`）

### Windows x64（tag: `windows`）

shell executor（PowerShell 5.1 即可），Runner 用户 `PATH` 中需要：

- Rust（rustup，MSVC 工具链）
- Visual Studio Build Tools（“使用 C++ 的桌面开发” + Windows SDK）
- **CMake** 和 **NASM**（`aws-lc-sys` 构建需要；可 `choco install cmake nasm`）
- **Inno Setup 6**（可选，`winget install JRSoftware.InnoSetup`；装了就额外产出 `-setup.exe` 安装程序，没装只产出 `.zip`）
- Git

注意 GitLab Runner 默认以服务账号运行，可能拿不到你登录用户配置的 `PATH`。请确认
`cargo`、`cmake`、`nasm`、`ISCC`（Inno Setup 编译器，位于 `C:\Program Files (x86)\Inno Setup 6\ISCC.exe`）对 Runner 服务账号可见（必要时写入系统 PATH 并重启 Runner 服务）。

Windows 安装程序由 `scripts/ci/windows-installer.iss`（Inno Setup 6）生成，向导位图、中文语言文件与位图生成脚本都在 `scripts/ci/inno/` 下；
安装器同时提供简体中文与英文界面，支持按用户安装与桌面快捷方式可选。需要修改安装界面时改 `.iss`，重新生成位图可运行
`python scripts/ci/inno/generate-wizard-images.py`（需 Python 3 + Pillow）。

注册：

```bash
gitlab-runner register \
  --url https://gitlab.chenfengly.com \
  --token <RUNNER_TOKEN> \
  --executor shell \
  --tag-list windows
```

### Windows arm64（tag: `windows-arm64`）

- 推荐原生 ARM64 Windows Runner（shell executor），需要 Rust + MSVC ARM64 工具链 + 同上依赖。
- 也可以在 x64 Windows Runner 上交叉编译：给该 Runner 同时打上 `windows-arm64` tag，安装
  Visual Studio 的 MSVC ARM64 生成工具组件，脚本会自动 `rustup target add aarch64-pc-windows-msvc`
  并执行 `cargo build --target aarch64-pc-windows-msvc`。

仓库里的 `gpui-kit` 依赖指向 GitHub 上游仓库
`https://github.com/longbridge/gpui-kit.git`（固定 commit），Runner 只要能访问 GitHub 即可。

## 发布一个版本

- 应用内显示的版本号（标签栏角落、MCP serverInfo、自动更新当前版本）由 `build_version.rs` 在编译时解析：优先取 `CI_COMMIT_TAG` / `GITHUB_REF=refs/tags/<tag>`，其次取 `git describe --tags --exact-match`，最后回退到 `Cargo.toml` 的 `[workspace.package] version`（会去掉前导 `v`）。因此打 `v0.0.1` 标签构建出的应用就显示 `v0.0.1`。

1. 修改 `Cargo.toml` 中 `[workspace.package] version`（例如 `0.1.0` → `0.2.0`），提交并推送到 `main`。
2. 打标签并推送：
   ```bash
   git tag v0.2.0
   git push origin v0.2.0
   ```
3. 流水线自动执行：5 个 `package` 作业并行构建并上传安装包 → `release` 作业创建 Release。
4. 产物位置：
   - **Deploy → Releases**：Release 页面及下载链接（也可在此编辑发布说明）
   - **Deploy → Package Registry**：所有上传的安装包
   - 各 `package` 作业页面：近 30 天的 artifacts

只想测试打包、不发布，可在 GitLab 网页 **CI/CD → Pipelines → Run pipeline** 手动触发任意分支：
`package` 作业会正常构建并保留在作业 artifacts 中，上传与 `release` 作业会被跳过（非标签流水线）。

## 注意事项

- **任一平台作业失败或缺少对应 Runner，`release` 作业都不会运行**。暂时不需要某个平台时，可删除或注释
  `.gitlab-ci.yml` 中对应的作业以及 `release` 里的相应链接。
- `release` 作业使用镜像 `registry.gitlab.com/gitlab-org/release-cli:latest`；若 Runner 无法访问
  `registry.gitlab.com`，可把该镜像同步到自己的 Harbor/私有仓库后替换镜像地址，或在 shell Runner 上
  安装 `release-cli` 并去掉 `image` 字段。
- 当前 `check:linux` 标记为 `allow_failure: true`，因为仓库里现有代码尚未全部通过 `cargo fmt --check`；
  清理完毕后可去掉该设置使其成为合入门禁。
- Windows 未签名安装包首次运行会触发 SmartScreen 提示；正式分发前可配置代码签名证书。
- 应用内自动更新模块（`crates/tabby-app/src/updater.rs`）目前使用 `self_update` 的 GitHub 后端，尚未改为读取
  GitLab Releases；如需“应用内检查更新”，需要另行接入 GitLab Releases / API。

## GitHub Actions

仓库同步到 GitHub 后，`.github/workflows/` 下提供了一套与 GitLab CI 对应的流水线：

| 工作流 | 触发条件 | 内容 |
| --- | --- | --- |
| `ci.yml` | push 到 `main`、Pull Request | Linux 上执行 `cargo fmt --check`、`clippy`、`cargo test`（与 GitLab 的 `check:linux` 一致，同样是非阻塞的） |
| `release.yml` | 推送 `v*` 标签、手动 `workflow_dispatch` | 构建 Linux x86_64 / Linux arm64 / macOS arm64 与 x86_64 / Windows x64 与 arm64 安装包；标签构建完成后创建 GitHub Release 并附上全部产物；手动触发只产出 workflow artifacts，不发布 Release |

- `release.yml` 直接复用 `scripts/ci/package-*.sh` / `package-windows.ps1`，通过 `CI_COMMIT_TAG` 传入标签名；不再调用 `upload-assets.*`（那是 GitLab Package Registry 专用）。
- 所有依赖均为公共来源，GitHub 托管 runner 无需任何 secrets：`gpui-kit` 指向 GitHub 上游 `https://github.com/longbridge/gpui-kit.git`（固定 `rev = 98f977d`，与原先 GitLab 镜像指向同一提交），其余依赖全部来自 crates.io。
- Windows arm64 使用 GitHub 托管 runner `windows-11-arm`（公开仓库可用）原生构建；若仓库为私有或 runner 不可用，可改为在 x64 runner 上交叉编译，或使用自托管 ARM64 runner。
- macOS 使用 ad-hoc 签名（与 GitLab 的默认行为相同）；如需签名与公证，可在工作流里把 `MACOS_SIGN_IDENTITY` / `MACOS_NOTARY_PROFILE` 透传给脚本并配置证书相关 secrets。
- 手动触发：GitHub 仓库 **Actions → Release → Run workflow**。
