//! Local integration settings. Copying a launch command never starts a server.
use super::*;
use crate::config::McpAccessMode;
use rune_kit::{Dialog, Switch};
use std::path::Path;

/// Keep restricted preferences even when full mode masks them. A failed save
/// must also restore whether a legacy profile had an explicit mode at all.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Policy {
    enabled: bool,
    mode: Option<McpAccessMode>,
    saved: bool,
    commands: bool,
    files: bool,
    log: bool,
}

impl Policy {
    fn read(store: &ConfigStore) -> Self {
        let c = &store.cache;
        Self {
            enabled: c.mcp_enabled,
            mode: c.mcp_access_mode,
            saved: c.mcp_use_saved_credentials,
            commands: c.mcp_allow_commands,
            files: c.mcp_allow_file_transfers,
            log: c.mcp_execution_log_enabled,
        }
    }

    fn write(self, store: &mut ConfigStore) {
        store.set_mcp_enabled(self.enabled);
        store.cache.mcp_access_mode = self.mode;
        store.set_mcp_use_saved_credentials(self.saved);
        store.set_mcp_allow_commands(self.commands);
        store.set_mcp_allow_file_transfers(self.files);
        store.set_mcp_execution_log_enabled(self.log);
    }

    fn full(&self) -> bool {
        self.mode
            .map_or(self.saved && self.commands && self.files, |mode| {
                mode == McpAccessMode::Full
            })
    }
}

pub(super) struct Draft {
    original: Policy,
    value: Policy,
    feedback: Option<(&'static str, bool)>,
}

#[derive(Clone, Copy)]
pub(super) enum Launch {
    Cli,
    Mcp,
}

fn path_text(path: &Path) -> Option<String> {
    let path = path.to_str()?;
    if path.is_empty() || path.chars().any(char::is_control) {
        return None;
    }
    #[cfg(windows)]
    if let Some(rest) = path.strip_prefix(r"\\?\") {
        return Some(match rest.strip_prefix(r"UNC\") {
            Some(share) => format!(r"\\{share}"),
            None => rest.to_string(),
        });
    }
    Some(path.to_owned())
}

fn quoted(value: &str) -> String {
    #[cfg(windows)]
    let escaped = value.replace('\'', "''");
    #[cfg(not(windows))]
    let escaped = value.replace('\'', "'\\''");
    format!("'{escaped}'")
}

fn payload(action: Launch, exe: &Path, folder: &Path) -> Option<String> {
    if !(exe.is_absolute() && folder.is_absolute()) {
        return None;
    }
    let command = path_text(exe)?;
    let profile = path_text(folder)?;
    match action {
        Launch::Cli => {
            let invoke = if cfg!(windows) { "& " } else { "" };
            Some(format!(
                "{invoke}{} --data-dir {} cli help",
                quoted(&command),
                quoted(&profile)
            ))
        }
        Launch::Mcp => serde_json::to_string_pretty(&serde_json::json!({
            "mcpServers": {
                "xenterm": { "command": command, "args": ["--data-dir", profile, "mcp", "serve"] }
            }
        }))
        .ok(),
    }
}

impl State {
    pub(in crate::rune_ui) fn open_integration(&mut self) {
        self.manager.popup = None;
        let value = Policy::read(&self.store.borrow());
        self.manager.integration = Some(Draft {
            original: value,
            value,
            feedback: None,
        });
    }

    fn close_integration(&mut self) {
        self.manager.integration = None;
    }

    fn save_integration(&mut self) {
        let Some(draft) = self.manager.integration.as_mut() else {
            return;
        };
        let mut store = self.store.borrow_mut();
        if draft.original != Policy::read(&store) {
            draft.feedback = Some((
                t(
                    "设置已变更，请重新打开。",
                    "Settings changed. Reopen this dialog.",
                ),
                false,
            ));
            return;
        }
        if draft.value != draft.original {
            draft.value.write(&mut store);
            if store.save().is_err() {
                draft.original.write(&mut store);
                draft.feedback = Some((
                    t(
                        "无法保存，已还原原有权限。",
                        "Save failed. Previous permissions restored.",
                    ),
                    false,
                ));
                return;
            }
        }
        self.manager.integration = None;
    }

