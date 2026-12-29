# Rune 重写验收记录

本文记录 `rune-rewrite` 当前可复现的状态。视觉基准来自本机 Xterminal 连接中心、VNC 表单和 SSH 工作区截图。真实 Xterminal 配置只用于只读勘察，Rune 手动验收使用独立启动的 debug 窗口。

## 当前基线

工作目录是 `D:\_code\开源项目\XenTerm\source-next`。

分支是 `rune-rewrite`。

远端是 `origin/rune-rewrite`。

当前远端提交是通过 Git 回读确认的最新 SHA。提交历史保持单父提交，主功能提交包括连接中心交互、远程桌面配置模型、VNC worker、SFTP 浏览器状态和 loopback 验收。

## 本地启动

先构建 debug 版本。

```powershell
$env:XT_BASH = 'D:\Program Files\Git\bin\bash.exe'
$env:XT_VERSION = 'xt-dev-local'
cargo +1.99.1-x86_64-pc-windows-msvc build --locked --features rune-ui,remote-mcp,remote-desktop
```

使用当前保存 profile 启动。

```powershell
cd D:\_code\开源项目\XenTerm\source-next
& .\target\debug\xenterm.exe --data-dir 'D:\_code\开源项目\XenTerm\data'
```

`target\debug\xenterm.exe` 是源码 debug 构建。当前 profile 由现用 XenTerm 保存，启动前应确认没有其他进程正在写入同一个 profile。手动验收期间不要点击“连接”去访问真实服务器，除非另行安排真实连接测试。

## 已完成并验证

### 连接中心

- 顶部协议组件已使用 Rune Kit `TabStrip`
- SSH、RDP、Telnet、隧道和 VNC 页面可以切换
- 左侧连接分组显示数量
- 分组支持展开和收起
- 连接长按拖拽到分组的 Rune payload 路径已保留
- 全部、收藏、最近视图已经接入现有 ConfigStore
- 连接表使用 Rune Kit `Table`
- 表格支持虚拟化基础、滚动、选择、排序状态和操作列
- 已打开 tab 支持关闭、切换、横向溢出和重排组件
- 连接中心和终端工作区有独立导航入口
- 连接按钮和新建按钮使用绿色主操作 skin，视觉接近 Xterminal

### 连接配置

- `SessionKind::Rdp` 和 `SessionKind::Vnc` 已加入配置模型
- RDP 默认端口是 3389
- VNC 默认端口是 5900
- 导入、serde round-trip 和 session draft 校验已覆盖 RDP/VNC
- RDP/VNC 带 SSH jump 字段的导入会明确拒绝，避免在 jump worker 接入前静默直连
- VNC/RDP 编辑器显示基础、显示和高级页签
- SSH、Telnet、VNC、RDP 的基础连接字段可以保存

### VNC

- 使用 `vnc-rs 0.6.1`
- 统一转换为 `RemoteDesktopInput` 和 `RemoteDesktopOutput`
- 支持连接、ServerInit 分辨率、Raw framebuffer、CopyRect、光标位置、剪贴板和断开事件
- VNC worker 支持键盘、鼠标、滚轮、剪贴板、刷新和桌面尺寸请求
- Rune tab 接收到 VNC frame 后使用 Rune `Pixels` surface 显示画面
- VNC 断开后保留 tab，显示断线状态
- 127.0.0.1 loopback RFB 3.8 测试已经验证握手、ServerInit、Raw framebuffer 和关闭

## 当前明确限制

### RDP worker

RDP 配置和页面入口已经存在，真实 RDP worker 尚未接入。当前点击 RDP 连接会显示明确状态，不会创建伪造的远程桌面 session。

接入 IronRDP 前需要处理依赖冲突。XenTerm 的 SSH 路径锁定 `pkcs1 0.8.0-rc.4`，IronRDP 0.3.0 的依赖图需要稳定 `pkcs1 0.8.x`。这个问题需要单独评估 russh、key import 测试和安全审计，不能通过静默覆盖锁文件解决。

### VNC 表单

VNC 表单已经有基础、显示和高级入口。画质、压缩、缩放、裁剪、只读和共享连接参数还需要加入保存模型和 worker 选项，目前显示页会明确说明对应 worker 参数的接入状态。

### 终端工作区

当前终端输入已经复用共享 PTY encoder，支持普通字符、Ctrl/Alt、Shift+Tab、方向键、Home/End、PageUp/PageDown、Insert/Delete 和 F1-F12。Rune 视口已经接入按标签页的 resize、滚轮 scrollback、输出查找、拖拽文本选择和系统剪贴板复制，终端光标和选择区域也有独立绘制层。鼠标报告、IME 合成、完整 bracketed paste 确认和 alternate screen 的高级交互仍需继续补齐。

### SFTP 和资源面板

当前已有 SFTP、隧道和资源面板可以从 terminal workspace 打开。SFTP 目录、路径、状态、文件预览、worker 和连接准备状态已经按 session tab 隔离，纯逻辑浏览器状态还覆盖路径前进后退、搜索、选择、上传下载队列和失败重试。完整 Xterminal 左侧 dock、拖拽上传下载、文件右键操作、在线编辑和传输进度仍需接入 Rune 视图。

## 验证命令

Rune UI 相关测试。

```powershell
$env:XT_BASH = 'D:\Program Files\Git\bin\bash.exe'
cargo +1.99.1-x86_64-pc-windows-msvc test --locked `
  --features rune-ui,remote-mcp,remote-desktop `
  rune_ui::tests -- --test-threads=1
```

远程桌面契约和 loopback 测试。

```powershell
cargo +1.99.1-x86_64-pc-windows-msvc test --locked `
  --features rune-ui,remote-mcp,remote-desktop `
  remote_desktop -- --test-threads=1
```

SFTP 浏览器状态和传输队列测试。

```powershell
cargo +1.99.1-x86_64-pc-windows-msvc test --locked `
  --features rune-ui,remote-mcp,remote-desktop `
  --test sftp_browser_state -- --test-threads=1
```

编译检查。

```powershell
cargo +1.99.1-x86_64-pc-windows-msvc check --locked `
  --features rune-ui,remote-mcp,remote-desktop
```

Windows 版本脚本依赖 WSL 时，必须显式设置 `XT_BASH`。本机 WSL 当前缺少 `/bin/bash`，没有设置 `XT_BASH` 会在 build.rs 阶段失败。

## 本机数据保护

最近一次手动 UI 验收前已经备份 profile 到 `D:\_code\开源项目\XenTerm\maintenance` 下的独立目录。没有保存、修改或连接真实 Xterminal 会话，也没有读取密码明文。

调试窗口只用于 UI 验收，验收结束后已关闭。现用 XenTerm runtime 和 Xterminal 进程没有被关闭、移动或更新。

## 下一阶段顺序

1. 接入完整连接编辑器状态和 VNC 显示参数
2. 完成 Rune terminal viewport 的鼠标报告、IME、粘贴确认和 alternate screen 高级交互
3. 完成 SFTP 左侧 dock、传输进度、拖拽上传下载和文件操作
4. 将资源和隧道面板继续拆成每个 session tab 的独立状态
5. 单独解决 IronRDP 与 SSH key parser 的依赖边界，再接入 RDP worker
6. 使用本地 loopback fixture 扩展 VNC/RDP 事件和输入测试
7. 再进行真实服务器和跳板链的授权 E2E 测试
