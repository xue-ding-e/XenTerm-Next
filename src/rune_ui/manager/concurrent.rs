//! Explicit fan-out to interactive tabs. Opening this sheet, selecting targets
//! and connecting to a target never write to a terminal.
use super::*;
use crate::session::protocol::SessionCommand;
use rune::ScrollSpec;
use rune_kit::{Dialog, ScrollBar, Select, SelectAppearance, SelectOption, TextArea};
use uuid::Uuid;

#[derive(Default)]
pub(super) struct Console {
    targets: Vec<SessionItem>,
    chooser: bool,
    input: TextEdit,
    review: Option<Review>,
    message: Option<String>,
}
struct Review {
    sessions: Vec<(String, Uuid)>,
    command: String,
}

impl Review {
    fn matches(&self, input: &str, live: Option<&[(String, Uuid)]>) -> bool {
        self.command == input && live == Some(self.sessions.as_slice())
    }
}

pub(super) fn eligible(s: &SessionItem) -> bool {
    matches!(s.kind, SessionKind::Ssh | SessionKind::Telnet) && !s.id.starts_with("system:")
}

fn current(state: &State, item: &SessionItem) -> Option<(String, Uuid)> {
    if !eligible(item) {
        return None;
    }
    let tab = state.profile_tab(&item.id);
    let aux = state.session_aux.get(tab)?;
    let handle = state.handles.get(tab)?;
    (aux.connected && !handle.commands.is_closed() && !aux.generation.is_nil())
        .then(|| (tab.to_owned(), aux.generation))
}

fn live_targets(state: &State, d: &Console) -> Option<Vec<(String, Uuid)>> {
    if d.targets.is_empty() {
        return None;
    }
    d.targets.iter().map(|i| current(state, i)).collect()
}

fn close(s: &mut State) {
    s.manager.concurrent = None;
}

impl State {
    pub(super) fn open_concurrent(&mut self, targets: Vec<SessionItem>) {
        if targets.is_empty() || !targets.iter().all(eligible) {
            return;
        }
        self.manager.popup = None;
        self.manager.concurrent = Some(Console {
            targets,
            ..Default::default()
        });
    }

    fn connect_target(&mut self, id: &str) {
        let Some(console) = &self.manager.concurrent else {
            return;
        };
        let tab = self.profile_tab(id).to_owned();
        if console.review.is_some() || self.handles.contains_key(&tab) {
            return;
        }
        if !console.targets.iter().any(|i| i.id == id && eligible(i)) {
            return;
        }
        let previous = self.selected.clone();
        self.select(tab.clone());
        self.connect_selected();
        self.selected = previous;
        self.show_manager();
        if let Some(d) = &mut self.manager.concurrent {
            d.message = (!self.handles.contains_key(&tab)).then(|| {
                t(
                    "连接未开始，请检查主机和跳板设置。",
                    "Could not connect. Check host and jump host settings.",
                )
                .into()
            });
        }
    }

    fn review_concurrent(&mut self) {
        let Some(d) = &self.manager.concurrent else {
            return;
        };
        let Some(sessions) = live_targets(self, d) else {
            return;
        };
        if d.review.is_some() || d.input.text.trim().is_empty() {
            return;
        }
        if let Some(d) = &mut self.manager.concurrent {
            d.message = None;
            d.review = Some(Review {
                sessions,
                command: d.input.text.clone(),
            });
        }
    }

