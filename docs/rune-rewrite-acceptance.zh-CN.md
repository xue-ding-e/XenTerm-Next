# XenTerm Rune Windows 预览与验证

`rune-rewrite` 分支使用 Rune 和 Rune Kit。测试人员请完整解压 Windows x64 预览包，双击 `Start-Rune-Preview.cmd`。默认配置保存在 `%LOCALAPPDATA%\XenTerm\RunePreview`，与正式安装隔离。直接双击主程序也会选择该目录，显式设置的配置目录优先。CLI、MCP 和 `--config-info` 仍需指定配置目录。已有窗口仍运行各自启动时加载的程序。

## 从源码预览

在仓库根目录运行以下 PowerShell 命令。需要 Rust MSVC 工具链、Git Bash 及已准备的 Cargo 依赖。预览默认输出到 `target\rune-preview\debug`。`-SyncDebug` 会同步两个可执行文件到 `target\debug`，保留被替换的旧调试文件，并在同步失败时回退。同步过程不会终止运行中的程序或替换正式安装。

```powershell
.\scripts\build-rune-preview.ps1 -Offline -SyncDebug
.\Start-Rune-Preview.cmd --version
.\Start-Rune-Preview.cmd
```

若需指定测试目录，请从同一目录运行以下命令。CLI 和 MCP 同样需要明确的配置目录。设置中的「CLI 与 MCP」可复制当前程序和当前配置目录对应的 PowerShell 命令或 stdio 配置，只包含路径和启动参数。

```powershell
$profileDir = Join-Path $env:LOCALAPPDATA 'XenTerm\RunePreview'
& .\target\rune-preview\debug\xenterm.exe --data-dir $profileDir --config-info
& .\target\rune-preview\debug\xenterm.exe --data-dir $profileDir cli help
& .\target\rune-preview\debug\xenterm.exe --data-dir $profileDir
```

## 本机复验和打包

Windows 验证使用 Python 3.11 或更新版本、Paramiko、cryptography、MCP Python SDK 和支持离屏渲染的 GPU。主程序和 IronRDP 辅助程序各用独立的 Cargo 锁文件。主程序使用 `rune-ui,remote-mcp,remote-desktop`。如需切换缓存，构建脚本支持 `-MainBuildDir`、`-RdpCargoHome` 和 `-RdpBuildDir`，测试脚本使用 `CARGO_TARGET_DIR`、`CARGO_BUILD_BUILD_DIR`、`--rdp-cargo-home` 和 `--rdp-build-dir`。可用 `XT_BASH` 指定 Git Bash 的完整路径。

```powershell
python -B .\scripts\test-rune-windows.py --check-debug
# 将下行路径替换为上一步本次运行打印出的 report.json。
python -B .\scripts\package-rune-windows.py .\target\rune-checks\<run>\report.json
```

本地 Docker 正在使用 Linux 引擎时，还可用真实 OpenSSH、Bash 和 x11vnc 服务端复验。首次构建两个测试镜像需要访问 Alpine 软件源。构建只发送 Dockerfile，测试进程不会自动拉取镜像。

```powershell
Get-Content -Raw .\tests\fixtures\rune-linux.Dockerfile | docker build --pull=false --tag xenterm-rune-lab:alpine-sshd -
Get-Content -Raw .\tests\fixtures\rune-vnc.Dockerfile | docker build --pull=false --tag xenterm-rune-lab:alpine-vnc -
python -B .\scripts\test-rune-windows.py --check-debug --linux-ssh --linux-vnc
```

测试脚本只接受本机 Docker 管道或 Unix 套接字。每轮创建独立的 Linux 容器、配置目录和一次性公钥，SSH 仅发布到 127.0.0.1 随机端口。主机公钥从本轮容器中直接取得，写入临时 known_hosts。VNC 测试端在独立的 Xvfb 虚拟显示器上运行 Tk 测试应用，使用一次性密码。两种镜像都不挂载工作目录，测试结束后移除本轮容器。镜像可供复测使用。

同时传入 `--linux-ssh --linux-vnc` 会额外验证单跳和双跳 VNC。在双跳场景中，先关闭待确认的主机指纹弹窗所在标签、拒绝下一次指纹请求、触发一次禁止转发，再用正确路由重连。各跳只允许访问指定的下一级端点，VNC 只在容器网络命名空间内监听。宿主机的同端口探针检查直连尝试。单独使用 `tests/rune_linux_vnc_e2e.py --test-exe <Rust 测试程序路径> --ssh-hops 16` 可复验链路上限，此时应先将 `XT_VISUAL_DIR` 指向独立的截图目录。

