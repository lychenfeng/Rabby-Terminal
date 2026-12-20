# Tabby-Rust 可视化指南

## 查看运行中的应用

### 方法 1：使用 Mission Control

1. 按下 `F3` 或 `Control + Up Arrow` 打开 Mission Control
2. 查找 "tabby-app" 窗口
3. 点击窗口即可切换到应用

### 方法 2：使用 Dock

1. 查看 Dock 中是否有 Tabby-Rust 图标
2. 点击图标切换到应用

### 方法 3：使用命令行

```bash
# 查看运行中的进程
ps aux | grep tabby-app

# 激活窗口（需要安装 Rectangle 或使用 AppleScript）
osascript -e 'tell application "System Events" to tell process "tabby-app" to set frontmost to true'
```

### 方法 4：使用 Spotlight

1. 按下 `Cmd + Space` 打开 Spotlight
2. 输入 "tabby" 或 "tabby-app"
3. 选择应用

### 方法 5：使用 Alfred（如果安装了）

1. 激活 Alfred
2. 输入 "tabby"
3. 选择应用

## 当前窗口信息

- **窗口标题**: Tabby-Rust（或在标题栏显示）
- **窗口大小**: 800x600 像素
- **位置**: 屏幕居中
- **背景色**: 深色 (#1e1e1e)
- **内容**: 显示 "Tabby-Rust" 标题和 Profiles 数量

## 截图命令

```bash
# 截取整个屏幕
screencapture -x /tmp/tabby-fullscreen.png

# 截取特定窗口（需要窗口 ID）
# 首先获取窗口 ID
osascript -e 'tell application "System Events" to get id of window 1 of process "tabby-app"'

# 然后截取
screencapture -l <window_id> /tmp/tabby-window.png
```

## 窗口控制

### 调整窗口大小

当前窗口是固定大小 (800x600)。要调整大小，需要修改代码：

```rust
// 在 main.rs 中修改
let bounds = Bounds::centered(None, gpui::size(px(1024.0), px(768.0)), cx);
```

### 全屏模式

要启用全屏模式，修改 WindowOptions：

```rust
WindowOptions {
    window_bounds: Some(WindowBounds::Fullscreen(bounds)),
    ..Default::default()
}
```

## 调试技巧

### 查看日志

应用使用 tracing 记录日志。要查看日志：

```bash
# 运行应用并查看输出
cargo run -p tabby-app 2>&1 | tee app.log

# 或在另一个终端查看日志
tail -f app.log
```

### 重新加载

修改代码后重新编译：

```bash
# 停止应用
pkill tabby-app

# 重新编译并运行
cargo run -p tabby-app
```

### 查看性能

```bash
# 使用 Activity Monitor
open -a "Activity Monitor"

# 或使用 top
top -pid $(pgrep tabby-app)
```

## 常见问题

### Q: 窗口看不到？

A: 可能窗口在其他桌面或最小化了。使用 Mission Control 查看。

### Q: 窗口无响应？

A: 检查进程是否在运行：`ps aux | grep tabby-app`

### Q: 如何停止应用？

A: 使用 `pkill tabby-app` 或关闭窗口

### Q: 如何查看窗口位置？

A: 使用 AppleScript 或第三方工具如 Rectangle

## 开发建议

### 窗口管理

考虑添加窗口管理功能：

1. **记住窗口位置**: 保存窗口位置和大小
2. **多窗口支持**: 支持打开多个终端窗口
3. **标签页**: 在单个窗口中支持多个标签页
4. **分屏**: 支持窗口内分屏

### 用户体验

1. **快捷键**: 添加常用操作的快捷键
2. **右键菜单**: 添加上下文菜单
3. **拖放支持**: 支持拖放文件
4. **主题切换**: 支持明暗主题切换

## 下一步

1. 实现终端渲染
2. 添加键盘输入处理
3. 集成 PTY 会话
4. 实现标签页和分屏

---

**提示**: 如果窗口没有显示，尝试：
1. 检查 Mission Control
2. 查看 Dock
3. 使用命令行激活窗口
4. 重新启动应用
