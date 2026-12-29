# Rune 重写阶段验收记录

本文记录 rune-rewrite 当前阶段的可复现状态。视觉基准来自本机 XTerminal 截图和公开界面说明。离屏画面只使用虚构内存数据，未读取真实凭据、主机或用户配置。

## 当前基线
- 工作目录是 D:\\_code\\开源项目\\XenTerm\\source-next
- 分支是 rune-rewrite
- 当前远端提交是 c3a99d3ea18f9675587023e4912ccb20326e0368
- 工作区已核对为干净
- 本阶段没有发布正式 release

## 本地预览包
最新配套预览包在 target\\rune-preview\\debug。xenterm.exe 和 xenterm-rdp.exe 已构建。版本回读为 xt-dev-c3a99d3-T1798583687。

启动示例。
    cd D:\\_code\\开源项目\\XenTerm\\source-next
    $env:XT_BASH = 'D:\\Program Files\\Git\\bin\\bash.exe'
    & .\\target\\rune-preview\\debug\\xenterm.exe --data-dir 'D:\\_code\\开源项目\\XenTerm\\data'

预览构建使用独立 E 盘缓存，没有替换正在运行的 target\\debug\\xenterm.exe。现有 runtime 和旧 debug 进程没有被关闭。

## 已完成的视觉和交互

### 连接中心
- Rune Kit 协议页签支持 SSH、RDP、Telnet、隧道和 VNC。
- 协议管理支持拖拽排序、显示开关和至少保留一个协议。
- 协议顺序、隐藏协议、侧栏宽度和连接表格列设置按连接中心显示配置保存。
- 连接表支持列显示、列顺序、列宽、排序和右键列菜单。
- 左侧连接树支持长按拖拽到分组，目标会高亮并显示移动提示。深层分组不会因固定深度而消失。
- 右键菜单支持连接、编辑、收藏、复制地址、复制副本、移动分组和删除。
- 多选连接支持复制、移动、复制副本、删除和打开多个标签。窄窗口会收纳批量操作。
- 复制连接信息只包含公开白名单字段，不包含凭据、私钥、代理地址、备注或触发响应。
- 全局搜索支持连接、分组、快捷命令和设置。Ctrl+Shift+F 打开全局搜索。连接中心中 Ctrl+K 也可打开全局搜索。
- 输入 ssh demo@example.org:2222 等完整地址后可以打开预填表单，仍需人工检查和保存。

### 终端、资源和快捷命令
- 终端输入、查找、滚轮回看、IME、选择、光标和安全粘贴确认已接入 Rune 视口。
- 资源卡片使用已有 ResourceStats 数据，支持 CPU、内存、交换分区、网卡和挂载点明细。
- 资源状态按会话和 generation 隔离。隐藏地址时会遮蔽主机名、用户、网卡名和挂载路径。
- 快捷命令支持搜索、分组树、折叠、新建、编辑、移动、重命名和删除。点击命令只填入终端输入框，不自动执行。
- 并发会话要求目标标签已连接，在确认页重新核对目标后才发送。连接状态变化会阻止过期发送。

### 连接编辑、SFTP、隧道和远程桌面
- 代理、初始化、跳板机和转发编辑页面按窄窗口重排，长内容独立滚动，底部操作固定。
- Host Key、登录凭据、MFA 和粘贴确认使用 Rune Kit Dialog，并按会话和 generation 隔离。
- SFTP 工具栏按面板宽度适配，窄窗口将次要操作放入更多菜单。传输队列支持折叠、展开、进度和错误滚动。
- 隧道管理支持保存规则、动态 SOCKS5、本地转发和远程转发入口。
- VNC worker 代码包含 RFB 握手、ServerInit、Raw framebuffer、CopyRect、键鼠、滚轮、剪贴板和断线事件。
- RDP 配置入口和独立 IronRDP helper 已接入构建路径。

## 离屏视觉验证
- target\\visual\\index.html 是脱机对照页。
- target\\visual\\scenes.json 当前包含 72 个场景。
- 对照页支持适合窗口、原尺寸、200% 放大、同尺寸本地参考图分割和拖框像素测量。
- 样例连接、资源、文件和命令都是 cfg(test) 虚构数据。

本轮离屏检查结果是 26 passed, 0 failed。重点画面包括 manager.png、protocols-small.png、global-search.png、global-draft.png、files-overflow.png、files-transfers.png、workspace-monitor-details.png、concurrent.png 和 quick-panel.png。

## 尚未完成的真实验收
- SSH、Telnet、多级跳板和 SOCKS 真实目标 E2E。
- SFTP 真实上传、下载、重命名、删除、在线编辑和失败重试 E2E。
- VNC 真实服务器连接、键鼠和剪贴板 E2E。
- RDP 真实目标、NLA、证书和剪贴板 E2E。
- CLI、MCP、动态连接和 Rune UI 组合验收。
- 更新下载、进度和一键重启的真实发布链验收。
- CI 运行状态和正式 release 发布。

## 发布决定
按当前先完成 UI、交互和视觉的阶段目标，本阶段暂不发布正式 release，也没有把 debug 预览包当作测试人员正式安装包。真实服务器测试需要在授权测试环境中单独安排。

## 验证边界
没有关闭用户现有 runtime 或旧 debug 窗口，没有连接真实服务器，没有保存真实连接配置，也没有把用户截图、凭据或 profile 提交到仓库。