每次运行会创建独立的 `target\rune-checks\<run>` 目录。先核对提交、程序版本、两份程序的 SHA-256 和临时配置，再运行常规测试。需要 GPU 或独立配置的测试单独启动。任意一步失败后保留已生成的日志，`report.json` 的状态为 `failed`。报告只适用于记录的提交和可执行文件。

打包脚本从已验证文件中选取主程序、RDP 辅助程序、启动器与许可证，写入 `README.txt` 和 `BUILD.json`。压缩包完整解压后，重新核对文件摘要、主程序版本、空白配置路径和 RDP 子进程握手。输出在 `target\rune-preview\packages`，附 SHA-256 文件。此操作不创建 Git 标签或 GitHub Release。

## 界面基准

在本机运行的 XTerminal 中，连续两次将右下角拖到最小边界，记录实际窗口尺寸。再操作连接树、表格滚动条和新建 SSH 表单，记录交互前后的控件位置。以下窗口尺寸均按逻辑点计。DPI 由 Rune 原生窗口处理。所有自动生成的图使用隔离数据，用户截图和配置不进入版本库或预览包。

| 操作 | 预期结果 |
| --- | --- |
| 向内拖动主窗口边角 | 最小客户区为 700 × 500，在 125% 下对应约 875 × 625 物理像素。窗口边框不计入客户区。 |
| 拉窄、再拉宽 | 默认连接树占窗口宽度约 20%，最窄时宽 140。手动设置过的分栏宽度暂时受限，拉宽后恢复。 |
| 拖动表格底部滑块 | 中间数据列横向移动。左侧选择框和右侧连接、编辑、更多操作固定。收起再展开连接树仍能操作已滚动的列表。 |
| 在 700 × 840 窗口新建 SSH | 对话框宽 684、高 657。左侧分区定位同一长表单，标题和底部操作固定。用户名、密码同排，地址与端口同排。 |
| 在 700 × 500 窗口切换 SSH 面板 | 保留一侧面板和终端，检查 `stty size` 与实际 PTY 行列数一致。切换面板后继续输入，检查中英文光标、IME 锚点及已输入内容。 |

### 原生 Linux 窗口

在隔离的 Linux 桌面测试容器内准备 Xvfb、Openbox、xauth、xprop、xwininfo、ImageMagick、Python Pillow、Noto CJK 和 Mesa Vulkan 软件渲染器。以普通用户运行以下脚本。它会为每个缩放比例创建独立的虚拟显示器和测试配置，不使用宿主桌面。

```sh
python3 tests/rune_native_window_e2e.py --exe target/debug/xenterm --output /tmp/rune-native
```

Openbox 请求 320 × 240 的小窗口。脚本从已映射的 Rune 窗口读取 `WM_NORMAL_HINTS` 和实际客户区尺寸，分别核对 100%、125%、150%、200% 对应的 700 × 500、875 × 625、1050 × 750、1400 × 1000，比较首帧和稳定帧的中文标题与连接按钮，并输出 `x11-sizes.json` 和窗口图。此项独立于 Windows 离屏报告。

安装 `xdotool` 后可以追加连接树操作。用独立目录保留两次运行的截图。

```sh
python3 -B tests/rune_native_window_e2e.py --exe target/debug/xenterm --output /tmp/rune-tree --tree
```

脚本核对新建虚拟显示器的授权文件和窗口进程，再在这个显示器内发送鼠标及键盘事件。测试用 Alpha 同时出现在收藏、最近、常用和 Lab，Beta 初始在 Ops。逐步检查截图里的选中条位置、连接按钮数量和工具栏。

- 依次点四处 Alpha，只有点击的入口高亮。再次点当前组收起，右侧连接列表保持不变。
- 全选 Lab 后长按 Beta 并拖入 Lab，批量工具栏消失，只有新位置的 Beta 高亮。收起后高亮回到 Lab，展开后回到 Beta。
- 用 Shift 选择两行，切换到 VNC 再回到 SSH，旧的批量选择和行底色都应消失。
- 取消最后一条收藏后按回车，收藏页应保持空列表。Rune 事件测试另检查行焦点、范围起点与打开的标签。

每个缩放比例的操作记录写入 `x11-sizes.json` 对应的 `tree` 数组，截图名中包含比例和操作名。只有四档全部完成才写出汇总。

在同一隔离环境中安装 Python Paramiko 后可以实测 SSH 窗口。测试服务只监听容器回环地址，使用临时令牌和独立的主机公钥记录，PTY 对端只处理固定测试指令。此测试不需要登录业务主机。

