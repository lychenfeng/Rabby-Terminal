# Metal Shader 编译指南

## 概述

GPUI 在 macOS 上使用 Metal 作为渲染后端，需要编译 Metal shaders。这需要完整的 Xcode 安装和配置的 Metal 编译器。

## 前提条件

1. **完整的 Xcode 安装**（不是 Command Line Tools）
2. **接受 Xcode 许可证**
3. **正确的 xcode-select 配置**

## 步骤

### 1. 接受 Xcode 许可证

在终端中运行：

```bash
sudo xcodebuild -license
```

阅读协议后，按空格键翻到末尾，输入 `agree` 接受。

或者使用 GUI：
- 打开 Xcode.app
- 点击弹出窗口中的 "Agree" 按钮

### 2. 验证 Xcode 配置

```bash
# 检查 Xcode 路径
xcode-select -p
# 预期输出: /Applications/Xcode.app/Contents/Developer

# 检查 Xcode 版本
xcodebuild -version
# 预期输出: Xcode 27.3 (或更高版本)

# 查找 metal 编译器
xcrun --find metal
# 预期输出: /Applications/Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/bin/metal
```

### 3. 测试 Metal 编译器

创建一个简单的测试：

```bash
# 创建测试 shader
cat > /tmp/test.metal << 'SHADER_EOF'
#include <metal_stdlib>
using namespace metal;

vertex float4 vertex_shader(const device float4* positions [[buffer(0)]],
                           uint vid [[vertex_id]]) {
    return positions[vid];
}

fragment float4 fragment_shader() {
    return float4(1.0, 0.0, 0.0, 1.0);
}
SHADER_EOF

# 编译测试 shader
xcrun -sdk macosx metal -c /tmp/test.metal -o /tmp/test.air

# 验证编译结果
ls -lh /tmp/test.air
```

如果编译成功，说明 Metal 编译器配置正确。

### 4. 编译 GPUI 项目

```bash
cd /Users/zengqian/Code/Tabby-Terminal/Tabby-Rust

# 清理之前的构建
cargo clean

# 编译 tabby-app
cargo build -p tabby-app

# 或仅检查编译
cargo check -p tabby-app
```

### 5. 运行应用

```bash
cargo run -p tabby-app
```

## Metal Shader 编译原理

GPUI 使用以下流程编译 Metal shaders：

1. **源文件位置**: `/Users/zengqian/Code/Tabby-Terminal/gpui/crates/gpui_renderer_metal/src/shaders.metal`

2. **编译过程**:
   - GPUI 的 `build.rs` 脚本检测 Metal shader 源文件
   - 调用 `xcrun metal` 编译器
   - 生成 `.air`（Metal 中间语言）文件
   - 嵌入到最终的二进制文件中

3. **编译命令示例**:
   ```bash
   xcrun -sdk macosx metal \
     -c shaders.metal \
     -o shaders.air \
     -mmacosx-version-min=11.0
   ```

## 故障排除

### 问题 1: "metal not found"

**原因**: Xcode 未正确安装或配置

**解决方案**:
```bash
# 重新配置 xcode-select
sudo xcode-select -s /Applications/Xcode.app/Contents/Developer

# 验证
xcrun --find metal
```

### 问题 2: "You have not agreed to the Xcode license agreements"

**原因**: 未接受 Xcode 许可证

**解决方案**:
```bash
# 接受许可证
sudo xcodebuild -license

# 或自动接受（如果已知协议内容）
sudo xcodebuild -license accept
```

### 问题 3: "failed to run custom build command for gpui_renderer_metal"

**原因**: Metal shader 编译失败

**解决方案**:
```bash
# 检查 shader 文件是否存在
ls -la /Users/zengqian/Code/Tabby-Terminal/gpui/crates/gpui_renderer_metal/src/shaders.metal

# 手动测试编译
cd /Users/zengqian/Code/Tabby-Terminal/gpui/crates/gpui_renderer_metal/src
xcrun -sdk macosx metal -c shaders.metal -o /tmp/shaders.air

# 查看详细错误
cargo build -p tabby-app -vv
```

### 问题 4: SDK 路径错误

**原因**: macOS SDK 未正确配置

**解决方案**:
```bash
# 检查 SDK 路径
xcrun --sdk macosx --show-sdk-path

# 如果为空，重新安装 Command Line Tools
sudo rm -rf /Library/Developer/CommandLineTools
sudo xcode-select --install
```

## 替代方案：使用 wgpu

如果不想使用 Metal，可以尝试 wgpu 渲染器（跨平台）：

```toml
# crates/tabby-app/Cargo.toml
[dependencies]
gpui = { path = "../gpui/crates/gpui", default-features = false, features = ["wgpu"] }
```

wgpu 使用 Vulkan/Metal/Direct3D 11 的抽象层，可能避免某些 Metal 编译问题。

## 开发环境建议

### 推荐配置

- **macOS**: 11.0 或更高
- **Xcode**: 14.0 或更高
- **Rust**: 1.70 或更高
- **Metal Shading Language**: 2.0 或更高

### 环境变量（可选）

```bash
# 设置 SDK 路径（通常不需要）
export SDKROOT=$(xcrun --sdk macosx --show-sdk-path)

# 设置开发者目录（通常不需要）
export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
```

## 验证清单

- [ ] Xcode 已安装（完整版本，不是 Command Line Tools）
- [ ] Xcode 许可证已接受
- [ ] `xcode-select -p` 指向 Xcode.app
- [ ] `xcrun --find metal` 返回有效路径
- [ ] Metal shader 测试编译成功
- [ ] `cargo check -p tabby-app` 无错误
- [ ] `cargo run -p tabby-app` 可以运行

## 参考资料

- [Metal Shading Language Specification](https://developer.apple.com/metal/Metal-Shading-Language-Specification.pdf)
- [Metal Framework Programming Guide](https://developer.apple.com/metal/Metal-Feature-Set-Tables.pdf)
- [GPUI Repository](https://github.com/zed-industries/gpui)
- [Zed Editor](https://github.com/zed-industries/zed)

## 获取帮助

如果遇到问题：

1. 检查 GPUI_SETUP.md 和 docs/xcode-setup.md
2. 查看 cargo build 的详细输出（`-vv` 参数）
3. 在 GPUI 或 Zed 仓库搜索类似问题
4. 提交 issue 到项目仓库