    fn submit_concurrent(&mut self) {
        let Some(mut d) = self.manager.concurrent.take() else {
            return;
        };
        let Some(review) = d.review.take() else {
            self.manager.concurrent = Some(d);
            return;
        };
        // Reconnection may have happened while the confirmation was on screen.
        // Never send to a replacement PTY or a different tab with the same name.
        if !review.matches(&d.input.text, live_targets(self, &d).as_deref()) {
            d.message = Some(
                t(
                    "连接状态已变化，未发送命令。请重新核对目标。",
                    "Session changed. Nothing was sent. Review the targets again.",
                )
                .into(),
            );
            self.manager.concurrent = Some(d);
            return;
        }
        let mut delivered = 0;
        let command = review.command.trim_end_matches(['\n', '\r']);
        for (id, _) in &review.sessions {
            let Some(handle) = self.handles.get(id) else {
                continue;
            };
            let quoted = self
                .terminal_screens
                .get(id)
                .is_some_and(|v| v.bracketed_paste);
            let mut payload = crate::terminal::encode_pasted_text(command, quoted);
            payload.push(b'\r');
            if handle
                .commands
                .send(SessionCommand::RawInput(payload))
                .is_ok()
            {
                delivered += 1;
            }
        }
        let count = review.sessions.len();
        self.manager.checked.clear();
        self.connection_table.reset_selection();
        self.manager.show_notice(if is_en() {
            if count == delivered {
                format!("Input sent to all targets ({count}). Check each tab for output.")
            } else {
                format!("Sent to {delivered} of {count} terminals. Check each tab for disconnected sessions and output.")
            }
        } else if count == delivered {
            format!("已将输入提交到 {count} 个终端。请在各会话标签中查看输出。")
        } else {
            format!(
                "已提交到 {delivered} 个终端，其余 {} 个终端已断开。请逐项核对各标签的输出。",
                count - delivered
            )
        });
    }

    #[cfg(test)]
    pub(in crate::rune_ui) fn preview_concurrent(&mut self, review: bool) {
        let targets = scope_items(self).into_iter().take(3).collect();
        self.open_concurrent(targets);
        let d = self.manager.concurrent.as_mut().unwrap();
        d.input = TextEdit::new("pwd");
        if review {
            d.review = Some(Review {
                sessions: vec![],
                command: "pwd".into(),
            });
        }
    }
}

fn chooser(state: &State, d: &Console, kit: &Kit, popup: &mut Vec<El>) -> El {
    let options = state
        .groups
        .iter()
        .flat_map(|g| &g.sessions)
        .filter(|i| eligible(i) && !d.targets.iter().any(|t| t.id == i.id))
        .map(|i| {
            SelectOption::new(
                &i.id,
                if state.manager.hide_addresses {
                    i.name.clone()
                } else {
                    format!("{}   ·   {}", i.name, i.address)
                },
            )
        })
        .collect::<Vec<_>>();
    Select::options("concurrent-picker", &options)
        .label(t("添加会话", "Add session"))
        .placeholder(if options.is_empty() {
            t("没有其他可添加的连接", "No more sessions")
        } else {
            t("添加其他 SSH 或 Telnet 连接", "Add SSH or Telnet session")
        })
        .appearance(SelectAppearance::Field)
        .fill()
        .open(d.chooser && !options.is_empty())
        .max_height(214.)
        .on_toggle(|s: &mut State| {
            if let Some(d) = s.manager.concurrent.as_mut() {
                d.chooser = !d.chooser;
            }
        })
        .on_close(|s: &mut State| {
            if let Some(d) = s.manager.concurrent.as_mut() {
                d.chooser = false;
            }
        })
        .on_choose(|s: &mut State, id, _| {
            let Some(d) = s.manager.concurrent.as_mut() else {
                return;
            };
            d.chooser = false;
            if d.review.is_some() || d.targets.iter().any(|item| item.id == id) {
                return;
            }
            if let Some(item) = s
                .groups
                .iter()
                .flat_map(|g| &g.sessions)
                .find(|item| item.id == id && eligible(item))
            {
                d.targets.push(item.clone());
            }
        })
        .build(kit, popup)
        .h(32.)
        .radius(5.)
        .fill(Color::srgb(0x292929))
        .border(
            1.,
            if d.chooser {
                accent()
            } else {
                Color::srgb(0x505050)
            },
        )
        .disabled(options.is_empty())
}

