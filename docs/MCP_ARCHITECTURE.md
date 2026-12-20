# XenTerm MCP 架构说明

## 结论先说

XenTerm 的本机 CLI 不依赖 MCP。CLI 直接启动同一个 `xenterm.exe`，读取指定的
`--data-dir`，通过共享 `automation::call` 执行 SSH、SFTP 和动态隧道操作。

本机 stdio MCP 是另一种适配器。MCP 客户端启动：

```text
xenterm.exe --data-dir <profile> mcp serve
```

子进程通过 stdin/stdout 收发 JSON-RPC。这个 stdio 进程在本机运行，不会出现在远端
Linux 主机的 `ps` 输出中。远端 `ps` 里看到的业务进程与 XenTerm 的本机 stdio
transport 是两件事。

## 当前分层

```text
GUI / CLI / MCP
       |
       v
src/automation/impls/tools.rs   共享参数校验、权限门禁、执行和审计
       |
       +-- src/ssh
       +-- src/sftp
       +-- src/tunnel
       +-- src/config
```

工具的 JSON schema 属于 MCP adapter。稳定的能力名称和分组位于共享
`src/automation/impls/catalog.rs`，CLI 和 MCP 都可以读取同一目录。这样新增一个
远程、代理、SFTP 或隧道能力时，不能只增加一个 GUI 按钮或只增加一个协议工具。

当前目录分为：

| 分组 | 范围 |
| --- | --- |
| `core` | 访问策略、会话目录、工具目录 |
| `commands` | 非交互式 SSH 命令 |
| `files` | SFTP 浏览、读取、传输和变更 |
| `tunnels` | 动态 SOCKS5 隧道生命周期 |
| `configuration` | 保存会话的预览导入和显式导出 |

CLI 可以直接查看目录，命令如下。

```powershell
xenterm --data-dir D:\path\to\data cli tools --json
```

## 渐进式工具加载

默认兼容模式保持现有行为，完整暴露全部强类型工具。它适合还没有实现渐进式加载的
MCP 客户端。

明确支持该功能的客户端可以使用：

```json
{
  "command": "D:\\path\\to\\xenterm.exe",
  "args": ["--data-dir", "D:\\path\\to\\data", "mcp", "serve", "--tool-mode", "progressive"]
}
```

渐进模式按下面的流程工作。

1. 初始化时只暴露 `core` 分组。
2. 客户端调用 `list_tool_groups` 查询可用分组。
3. 客户端调用 `load_tool_group` 加载所需分组。
4. XenTerm 更新当前进程的工具集合。
5. XenTerm 发送 `notifications/tools/list_changed`。
6. 客户端重新调用 `tools/list`，再使用新出现的强类型工具。

加载分组只改变工具发现范围，不改变访问策略，也不会自动连接服务器。`run_command`、
删除文件、覆盖文件和隧道启停仍然保留独立 schema、权限描述和审计名称。

`tools/list` 使用标准 MCP 稳定游标分页。默认目录当前少于一页，所以兼容模式下通常
仍然只返回一个响应。目录未来增长后，客户端可以按照 `nextCursor` 继续读取，不需要
修改 XenTerm 的操作接口。

## “MCP 2.0”到底指什么

MCP 官方按日期给协议版本。没有一个所有实现都统一使用的单独 `MCP 2.0` 版本号。
当前实现主要参考下面的资料。

- [MCP 2025-11-25 工具规范](https://modelcontextprotocol.io/specification/2025-11-25/server/tools)
- [官方 Rust SDK](https://github.com/modelcontextprotocol/rust-sdk)
- [rmcp 3.x 迁移说明](https://github.com/modelcontextprotocol/rust-sdk/discussions/969)

`2025-11-25` 已经定义了工具能力声明、`tools/list` 分页和
`notifications/tools/list_changed`。XenTerm 当前 stdio 和 HTTP 入口都继续兼容该版本，
并在本次改造中实现了分页和渐进加载所需的兼容子集。

`2026-07-28` 和 rmcp 3.x 还涉及无状态协议核心、每次请求的协议元数据、缓存提示、
`server/discover`、任务扩展和新的 Streamable HTTP 生命周期。这些内容不能只替换一个
Cargo 版本号。当前 HTTP adapter 对 rmcp 2.2 的会话、SSE 帧边界、OAuth 和超时清理有
明确的本地约束，因此 rmcp 3.x 升级应作为独立变更，在隔离工作树中完成 API 迁移、
传输回归和远程 MCP 合规验证。

## 使用建议

- 本机脚本、CI、排查和代理操作优先使用 CLI。它不需要 OAuth，也不需要注册 MCP。
- 需要 ChatGPT 或其他 AI 客户端自动发现工具时，使用本机 stdio MCP。这个连接器不需要
  远程 OAuth，客户端只需要能够启动本机进程并访问本机 profile。
- 只有把 MCP 服务通过 HTTP 暴露给另一台机器或云端客户端时，才进入 OAuth、HTTPS
  reverse proxy 和独立服务 profile 的部署范围。
- 不要把 `xenterm mcp serve` 的 stdio 子进程、远端 SSH 业务进程和 ChatGPT 的 OAuth
  连接器混成一个问题。它们有不同的进程、权限和故障边界。
