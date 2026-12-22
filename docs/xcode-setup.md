# Xcode 许可证接受指南

## 问题

编译 GPUI 时需要接受 Xcode 许可证协议。

## 解决方案

### 方法 1：使用命令行（推荐）

在终端中运行以下命令：

```bash
sudo xcodebuild -license
```

系统会显示许可证协议，按空格键翻到末尾，然后输入 `agree` 接受协议。

### 方法 2：使用 Xcode GUI

1. 打开 Xcode.app
2. 会弹出许可证协议窗口
3. 点击 "Agree" 按钮接受协议

### 方法 3：自动接受（如果知道协议内容）

```bash
sudo xcodebuild -license accept
```

## 验证

接受许可证后，运行以下命令验证：

```bash
# 检查 Xcode 版本
xcodebuild -version

# 检查 metal 编译器
xcrun --find metal

# 重新编译项目
cd /Users/zengqian/Code/Tabby-Terminal/Tabby-Rust
cargo check -p rabby-app
```

## 预期输出

```
Xcode 27.3
Build version 27C47

/Applications/Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/bin/metal
```

## 完成后的步骤

1. 接受 Xcode 许可证
2. 重新编译 rabby-app：`cargo build -p rabby-app`
3. 运行应用：`cargo run -p rabby-app`

## 故障排除

如果仍然看到许可证错误：

1. 确认 Xcode 路径正确：
   ```bash
   xcode-select -p
   # 应该输出: /Applications/Xcode.app/Contents/Developer
   ```

2. 重新安装 Command Line Tools：
   ```bash
   sudo rm -rf /Library/Developer/CommandLineTools
   sudo xcode-select --install
   ```

3. 重启电脑后重试

## 参考资料

- Xcode 许可证：https://www.apple.com/legal/slau/
- Metal Shading Language：https://developer.apple.com/metal/Metal-Shading-Language-Specification.pdf