```sh
python3 -B tests/rune_native_window_e2e.py --exe target/debug/xenterm --output /tmp/rune-ssh-window --ssh
```

脚本点击连接按钮，输入 `ls`、`pwd` 和连续字符，再按方向键、退格和 Ctrl+U。它将原生窗口放大到 1040 × 690 逻辑像素，再请求缩至低于最小尺寸，核对每行实际绘制的光标边框与输入字符的占位。每档记录 12 个画面。原生测试由行首提示符测量相对位移，Rune 离屏测试则用终端视口及 VT 行列计算绝对坐标，两者分别报告。

### 分屏与焦点

进入已连接的 SSH、Telnet 或本机终端后，使用工具栏、终端右键菜单或快捷键创建分屏。Windows 和 Linux 用 Ctrl+2 向右切分、Ctrl+3 向下切分，macOS 用 Cmd+2 和 Cmd+3。运行中的全屏程序启用鼠标报告时，右键仍交给该程序。串口和远程桌面不开放重复 PTY。

每个窗格单独创建 PTY，有独立的终端历史、命令草稿、查找、字号和 SFTP 目录。通过点击或 Ctrl+Tab 切换。拖动分隔条调整比例，双击分隔条恢复均分。用放大按钮暂时查看单个窗格。Ctrl+Shift+W 关闭当前窗格，Ctrl+W 保留给 Shell。连接中心仍按原配置定位，不添加用于分屏的虚假连接。批量命令确认时每个目标只显示一个具体窗格，改变目标或重连后需要重新核对。

新窗格沿用已验证的目标、代理和跳板链。额外的 PTY 不重复启动保存的转发，也不重放登录自动响应。关闭原窗格不会自动把其监听端口移交给其他窗格。需要恢复转发时在隧道页明确点击连接。

右键选择「保存当前分屏布局」可为这个连接保存分屏的方向、比例与当前窗格序号，不记录命令或工作目录。只有一个已连接窗格时，右键菜单的「恢复分屏布局」显示恢复后的窗格数。点击后才新开其余 PTY。一次最多恢复 16 个窗格。若保存后的目标、账号或跳板与本次已连接的目标不同，先核对连接配置。删除连接也会移除其布局。

在前述安装了 Paramiko 的隔离环境中运行原生输入检查。

```sh
python3 -B tests/rune_native_window_e2e.py --exe target/debug/xenterm --output /tmp/rune-panes --panes
```

### 原生 RDP 窗口

沿用 Linux 原生窗口环境，另装 Debian 12 的 `freerdp2-shadow-x11`、`winpr-utils`、`openssl` 和 `python3-tk`。先在容器内编译与主程序同一提交的辅助程序，两者放在同一目录。测试时容器只保留回环网络，使用独立的可写临时目录，不挂载宿主显示器和用户配置。

```sh
cargo build --locked --manifest-path tools/rdp-client/Cargo.toml --target-dir target/rdp-worker
install -m 700 target/rdp-worker/debug/xenterm-rdp target/debug/xenterm-rdp
python3 -B tests/rune_native_window_e2e.py --exe target/debug/xenterm --output /tmp/rune-rdp --rdp
```

测试为服务端和客户端分别启动带独立授权的 Xvfb。服务端使用临时账户和证书，只接受 NLA。测试先要求辅助程序拒绝无信任根的连接，再只对本次 XenTerm 子进程设置 `SSL_CERT_FILE`。测试不修改系统证书库。临时身份使用 WinPR 的测试工具初始化，测试进程退出时由临时目录一并清理。

每档缩放检查 12 个状态。校验远端色块实际渲染宽度、只读时没有鼠标或键盘输入、恢复控制后只收到一次按下、释放和回车、关闭标签后辅助进程退出。每档结果在 `x11-sizes.json` 的 `rdp` 数组中。此项覆盖 Linux 上的 IronRDP 与 FreeRDP 互操作。实际 Windows 域登录、系统信任库、剪贴板和设备重定向需另行验证。

### 宽窗口像素基准

宽窗口另保留以下像素基准，作为布局和渲染回归检查。