fn target(state: &State, item: &SessionItem, kit: &Kit, review: bool, compact: bool) -> El {
    let linked = current(state, item).is_some();
    let tab = state.profile_tab(&item.id);
    let pending = state.handles.contains_key(tab) && !linked;
    let label = state.tab_label(tab);
    let id = item.id.clone();
    let remove = id.clone();
    let mut r = row()
        .w_full()
        .h(36.)
        .items_center()
        .gap(8.)
        .px(9.)
        .child(
            el().size(6., 6.)
                .radius(3.)
                .fill(if linked { green() } else { quiet() }),
        )
        .child(
            text(&label)
                .font(kit.ty.ui_medium)
                .color(ink())
                .min_w(0.)
                .shrink()
                .truncate()
                .help_when_truncated(label.clone()),
        )
        .child(el().grow(1.))
        .children((!state.manager.hide_addresses && !compact).then(|| {
            text(&item.detail)
                .font(kit.ty.ui)
                .color(quiet())
                .min_w(0.)
                .shrink()
                .truncate()
                .help_when_truncated(item.detail.clone())
        }));
    if linked || pending || review {
        r = r.child(
            text(if linked {
                t("已连接", "Connected")
            } else if pending {
                t("连接中", "Connecting")
            } else {
                t("未连接", "Offline")
            })
            .font(kit.ty.ui)
            .color(if linked { accent() } else { quiet() }),
        );
    } else {
        r = r.child(
            Button::new(t("连接", "Connect"))
                .variant(ButtonVariant::Outline)
                .on_press(move |s: &mut State| s.connect_target(&id))
                .build(kit)
                .size(if is_en() { 78. } else { 52. }, 24.),
        );
    }
    r.children((!review).then(|| {
        icon_button(t("移除此目标", "Remove target"), &glyphs::CLOSE)
            .on_press(move |s: &mut State| {
                if let Some(d) = s.manager.concurrent.as_mut().filter(|d| d.review.is_none()) {
                    d.targets.retain(|i| i.id != remove);
                }
            })
            .build(kit)
    }))
}

