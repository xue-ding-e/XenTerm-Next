//! The window-wide dynamic proxy manager.
//!
//! A saved dynamic rule is a SOCKS5 proxy definition, not an interactive
//! terminal feature. This page owns the start/stop controls for every saved SSH
//! rule. Each running proxy has a shell-free SSH connection owned by the
//! window, so terminal tabs can be opened, closed or switched without changing
//! the proxy.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use anyhow::{anyhow, Result};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    scroll::ScrollableElement as _,
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _,
};
use gpui_kit::{
    div, prelude::*, px, Context, FontWeight, IntoElement, Render, SharedString, Task, Window,
};

use crate::config::{ConfigStore, Session};
use crate::tunnel::{ForwardOwner, ForwardStatus};

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct RuleKey {
    session_id: String,
    forward_index: usize,
}

#[derive(Clone)]
struct DynamicRuleRow {
    key: RuleKey,
    session_label: String,
    rule_label: String,
    bind: String,
    port: u16,
}

pub(crate) struct DynamicTunnelsPage {
    store: Rc<RefCell<ConfigStore>>,
    owner: Arc<ForwardOwner>,
    runtime: Arc<tokio::runtime::Runtime>,
    handles: HashMap<RuleKey, String>,
    pending: HashSet<RuleKey>,
    errors: HashMap<RuleKey, String>,
    pending_tasks: HashMap<RuleKey, Task<()>>,
    _ticker: Task<()>,
}