| 125% 缩放下的部位 | 验证目标 |
| --- | --- |
| 连接中心原图尺寸 | 2115 × 1426 |
| 顶栏、协议栏 | 高 54 和 60 像素 |
| 连接树右边界、表格起点 | 横坐标 423，表格从 (428, 172) 开始 |
| 控制台按钮 | (63, 11)，40 × 43 像素，图标有中英文可访问名称 |
| 中文悬停提示 | (51, 68)，65 × 40 像素，箭头对齐控制台图标中心 |
| 连接按钮 | 首行从 (1903, 242) 开始，62 × 40 像素，连续 13 行的行距为 65 像素 |
| 面板和表格边界 | 主分隔线 `#45474b`，表格行间线 `#323438`，表头 `#15171a` |

`visual\index.html` 在本地打开。可切换原尺寸和 200% 放大、拖框测量、加载同尺寸参考图对比。标记为「示例数据」的场景使用虚构连接、文件和监控数据。标记为「本机回环」的画面由隔离协议测试产生。检查离屏结果时请以本次运行目录为准。

## 功能覆盖

### 连接中心
- 协议页签支持 SSH、RDP、Telnet、隧道和 VNC。
- 协议管理支持拖拽排序、显示开关和至少保留一个协议。
- 协议顺序、隐藏协议、侧栏宽度和连接表格列设置按连接中心显示配置保存。
- 长分组名截断时保留连接数量。手动拉宽树后，空间不足时本地仓库和云端仓库入口缩成带提示的图标。
- 终端侧栏跟随活动会话的协议。点击分组名或箭头切换折叠，不改变连接中心正在查看的分组或选中行。
- 搜索范围变化、清空跨组筛选、取消收藏和切换协议后，键盘焦点不能留在已隐藏的行上。切换协议保留有效单选，结束批量选择。
- 连接表支持列显示、列顺序、列宽、排序和右键列菜单。
- 点击分组名称选中并展开，再点同一个分组收起，第三次点击重新展开。收起仅隐藏树中的子项，保留右侧列表、选中连接和下级分组各自的折叠状态。点击左侧箭头可单独切换展开状态，无需切换当前分组。
- 同一连接可同时出现在「收藏」「最近」「常用」和所属分组。左侧只标记一个当前位置，优先保留实际点中的入口。父分组收起时标记转到可见的上级。右侧用灰色定位行，复选框单独表示批量操作，蓝色提示拖拽落点。按 Esc 或点击最后一行下方的空白处可清除行选择，仍保留当前筛选。
- 左侧连接树支持长按拖拽到分组，目标会高亮并显示移动提示。深层分组不会因固定深度而消失。
- 右键菜单支持连接、编辑、收藏、复制地址、复制副本、移动分组和删除。
- 多选连接支持复制、移动、复制副本、删除和打开多个标签。窄窗口会收纳批量操作。
- 复制连接信息只包含公开白名单字段，不包含凭据、私钥、代理地址、备注或触发响应。
- 全局搜索支持连接、分组、快捷命令和设置。Ctrl+Shift+F 打开全局搜索。连接中心中 Ctrl+K 也可打开全局搜索。
- 输入 ssh demo@example.org:2222 等完整地址后可以打开预填表单，仍需人工检查和保存。

### 终端、资源和快捷命令
- 终端输入、查找、滚轮回看、IME、选择、光标和粘贴确认已接入 Rune 视口。每个标签保有自己的命令草稿、查找框和缩放。粘贴等待剪贴板返回期间，后续按键保持原输入顺序。
- 资源卡片使用已有 ResourceStats 数据，支持 CPU、内存、交换分区、网卡和挂载点明细。
- 资源状态按会话和 generation 隔离。隐藏地址时会遮蔽主机名、用户、网卡名和挂载路径。
- 快捷命令支持搜索、分组树、折叠、新建、编辑、移动、重命名和删除。点击命令只填入终端输入框，不自动执行。
- 并发会话要求目标标签已连接，在确认页重新核对目标后才发送。连接状态变化会阻止过期发送。

### 连接编辑、SFTP、隧道和远程桌面
- 代理、初始化、跳板机和转发编辑页面按窄窗口重排，长内容独立滚动，底部操作固定。
- SSH 连接可单独设置超时、心跳间隔和终端类型。超时范围为 100 至 300000 毫秒，心跳范围为 1000 至 3600000 毫秒。留空沿用 15 秒网络阶段超时和 30 秒心跳，默认 TERM 为 `xterm-256color`。
- 启用「禁用代理」后，该 SSH 连接忽略环境代理。显式代理与该开关互斥。多级跳板保留每一跳的连接设置，由最外层跳板决定 TCP 代理路径。
- Host Key、登录凭据、MFA 和粘贴确认使用 Rune Kit Dialog，并按会话和 generation 隔离。
- SFTP 路径栏的链条图标控制是否跟随终端目录。关闭后仍记录本标签最新的工作目录，开启时立即定位。拖放和上传使用排他创建，传输队列支持进度、失败重试和取消。
- 隧道管理支持保存规则、动态 SOCKS5、本地转发和远程转发入口。
- VNC worker 代码包含 RFB 握手、ServerInit、Raw framebuffer、CopyRect、键鼠、滚轮、剪贴板和断线事件。
- RDP 登录界面使用独立 IronRDP 辅助程序。