    pub(super) fn copy_launch(&mut self, action: Launch, tx: &mut Tx) {
        self.manager.popup = None;
        let command = std::env::current_exe().ok().and_then(|exe| {
            let store = self.store.borrow();
            payload(action, &exe, store.path.parent()?)
        });
        let Some(command) = command else {
            let reason = t(
                "无法识别程序或配置目录。",
                "Cannot identify the app or its profile.",
            );
            if let Some(d) = self.manager.integration.as_mut() {
                d.feedback = Some((reason, false));
            } else {
                self.manager.show_notice(reason);
            }
            return;
        };
        tx.copy_then(command, move |s: &mut State, result, _| {
            if let Some(d) = s.manager.integration.as_mut() {
                let msg = match (action, result.is_ok()) {
                    (Launch::Cli, true) => t("已复制 CLI 命令。", "CLI command copied."),
                    (Launch::Mcp, true) => t("已复制 MCP 配置。", "MCP configuration copied."),
                    (_, false) => t("无法写入剪贴板。", "Could not write to clipboard."),
                };
                d.feedback = Some((msg, result.is_ok()));
            }
        });
    }
}

fn option(
    kit: &Kit,
    key: &'static str,
    label: &'static str,
    height: f32,
    value: bool,
    locked: bool,
    toggle: impl Fn(&mut Policy) + 'static,
) -> El {
    row()
        .w_full()
        .h(height)
        .items_center()
        .gap(12.)
        .child(rule())
        .child(
            text(label)
                .min_w(0.)
                .grow(1.)
                .truncate()
                .help_when_truncated(label)
                .font(kit.ty.ui)
                .color(if locked { quiet() } else { ink() }),
        )
        .child(
            Switch::new(value)
                .flat()
                .hide_label()
                .label(label)
                .track_on_color(green())
                .on_toggle(move |s: &mut State| {
                    if let Some(d) = s.manager.integration.as_mut().filter(|_| !locked) {
                        toggle(&mut d.value);
                        d.feedback = None;
                    }
                })
                .build(kit)
                .key(key)
                .disabled(locked),
        )
}

pub(super) fn overlay(state: &State, kit: &Kit, size: (f32, f32), layers: &mut Vec<El>) -> bool {
    let Some(draft) = state.manager.integration.as_ref() else {
        return false;
    };
    let value = draft.value;
    let full = value.full();
    let compact = size.1 < 580.;
    let mut modal = kit.clone();
    let mut metrics = kit
        .metrics
        .dialog
        .unwrap_or_else(|| rune_kit::DialogMetrics::kit(kit));
    metrics.radius = 8.;
    metrics.padding = if compact { 10. } else { 16. };
    modal.metrics.dialog = Some(metrics);
    let height = if compact { 29. } else { 37. };
    let mut actions = if size.0 < 414. {
        col()
    } else {
        row().items_center()
    };
    for (action, key, label) in [
        (
            Launch::Cli,
            "copy-cli",
            t("复制 CLI 命令", "Copy CLI command"),
        ),
        (
            Launch::Mcp,
            "copy-mcp",
            t("复制 MCP 配置", "Copy MCP config"),
        ),
    ] {
        actions = actions.child(
            tool(label, &glyphs::COPY)
                .on_press(move |s: &mut State, tx: &mut Tx| s.copy_launch(action, tx))
                .build(kit)
                .key(key)
                .h(32.)
                .grow(1.)
                .min_w(0.),
        );
    }
    let hint = if !value.enabled {
        t(
            "MCP 已关闭。复制配置不会启动服务或授予权限。",
            "MCP is off. Copying settings does not start a server or grant access.",
        )
    } else if full {
        t("完整访问允许使用已保存的凭据、执行命令和传输文件。仅授权可信客户端。",
          "Full access allows saved credentials, commands and file transfers. Use trusted clients only.")
    } else {
        t(
            "仅允许选中的操作。保存后生效。",
            "Only selected permissions apply after saving.",
        )
    };
    let choices = col()
        .w_full()
        .child(option(
            kit,
            "ai-enabled",
            t("启用 MCP", "Enable MCP"),
            height,
            value.enabled,
            false,
            |d| d.enabled = !d.enabled,
        ))
        .child(option(
            kit,
            "ai-full",
            t("完整访问", "Full access"),
            height,
            full,
            !value.enabled,
            |d| {
                d.mode = Some(if d.full() {
                    McpAccessMode::Restricted
                } else {
                    McpAccessMode::Full
                });
            },
        ))
        .child(option(
            kit,
            "ai-credentials",
            t("使用已保存的凭据", "Use saved credentials"),
            height,
            full || value.saved,
            full || !value.enabled,
            |d| {
                d.mode = Some(McpAccessMode::Restricted);
                d.saved = !d.saved;
            },
        ))
        .child(option(
            kit,
            "ai-commands",
            t("执行命令", "Run commands"),
            height,
            full || value.commands,
            full || !value.enabled,
            |d| {
                d.mode = Some(McpAccessMode::Restricted);
                d.commands = !d.commands;
            },
        ))
        .child(option(
            kit,
            "ai-files",
            t("传输文件", "Transfer files"),
            height,
            full || value.files,
            full || !value.enabled,
            |d| {
                d.mode = Some(McpAccessMode::Restricted);
                d.files = !d.files;
            },
        ))
        .child(option(
            kit,
            "ai-log",
            t("记录执行历史", "Record execution history"),
            height,
            value.log,
            false,
            |d| d.log = !d.log,
        ));
    let info = if compact {
        t(
            "复制当前程序与配置目录的启动参数。",
            "Copy launch settings for this profile.",
        )
    } else {
        t("仅复制当前程序、配置目录和启动参数，不包含凭据。",
          "Copied settings include only the app path, profile folder and arguments. Credentials stay local.")
    };
    let (message, color) = match draft.feedback {
        Some((message, true)) => (message, accent()),
        Some((message, false)) => (message, kit.c.danger.fg),
        None => (info, quiet()),
    };
    let body = col()
        .w_full()
        .gap(if compact { 6. } else { 10. })
        .child(text(message).font(kit.ty.ui).color(color).w_full().wrap())
        .child(actions.w_full().gap(8.))
        .child(choices)
        .child(
            text(hint)
                .key("ai-permission-summary")
                .font(kit.ty.ui)
                .w_full()
                .wrap()
                .color(if value.enabled && full {
                    kit.c.warning.fg
                } else {
                    quiet()
                }),
        );
    let footer = row()
        .key("integration-actions")
        .w_full()
        .items_center()
        .gap(8.)
        .child(el().grow(1.))
        .child(
            Button::new(t("取消", "Cancel"))
                .variant(ButtonVariant::Outline)
                .on_press(State::close_integration)
                .build(kit)
                .key("ai-cancel")
                .size(68., 32.),
        )
        .child(
            action(t("保存", "Save"))
                .on_press(State::save_integration)
                .build(kit)
                .key("ai-save")
                .size(68., 32.),
        );
    Dialog::new("integration", t("CLI 与 MCP", "CLI and MCP"))
        .content_key("integration-dialog")
        .width(488.)
        .fit()
        .open(true)
        .layer_margin(if size.1 < 520. { TITLEBAR } else { 16. })
        .body_padded(true)
        .body_scrollable(true)
        .click_outside(false)
        .child(body)
        .footer(footer)
        .on_close(State::close_integration)
        .build(&modal, layers);
    true
}