impl DynamicTunnelsPage {
    pub(crate) fn new(
        store: Rc<RefCell<ConfigStore>>,
        owner: Arc<ForwardOwner>,
        runtime: Arc<tokio::runtime::Runtime>,
        cx: &mut Context<Self>,
    ) -> Self {
        let ticker = cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(500))
                .await;
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        });
        Self {
            store,
            owner,
            runtime,
            handles: HashMap::new(),
            pending: HashSet::new(),
            errors: HashMap::new(),
            pending_tasks: HashMap::new(),
            _ticker: ticker,
        }
    }

    fn saved_rules(&self) -> Vec<DynamicRuleRow> {
        let store = self.store.borrow();
        store
            .sessions()
            .iter()
            .filter(|session| session.kind.as_str() == "ssh")
            .flat_map(|session| {
                session
                    .forwards
                    .iter()
                    .enumerate()
                    .filter(|(_, forward)| forward.kind == "dynamic")
                    .map(|(forward_index, forward)| {
                        let session_label = if session.name.trim().is_empty() {
                            format!("{}@{}", session.user.trim(), session.host.trim())
                        } else {
                            session.name.trim().to_string()
                        };
                        let rule_label = if forward.name.trim().is_empty() {
                            crate::i18n::t("未命名代理", "Unnamed proxy").to_string()
                        } else {
                            forward.name.trim().to_string()
                        };
                        let bind = if forward.bind_addr.trim().is_empty() {
                            "127.0.0.1".to_string()
                        } else {
                            forward.bind_addr.trim().to_string()
                        };
                        DynamicRuleRow {
                            key: RuleKey {
                                session_id: session.id.clone(),
                                forward_index,
                            },
                            session_label,
                            rule_label,
                            bind,
                            port: forward.bind_port,
                        }
                    })
            })
            .collect()
    }

    fn status_for(&self, key: &RuleKey) -> Option<ForwardStatus> {
        self.handles
            .get(key)
            .and_then(|handle| self.owner.status(handle).ok())
    }

    fn route_for(&self, key: &RuleKey) -> Result<(Session, Vec<Session>)> {
        let store = self.store.borrow();
        let session = store
            .get(&key.session_id)
            .cloned()
            .ok_or_else(|| anyhow!("saved SSH session no longer exists"))?;
        if session.kind.as_str() != "ssh" {
            return Err(anyhow!("dynamic proxies require an SSH session"));
        }
        let rule = session
            .forwards
            .get(key.forward_index)
            .ok_or_else(|| anyhow!("saved dynamic rule no longer exists"))?;
        if rule.kind != "dynamic" {
            return Err(anyhow!("the saved rule is no longer a dynamic proxy"));
        }
        crate::tunnel::loopback_bind(rule)?;
        let jumps = store.resolve_jump_chain(&session)?;
        Ok((session, jumps))
    }

    fn start_rule(&mut self, key: RuleKey, cx: &mut Context<Self>) {
        if self.pending.contains(&key) {
            return;
        }
        if self
            .status_for(&key)
            .is_some_and(|status| status.state == "running")
        {
            return;
        }
        let (session, jumps) = match self.route_for(&key) {
            Ok(route) => route,
            Err(error) => {
                self.errors.insert(key, friendly_error(&error.to_string()));
                cx.notify();
                return;
            }
        };
        let previous = self.handles.get(&key).cloned();
        let owner = self.owner.clone();
        let runtime = self.runtime.clone();
        let callback_key = key.clone();
        self.pending.insert(key.clone());
        self.errors.remove(&key);
        let task = cx.spawn(async move |this, cx| {
            let result = match runtime
                .spawn(async move {
                    if let Some(handle) = previous {
                        match owner.release(&handle).await {
                            Ok(_) => {}
                            Err(error) if error.to_string().contains("handle not found") => {}
                            Err(error) => return Err(error),
                        }
                    }
                    owner
                        .start(session, jumps, callback_key.forward_index, false, None)
                        .await
                })
                .await
            {
                Ok(result) => result,
                Err(error) => Err(anyhow!("dynamic proxy task failed: {error}")),
            };
            let _ = this.update(cx, |page, cx| {
                page.pending.remove(&callback_key);
                page.pending_tasks.remove(&callback_key);
                match result {
                    Ok(status) => {
                        page.handles.insert(callback_key.clone(), status.handle);
                        page.errors.remove(&callback_key);
                    }
                    Err(error) => {
                        page.handles.remove(&callback_key);
                        page.errors
                            .insert(callback_key.clone(), friendly_error(&error.to_string()));
                    }
                }
                cx.notify();
            });
        });
        self.pending_tasks.insert(key, task);
        cx.notify();
    }

    fn stop_rule(&mut self, key: RuleKey, cx: &mut Context<Self>) {
        if self.pending.contains(&key) {
            return;
        }
        let Some(handle) = self.handles.get(&key).cloned() else {
            return;
        };
        let owner = self.owner.clone();
        let runtime = self.runtime.clone();
        let callback_key = key.clone();
        self.pending.insert(key.clone());
        let task = cx.spawn(async move |this, cx| {
            let result = match runtime
                .spawn(async move { owner.release(&handle).await })
                .await
            {
                Ok(result) => result,
                Err(error) => Err(anyhow!("dynamic proxy stop task failed: {error}")),
            };
            let _ = this.update(cx, |page, cx| {
                page.pending.remove(&callback_key);
                page.pending_tasks.remove(&callback_key);
                match result {
                    Ok(_) => {
                        page.handles.remove(&callback_key);
                        page.errors.remove(&callback_key);
                    }
                    Err(error) if error.to_string().contains("handle not found") => {
                        page.handles.remove(&callback_key);
                    }
                    Err(error) => {
                        page.errors
                            .insert(callback_key.clone(), friendly_error(&error.to_string()));
                    }
                }
                cx.notify();
            });
        });
        self.pending_tasks.insert(key, task);
        cx.notify();
    }

    fn row(&self, row: &DynamicRuleRow, cx: &mut Context<Self>) -> impl IntoElement {
        let status = self.status_for(&row.key);
        let pending = self.pending.contains(&row.key);
        let running = status
            .as_ref()
            .is_some_and(|status| status.state == "running");
        let state = if pending {
            crate::i18n::t("处理中", "working")
        } else if let Some(status) = &status {
            state_word(&status.state)
        } else if self.errors.contains_key(&row.key) {
            crate::i18n::t("启动失败", "failed")
        } else {
            crate::i18n::t("已停止", "stopped")
        };
        let action_key = row.key.clone();
        let action_id = format!(
            "dynamic-proxy-{}-{}",
            row.key.session_id, row.key.forward_index
        );
        let action = Button::new(SharedString::from(action_id))
            .icon(Icon::new(if running {
                IconName::Square
            } else {
                IconName::Play
            }))
            .label(if pending {
                crate::i18n::t("处理中", "Working")
            } else if running {
                crate::i18n::t("关闭", "Stop")
            } else if status.is_some() {
                crate::i18n::t("重新启动", "Restart")
            } else {
                crate::i18n::t("开启", "Start")
            })
            .small()
            .when(running, |button| button.ghost())
            .when(!running, |button| button.primary())
            .disabled(pending)
            .on_click(cx.listener(move |page, _, _, cx| {
                if running {
                    page.stop_rule(action_key.clone(), cx);
                } else {
                    page.start_rule(action_key.clone(), cx);
                }
            }));

        let status_text = status
            .as_ref()
            .filter(|status| status.state == "running")
            .map(|status| status.proxy_url.clone())
            .unwrap_or_else(|| format!("socks5h://{}:{}", row.bind, row.port));
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let success = cx.theme().success;
        let danger = cx.theme().danger;
        let key_for_error = row.key.clone();

        v_flex()
            .w_full()
            .gap_1()
            .p_3()
            .rounded_md()
            .border_1()
            .border_color(border)
            .child(
                h_flex()
                    .w_full()
                    .gap_3()
                    .items_center()
                    .child(
                        div()
                            .size_2()
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(if running { success } else { muted }),
                    )
                    .child(
                        div()
                            .w(px(210.))
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(SharedString::from(row.rule_label.clone())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(muted)
                            .child(SharedString::from(row.session_label.clone())),
                    )
                    .child(
                        div()
                            .text_sm()
                            .child(SharedString::from(format!("{}:{}", row.bind, row.port))),
                    )
                    .child(div().w(px(82.)).text_color(muted).child(state))
                    .child(action),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .pl(px(28.))
                    .text_xs()
                    .text_color(muted)
                    .child(SharedString::from(status_text))
                    .when_some(self.errors.get(&key_for_error).cloned(), |this, error| {
                        this.child(div().text_color(danger).child(SharedString::from(error)))
                    }),
            )
    }
}