## 关键交互和验收范围

| 场景 | 复验方法 |
| --- | --- |
| 多语言 | 设置菜单切换简体中文和 English。控制台图标、工具提示、弹窗与权限开关保留相同控件标识。自定义主机名、文件名和终端输出保留原文。 |
| 终端快捷键 | Ctrl+F 打开当前终端查找，Ctrl+Shift+F 全局搜索，Ctrl+K 在连接中心打开快速连接。Ctrl+=、Ctrl+-、Ctrl+滚轮调整当前标签字号，Ctrl+0 还原。 |
| 终端光标 | 使用同一物理像素网格定位文字、光标、选区、IME 和 PTY。六档缩放覆盖 100%、125%、约 133%、150%、175% 和 200%，包含粗体、ANSI、中文及组合字符。检查 `visual\caret-metrics.csv` 的 54 个字形位置和 `ssh-and-sftp.log` 的实际光标坐标。 |
| SSH 与输入 | 两条真实回环 SSH 会话连接到一次性 Paramiko 测试端。受控行编辑器只识别测试命令。检查回显、颜色、光标、缩放、备用屏幕、窗口调整、焦点、断线重连及标签切换。Windows 本地控制台通过 ConPTY 运行 CMD。 |
| OpenSSH 与 Bash | 用 `--linux-ssh` 从 Rune、CLI 和 stdio MCP 分别访问临时 Linux 容器。检查 Bash、中文输入、SFTP 目录跟随及暂停、系统资源、`stty size`、6,000 行中文输出后的输入与光标和关闭会话。 |
| Telnet | 本机 TCP 测试端验证选项协商、NAWS 尺寸、被协商报文分开的 GBK 中文、按键回传和正常关闭。 |
| 剪贴板 | 在离屏宿主中注入测试文本，验证异步粘贴的顺序、多行确认与取消、括号粘贴编码以及切换标签后丢弃迟到回调。不会访问系统剪贴板。 |
| SFTP | 使用内存远端文件和临时下载目录。验证打开、编辑、保存、改名、重读、确认删除、中文文件拖放、首次失败后重试、远端同名保护、下载保留两份、取消清理和 262,400 字节逐字节比对。队列截图中的失败来自故意重复上传。 |
| VNC | 本机 RFB 3.8 端验证免密登录、Raw 更新、只读、增量刷新、整屏刷新和关闭握手。`--linux-vnc` 通过实际 x11vnc 验证弹窗登录、数据库未留密码、真实点击与回车后的远程画面变化。只捕获空白登录框。 |
| RDP | 独立 IronRDP 工作区测试客户端平台、强制 NLA 和证书策略等登录配置。可通过双 Xvfb 验证实际登录、显示、输入及会话回收，未用真实 Windows 账户登录。 |
| CLI 与 MCP | 测试实际预览程序的命令、代理、两级跳板、阶段超时、动态 SOCKS、配置迁移、执行历史、权限撤销、stdio 和两个 HTTP MCP 协议版本。只用本机回环和临时身份。 |

## 尚需在专门环境验证的项目

- Windows 真实桌面焦点、原生输入法候选窗、跨显示器拖动和系统剪贴板。离屏测试使用真实 Rune 渲染与合成事件。
- 更多 Linux 发行版、用户自定义登录脚本和复杂的全屏应用。实体串口、交换机 Telnet 和完整 RDP 登录尚未完成外部设备验收。
- VNC 桌面会话可选择显式 SOCKS5、SOCKS5H、HTTP CONNECT 或 1 至 16 个 SSH 跳板。代理和跳板互斥。跳板传输使用各跳 SSH 主机验证、登录和 `direct-tcpip` 通道。RDP 尚不支持跳板或代理，指定路由会阻止直连。实际 Windows RDP 服务器和外部代理环境仍需独立验收。
- 开发包无正式更新渠道。进度、重启和失败恢复使用离线测试覆盖，真实下载安装和重启需在对应发布渠道单独验证。
- 保留 XenTerm 的自动化入口和品牌。XTerminal 的商业账号、云服务、特定字体及所有平台交互未作等同声明。
