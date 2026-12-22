# GPUI 依赖设置指南

## 问题描述

GPUI 是 Zed 编辑器团队开发的 GPU 加速 UI 框架。在 macOS 上编译 GPUI 需要完整的 Xcode 安装（而不仅仅是 Command Line Tools），因为需要 Metal shader 编译器。

## 当前状态

- ✅ GPUI 仓库已克隆到项目根目录 `/Users/zengqian/Code/Tabby-Terminal/gpui`
- ✅ Cargo.toml 已配置使用本地 GPUI（相对路径）
- ❌ 编译失败：缺少 Metal shader 编译器

## 解决方案

### 方案 1：安装完整 Xcode（推荐）

1. 从 Mac App Store 安装 Xcode
2. 安装完成后运行：
```bash
sudo xcode-select -s /Applications/Xcode.app/Contents/Developer
```
3. 验证安装：
```bash
xcodebuild -version
which metal
```
4. 重新编译项目：
```bash
cd /Users/zengqian/Code/Tabby-Terminal/Tabby-Rust
cargo build -p rabby-app
```

### 方案 2：使用 Linux 平台（开发测试）

如果在 Linux 上开发，GPUI 使用 Wayland/X11 而不是 Metal：

```toml
# Cargo.toml
[dependencies]
gpui = { path = "../gpui/crates/gpui", features = ["wayland"] }
# 或
gpui = { path = "../gpui/crates/gpui", features = ["x11"] }
```

### 方案 3：暂时禁用 GPUI（当前方案）

保持 GPUI 依赖但注释掉 rabby-app，专注于核心功能开发：

```toml
# Cargo.toml
members = [
    "crates/rabby-core",
    "crates/rabby-terminal",
    "crates/rabby-local",
    "crates/rabby-ssh",
    "crates/rabby-settings",
    # "crates/rabby-app",  # 暂时禁用，等待 Xcode 安装
]
```

## GPUI 架构说明

GPUI 采用平台特定的渲染后端：

- **macOS**: Metal (需要 Xcode)
- **Linux**: Wayland 或 X11
- **Windows**: Direct3D 11

项目结构：
```
/Users/zengqian/Code/Tabby-Terminal/
├── gpui/                        # GPUI 仓库（项目根目录）
│   ├── crates/
│   │   ├── gpui/                # 核心库
│   │   ├── gpui_platform/       # 平台抽象层
│   │   ├── gpui_platform_apple/ # macOS 后端
│   │   ├── gpui_platform_linux/ # Linux 后端
│   │   ├── gpui_platform_windows/ # Windows 后端
│   │   ├── gpui_renderer_metal/ # Metal 渲染器
│   │   ├── gpui_renderer_wgpu/  # wgpu 渲染器（跨平台）
│   │   └── gpui_renderer_d3d11/ # Direct3D 11 渲染器
├── Tabby-Rust/                  # 主项目
└── Tabby-Origin/                # 原始 Tabby 源码（参考）
```

## 替代方案：使用 wgpu

如果不想安装 Xcode，可以尝试使用 wgpu 渲染器（跨平台）：

```toml
# crates/rabby-app/Cargo.toml
[dependencies]
gpui = { path = "../gpui/crates/gpui", default-features = false, features = ["wgpu"] }
```

## 验证安装

安装 Xcode 后，运行以下命令验证：

```bash
# 检查 Xcode 路径
xcode-select -p
# 应该输出: /Applications/Xcode.app/Contents/Developer

# 检查 Metal 编译器
which metal
# 应该输出: /Applications/Xcode.app/Contents/Developer/usr/bin/metal

# 编译 GPUI
cd /Users/zengqian/Code/Tabby-Terminal/gpui
cargo check -p gpui
```

## 下一步

1. 安装完整 Xcode
2. 配置 xcode-select 指向 Xcode.app
3. 重新编译 rabby-app
4. 运行测试应用

## 参考资料

- GPUI 仓库: https://github.com/zed-industries/gpui
- Zed 编辑器: https://github.com/zed-industries/zed
- Metal Shading Language: https://developer.apple.com/metal/Metal-Shading-Language-Specification.pdf