impl Render for DynamicTunnelsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.saved_rules();
        let running = rows
            .iter()
            .filter(|row| {
                self.status_for(&row.key)
                    .is_some_and(|status| status.state == "running")
            })
            .count();
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let mut list = Vec::new();
        for row in &rows {
            list.push(self.row(row, cx).into_any_element());
        }
        if list.is_empty() {
            list.push(
                div()
                    .w_full()
                    .p_5()
                    .rounded_md()
                    .border_1()
                    .border_color(border)
                    .text_color(muted)
                    .child(crate::i18n::t(
                        "还没有动态规则。请在连接编辑器的“端口转发”页添加动态规则。",
                        "There are no dynamic rules yet. Add one in a saved connection's Port forwarding page.",
                    ))
                    .into_any_element(),
            );
        }

        v_flex()
            .size_full()
            .min_h_0()
            .overflow_y_scrollbar()
            .gap_3()
            .p_5()
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(crate::i18n::t("动态代理", "Dynamic proxies")),
                    )
                    .child(div().text_sm().text_color(muted).child(format!(
                        "{} {} · {} {}",
                        rows.len(),
                        crate::i18n::t("条规则", "rules"),
                        running,
                        crate::i18n::t("运行中", "running"),
                    ))),
            )
            .child(
                div()
                    .w_full()
                    .p_3()
                    .rounded_md()
                    .border_1()
                    .border_color(border)
                    .text_sm()
                    .text_color(muted)
                    .child(crate::i18n::t(
                        "这里统一控制所有保存的 SSH 动态代理。每条代理使用独立 SSH 连接，与终端标签页和端口转发面板互不影响。监听地址固定为 127.0.0.1。端口被占用时只拒绝当前代理，不会关闭或接管已有监听，已经运行的其他代理继续保持。",
                        "Control every saved SSH dynamic proxy here. Each proxy uses its own SSH connection and is independent of terminal tabs and the port-forwarding panel. Listeners stay on 127.0.0.1. If a port is occupied, only this proxy is refused. Existing listeners are never closed or adopted, and other running proxies continue unchanged.",
                    )),
            )
            .children(list)
    }
}

fn state_word(state: &str) -> &'static str {
    match state {
        "starting" => crate::i18n::t("启动中", "starting"),
        "running" => crate::i18n::t("运行中", "running"),
        "disconnected" => crate::i18n::t("已断开", "disconnected"),
        "owner_closed" => crate::i18n::t("已关闭", "owner closed"),
        "authorization_expired" => crate::i18n::t("授权已过期", "authorization expired"),
        "permission_revoked" => crate::i18n::t("权限已撤销", "permission revoked"),
        _ => crate::i18n::t("已停止", "stopped"),
    }
}

fn friendly_error(error: &str) -> String {
    if error.contains("dynamic tunnel port is in use") {
        crate::i18n::t(
            "监听端口已被占用。未关闭或接管已有监听，请关闭占用程序或更换端口后重试。",
            "The listen port is already in use. Existing listeners were left unchanged. Close the program using it or choose another port, then retry.",
        )
        .to_string()
    } else {
        format!(
            "{}: {error}",
            crate::i18n::t("动态代理启动失败", "Dynamic proxy failed to start")
        )
    }
}