pub(super) fn overlay(
    state: &State,
    kit: &Kit,
    (width, height): (f32, f32),
    layers: &mut Vec<El>,
) -> bool {
    let Some(d) = state.manager.concurrent.as_ref() else {
        return false;
    };
    let review = d.review.is_some();
    let mut popup = vec![];
    let mut body = col().w_full().gap(12.);
    if review {
        body = body.child(crate::rune_ui::prompts::view::warning(
            t("确认后会向所列终端发送相同输入并回车。请先核对每个标签中的当前目录和前台程序。", "Confirming sends the same input and Enter to every listed terminal. Check the working directory and foreground program in each tab first."),
            false,
            kit,
        ));
    } else {
        body = body.child(chooser(state, d, kit, &mut popup));
    }
    let compact = width < if is_en() { 560. } else { 490. };
    let records = col().w_full().pr(5.).children(
        d.targets
            .iter()
            .map(|item| target(state, item, kit, review, compact)),
    );
    body = body.child(
        col()
            .key("concurrent-list")
            .w_full()
            .max_h(if height < 450. { 72. } else { 180. })
            .min_h(0.)
            .radius(4.)
            .fill(Color::srgb(0x191919))
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(records)
            .scroll_bar_styled(scroll_style(kit)),
    );
    let mut style = kit.clone();
    style.metrics.text_area = Some(rune_kit::TextAreaMetrics {
        style: kit.ty.mono,
        padding: 10.,
    });
    let input = TextArea::new(&d.input)
        .plain()
        .rows(if height < 450. { 2 } else { 4 })
        .width(None)
        .label(t("输入命令", "Command"))
        .placeholder(t("输入命令，回车换行", "Command (Enter adds a line)"))
        .return_inserts_newline(true)
        .scroll_bar(true)
        .read_only(review)
        .on_edit_opt(|s: &mut State| Some(&mut s.manager.concurrent.as_mut()?.input))
        .build(&style)
        .key("concurrent-command")
        .fill(Color::srgb(0x101218))
        .radius(5.)
        .border(
            1.,
            if d.input.focused {
                accent()
            } else {
                Color::srgb(0x484848)
            },
        );
    body = body.child(input);
    let stale = d
        .review
        .as_ref()
        .is_some_and(|r| !r.matches(&d.input.text, live_targets(state, d).as_deref()));
    let message = if stale {
        Some(t(
            "连接状态已变化，请返回重新核对。",
            "Session changed. Go back and review targets again.",
        ))
    } else {
        d.message.as_deref()
    };
    if let Some(msg) = message {
        body = body.child(
            text(msg)
                .w_full()
                .wrap()
                .font(kit.ty.ui)
                .color(kit.c.danger.fg),
        );
    }
    let ready = d
        .targets
        .iter()
        .filter(|item| current(state, item).is_some())
        .count();
    let sendable = ready == d.targets.len() && ready > 0 && !d.input.text.trim().is_empty();
    let footer = row()
        .w_full()
        .items_center()
        .gap(6.)
        .child(
            text(if is_en() && width < 410. {
                format!("{ready} / {}", d.targets.len())
            } else {
                format!("{ready} / {} {}", d.targets.len(), t("已连接", "connected"))
            })
            .font(kit.ty.ui)
            .color(quiet())
            .shrink()
            .min_w(0.)
            .truncate(),
        )
        .child(el().grow(1.))
        .child(
            Button::new(if review {
                t("返回", "Back")
            } else {
                t("取消", "Cancel")
            })
            .variant(ButtonVariant::Outline)
            .on_press(move |s: &mut State| {
                if review {
                    if let Some(d) = s.manager.concurrent.as_mut() {
                        d.review = None;
                    }
                } else {
                    close(s);
                }
            })
            .build(kit)
            .size(if is_en() { 76. } else { 60. }, 32.),
        )
        .child(
            action(if review {
                t(
                    "确认发送",
                    if width < 410. { "Send" } else { "Confirm send" },
                )
            } else {
                t(
                    "核对命令",
                    if width < 410. {
                        "Review"
                    } else {
                        "Review command"
                    },
                )
            })
            .disabled(stale || !sendable)
            .on_press(move |s: &mut State| {
                if review {
                    s.submit_concurrent()
                } else {
                    s.review_concurrent()
                }
            })
            .build(kit)
            .h(32.)
            .key("concurrent-confirm"),
        );
    Dialog::new(
        "concurrent-terminal",
        if review {
            t("确认发送", "Confirm send")
        } else {
            t("并发会话", "Concurrent sessions")
        },
    )
    .content_key("concurrent-dialog")
    .open(true)
    .fit()
    .width(582.)
    .body_padded(true)
    .layer_margin(if height < 545. { TITLEBAR } else { 16. })
    .body_scrollable(true)
    .click_outside(false)
    .on_close(close)
    .child(body)
    .footer(footer)
    .build(kit, layers);
    layers.extend(popup);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_panes_invalidates_a_review_even_for_the_same_saved_connection() {
        let mut state = crate::rune_ui::visual::pane_layout::example();
        let target = state.selected_session().unwrap().clone();
        let mut pending = HashMap::new();
        for id in state.open_tabs.clone() {
            let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
            pending.insert(id.clone(), rx);
            let aux = state.session_aux.entry(id.clone()).or_default();
            aux.connected = true;
            aux.generation = Uuid::new_v4();
            state.handles.insert(
                id.clone(),
                SessionHandle {
                    tab_id: id,
                    commands: tx,
                    join: state.runtime.spawn(async {}),
                },
            );
        }
        state.open_concurrent(vec![target.clone()]);
        state
            .manager
            .concurrent
            .as_mut()
            .unwrap()
            .input
            .replace_text("pwd");
        state.review_concurrent();
        assert!(state.manager.concurrent.as_ref().unwrap().review.is_some());
        state.select(target.id.clone());
        state.submit_concurrent();
        assert!(state.manager.concurrent.as_ref().unwrap().message.is_some());
        assert!(pending.values_mut().all(|rx| rx.try_recv().is_err()));

        state.review_concurrent();
        state.submit_concurrent();
        for (tab, rx) in &mut pending {
            if tab == &target.id {
                assert!(
                    matches!(rx.try_recv(),Ok(crate::session::protocol::SessionCommand::RawInput(raw)) if raw==b"pwd\r")
                );
            }
            assert!(rx.try_recv().is_err());
        }
    }

    #[test]
    fn confirmation_requires_the_reviewed_input_targets_and_generations() {
        let review = Review {
            command: "pwd".into(),
            sessions: vec![("a".into(), Uuid::from_u128(1))],
        };
        assert!(review.matches("pwd", Some(&review.sessions)));
        assert!(!review.matches("pwd ", Some(&review.sessions)));
        assert!(!review.matches("pwd", None));
        assert!(!review.matches("pwd", Some(&[("a".into(), Uuid::from_u128(2))])));
        assert!(!review.matches("pwd", Some(&[("b".into(), Uuid::from_u128(1))])));
    }
}
