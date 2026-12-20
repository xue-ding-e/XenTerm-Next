# Repository instructions for AI contributors

Read [CONTRIBUTING.zh-CN.md](CONTRIBUTING.zh-CN.md) or its
[English version](CONTRIBUTING.md) before editing or submitting work. That guide is
the source for community collaboration and verification practices; this file is
an entry point, not a separate policy.

- Before changes, commits or publication, verify the checkout, remotes, current
  branch, authorized repository and PR base/head. An issue's source repository does
  not by itself identify the repository to fix or grant permission to modify it.
  Resolve conflicting targets before writing; keep unrelated worktrees untouched.
- Follow the guide's Chinese-first communication, topic grouping, dependency/API
  checks, truthful verification and submitter-owned Draft → Ready workflow. Read
  relevant scoped instructions and preserve useful comments and existing work.
- For branch updates and integration, read the
  [linear-history proposal](CONTRIBUTING.md#proposed-linear-history-and-migration-policy)
  ([中文](CONTRIBUTING.zh-CN.md#线性历史与迁移政策提案)). Respect its adoption status:
  a proposal is not evidence of upstream acceptance. Repository-local adoption
  does not authorize rewriting shared history, changing access or bypassing rules.
- Historical migration is separate maintenance work with explicit scope and
  authorization. Use the guide's backup, mapping, tree-equivalence, release-freeze,
  exact-lease and new-commit verification gates; do not apply it as a side effect
  of an ordinary PR. If required access is missing, explain the action, target and
  permission and ask before expanding access.
- If another tool needs a rules entry point, link it here or to the guide instead
  of copying policy text. Keep both guide languages aligned when policy changes.

## Independent repository branch entry point

For `xue-ding-e/XenTerm-Next`, first read the [branch policy](CONTRIBUTING.md#independent-repository-branch-policy-xue-ding-exenterm-next) ([中文](CONTRIBUTING.zh-CN.md#独立仓库的分支约定xue-ding-exenterm-next)). Before writing, check that the target is XenTerm Next and use the matching linear product branch. Keep separate commits for independent features and squash only same-feature fixups. `upstream-main` is an unchanged official mirror and retains the official graph. A fetch never authorizes integrating or overwriting custom work.

## Dual-product maintenance for XenTerm Next

The owner confirmed concurrent GPUI and Flutter maintenance on 2026-11-02. Keep the GPUI product on `main` and the Flutter product on `flutter-next`; maintain both executables and installer paths. Flutter must cover GPUI features and Next-specific enhancements and pass installation, upgrade, uninstall, configuration compatibility and actual-use acceptance before replacing GPUI. A successful build or partial test suite is not replacement acceptance.

Evaluate upstream fixes independently for the relevant architecture. The `upstream-main` mirror and drift reports do not authorize replacing either maintained product tree or dropping custom features. Preserve original authorship and licenses. See [the dual-product goal](https://github.com/xue-ding-e/XenTerm-Next/issues/17) for separate evidence and outstanding acceptance work. Release publication and production deployment remain separate authorization scopes.

## Local Windows runtime and automation parity

- Windows 本机 SSH、SFTP、远端命令、动态隧道和日志读取的唯一默认入口是已核实的 `runtime\current\xenterm.exe` 加显式 `--data-dir <workspace>\data`，并通过 CLI 先核对会话 ID。 不要用裸 `xenterm.exe --help` 做 CLI 探针，它可能启动 GUI 并触发无关的 legacy profile recovery 日志；使用 `cli help` 或 `--config-info`。ChatGPT 应用连接、OAuth、WSL 入口、标准 OpenSSH 和外部 SSH JSON 都不是本机任务的默认兜底来源。MCP 只能在用户明确要求时作为同一 `src/automation/` 能力层的显式适配器使用。
- `C:\Users\78140\.ssh\mcp\ssh-mcp-servers.json` 等外部 SSH 配置文件不属于 XenTerm 活动 profile，不能声称已被 GUI、CLI 或 MCP 自动读取。需要使用其中的连接时，必须经过受控导入或按稳定 ID 写入 XenTerm profile，并先做 dry-run 与连接验收。
- Keep exactly one active Windows GUI runtime at `<workspace>\runtime\current\xenterm.exe`, using the existing `<workspace>\data` profile. `runtime\pending` is a temporary handoff package. A successful update removes obsolete runtime packages after moving any embedded `config` directory into a timestamped `maintenance\runtime-profile-backup-*` directory. Never delete `data`, `secret.key`, `sessions.db`, `known_hosts`, or an embedded profile without preserving it in a verified recovery directory.
- Do not keep ad-hoc versioned GUI executables as active launch targets. Build caches and evidence directories may remain only when they are clearly outside the active runtime and are not referenced by shortcuts or MCP configuration. Shortcuts and MCP launchers must point to `runtime\current\xenterm.exe` with the intended `--data-dir`.
- Every remote, proxy, SFTP, forwarding, or tunnel capability exposed in GPUI must have a shared implementation under `src/automation/`, a CLI adapter, an MCP schema and dispatcher entry, and tests for both adapters. Dynamic SOCKS5 tunnel lifecycle currently includes CLI foreground ownership and MCP start/ensure/status/release tools. A GUI-only network operation is incomplete until this parity is added or the capability is explicitly documented as local-only.
- Before declaring local delivery complete, verify the active runtime BUILD metadata, the configured profile path, the shortcut target, and the CLI/MCP tool list. Keep the running GUI process on the active runtime only.

