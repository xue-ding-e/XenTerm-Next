//! A pane is a new PTY with the saved profile's identity and route. Only
//! runtime handles, view state and input routing use the generated tab ID.
use super::panes::{Axis, Node};
mod layout;
use super::theme::{accent, boundary, icon_button, ink, quiet, ui};
use super::*;
use rune_kit::{
    glyphs,
    shell::{SplitAxis, SplitPane},
};

#[derive(PartialEq, Eq)]
struct Target {
    id: String,
    kind: SessionKind,
    host: String,
    port: u16,
    user: String,
    direct: bool,
    proxy: Option<(String, String, Option<u16>)>,
}

#[derive(PartialEq, Eq)]
pub(super) struct Endpoint(Vec<Target>);

impl Endpoint {
    pub(super) fn network(&self) -> bool {
        self.0
            .last()
            .is_some_and(|t| matches!(t.kind, SessionKind::Ssh | SessionKind::Telnet))
    }

    // Do not keep passwords, proxy userinfo or key material in view state.
    pub(super) fn of(session: &Session, hops: &[Session]) -> Self {
        Self(
            hops.iter()
                .chain(std::iter::once(session))
                .map(|s| Target {
                    id: s.id.clone(),
                    kind: s.kind,
                    host: s.host.clone(),
                    port: s.port,
                    user: s.user.clone(),
                    direct: s.ssh_options.disable_proxy,
                    proxy: url::Url::parse(s.proxy.trim()).ok().map(|p| {
                        (
                            p.scheme().into(),
                            p.host_str().unwrap_or_default().into(),
                            p.port_or_known_default(),
                        )
                    }),
                })
                .collect(),
        )
    }
}

pub(super) fn supports(kind: SessionKind) -> bool {
    matches!(
        kind,
        SessionKind::Ssh | SessionKind::Local | SessionKind::Telnet
    )
}

pub(super) fn prepare_extra(session: &mut Session, hops: &mut [Session]) {
    for item in hops.iter_mut().chain(std::iter::once(session)) {
        // No duplicate listeners, remote-forward targets or login responses.
        item.forwards.clear();
        item.triggers.clear();
    }
}

impl State {
    pub(super) fn profile_tab<'a>(&'a self, source: &'a str) -> &'a str {
        self.panes.representative(source).unwrap_or(source)
    }

    pub(super) fn profile_is_open(&self, source: &str) -> bool {
        self.open_tabs
            .iter()
            .any(|tab| self.panes.source(tab) == source)
    }

    pub(super) fn tab_label(&self, id: &str) -> String {
        let source = self.panes.source(id);
        let label = self
            .groups
            .iter()
            .flat_map(|g| &g.sessions)
            .find(|s| s.id == source)
            .map(|s| s.name.as_str())
            .unwrap_or(source);
        match self.panes.number(id) {
            Some(n) => format!("{n} · {label}"),
            None => label.into(),
        }
    }

    pub(super) fn can_split(&self, axis: Axis) -> bool {
        let Some(tab) = self.selected.as_deref() else {
            return false;
        };
        if self.workspace != Workspace::Terminal
            || !self.handles.contains_key(tab)
            || !self.active_aux().is_some_and(|a| a.connected)
            || !self
                .selected_session()
                .is_some_and(|item| supports(item.kind))
        {
            return false;
        }
        // Keep at least a short prompt and several lines on both sides.
        self.terminal_sizes
            .get(tab)
            .is_some_and(|&(cols, rows)| match axis {
                Axis::Right => cols >= 36,
                Axis::Down => rows >= 12,
            })
    }

    pub(super) fn split_terminal(&mut self, axis: Axis, tx: &mut Tx) {
        if !self.can_split(axis) {
            return;
        }
        let Some(previous) = self.selected.clone() else {
            return;
        };
        if self.confirm_endpoint(&previous) {
            self.open_extra(&previous, axis, 0.5);
            self.reveal_terminal(tx);
        }
    }

    fn confirm_endpoint(&mut self, previous: &str) -> bool {
        let source = self.panes.source(previous);
        let valid = {
            let store = self.store.borrow();
            resolve_ui_session(&store, source)
                .filter(|s| supports(s.kind))
                .and_then(|s| {
                    store
                        .resolve_jump_chain(&s)
                        .ok()
                        .map(|h| Endpoint::of(&s, &h))
                })
                .zip(self.active_aux().and_then(|aux| aux.endpoint.as_ref()))
                .is_some_and(|(current, original)| &current == original)
        };
        if !valid {
            self.manager.show_notice(t(
                "连接地址、用户或跳板已变更。请核对配置后重新连接。",
                "The endpoint, account or route changed. Review it and reconnect.",
            ));
        }
        valid
    }

    fn open_extra(&mut self, previous: &str, axis: Axis, ratio: f32) -> Option<String> {
        let id = format!("pane-{}", uuid::Uuid::new_v4());
        if self.open_tabs.contains(&id)
            || self.store.borrow().get(&id).is_some()
            || !self.panes.split_at(previous, id.clone(), axis, ratio)
        {
            return None;
        }
        self.select(id.clone());
        self.layout.reveal_split_dock = false;
        self.connect_selected();
        if !self.handles.contains_key(&id) {
            let message = self.status.clone();
            self.panes.close(&id);
            self.select(previous.to_owned());
            self.manager.show_notice(message);
            return None;
        } else if let Some(at) = self.open_tabs.iter().position(|tab| tab == previous) {
            // Each new leaf is next to its source, even in nested layouts.
            self.open_tabs.retain(|tab| tab != &id);
            self.open_tabs.insert(at + 1, id.clone());
        }
        Some(id)
    }

    pub(super) fn reveal_terminal(&self, tx: &mut Tx) {
        if let Some(id) = self.selected.as_deref() {
            tx.scroll_into_view_in("session-tabs-scroll", format!("t-{id}"));
        }
        tx.instant();
        tx.focus("terminal-surface", false);
    }

    pub(super) fn cycle_tab(&mut self, reverse: bool, tx: &mut Tx) {
        let Some(index) = self
            .open_tabs
            .iter()
            .position(|id| Some(id) == self.selected.as_ref())
        else {
            return;
        };
        let n = self.open_tabs.len();
        let next = if reverse {
            (index + n - 1) % n
        } else {
            (index + 1) % n
        };
        self.select(self.open_tabs[next].clone());
        self.reveal_terminal(tx);
    }

    pub(super) fn toggle_pane_size(&mut self, tx: &mut Tx) {
        let Some(id) = self
            .selected
            .as_ref()
            .filter(|id| self.panes.layout(id).is_some())
        else {
            return;
        };
        self.maximized_pane = (self.maximized_pane.as_ref() != Some(id)).then(|| id.clone());
        tx.instant();
        tx.focus("terminal-surface", false);
    }

    pub(super) fn activate_pane(&mut self, tab: &str, tx: &mut Tx) {
        if self.workspace != Workspace::Terminal
            || !self.open_tabs.iter().any(|t| t == tab)
            || self
                .selected
                .as_deref()
                .is_none_or(|active| self.panes.source(active) != self.panes.source(tab))
        {
            return;
        }
        self.select(tab.to_owned());
        self.reveal_terminal(tx);
    }
}

pub(super) fn controls(s: &State, kit: &Kit) -> Vec<El> {
    if !s.selected_session().is_some_and(|i| supports(i.kind)) {
        return Vec::new();
    }
    let (right, down) = if cfg!(target_os = "macos") {
        (
            t("向右分屏 (⌘2)", "Split right (⌘2)"),
            t("向下分屏 (⌘3)", "Split down (⌘3)"),
        )
    } else {
        (
            t("向右分屏 (Ctrl+2)", "Split right (Ctrl+2)"),
            t("向下分屏 (Ctrl+3)", "Split down (Ctrl+3)"),
        )
    };
    let mut buttons: Vec<_> = [
        (Axis::Right, "split-right", right, &icons::SPLIT),
        (Axis::Down, "split-down", down, &icons::SPLIT_DOWN),
    ]
    .into_iter()
    .map(|(axis, key, label, glyph)| {
        icon_button(label, glyph)
            .side(22.)
            .disabled(!s.can_split(axis))
            .on_press(move |state: &mut State, tx: &mut Tx| state.split_terminal(axis, tx))
            .build(kit)
            .key(key)
    })
    .collect();
    if s.selected
        .as_deref()
        .is_some_and(|id| s.panes.layout(id).is_some())
    {
        let (text, icon) = if s.maximized_pane.is_some() {
            (t("恢复分屏", "Restore panes"), &icons::RESTORE_PANES)
        } else {
            (t("放大当前窗格", "Maximize pane"), &icons::ENLARGE_PANE)
        };
        buttons.push(
            icon_button(text, icon)
                .side(22.)
                .on_press(State::toggle_pane_size)
                .build(kit)
                .key("toggle-pane-size"),
        );
    }
    buttons
}

pub(super) fn menu(state: &State, menu: rune_kit::Menu) -> rune_kit::Menu {
    use rune_kit::MenuItem;
    let command = |key: &'static str,
                   label: &'static str,
                   glyph: &'static rune::Icon,
                   run: fn(&mut State, &mut Tx)| {
        let tab = state.selected.clone();
        let generation = state.active_aux().map(|a| a.generation);
        MenuItem::new(label)
            .key(key)
            .icon(glyph)
            .on_select_tx(move |s: &mut State, tx| {
                s.manager.popup = None;
                if s.workspace == Workspace::Terminal
                    && s.selected == tab
                    && s.active_aux().map(|a| a.generation) == generation
                {
                    run(s, tx);
                }
            })
    };
    let mut menu = menu.item(command(
        "pane-find",
        t("查找终端输出", "Find in terminal"),
        &glyphs::SEARCH,
        State::toggle_find,
    ));
    if state.selected_session().is_some_and(|i| supports(i.kind)) {
        menu = menu
            .separator()
            .item(
                command(
                    "pane-split-right",
                    t("向右分屏", "Split right"),
                    &icons::SPLIT,
                    |s, tx| s.split_terminal(Axis::Right, tx),
                )
                .aria_disabled(!state.can_split(Axis::Right)),
            )
            .item(
                command(
                    "pane-split-down",
                    t("向下分屏", "Split down"),
                    &icons::SPLIT_DOWN,
                    |s, tx| s.split_terminal(Axis::Down, tx),
                )
                .aria_disabled(!state.can_split(Axis::Down)),
            );
    }
    if state
        .selected
        .as_deref()
        .is_some_and(|id| state.panes.layout(id).is_some())
    {
        let (text, icon) = if state.maximized_pane.is_some() {
            (t("恢复分屏", "Restore panes"), &icons::RESTORE_PANES)
        } else {
            (t("放大当前窗格", "Maximize pane"), &icons::ENLARGE_PANE)
        };
        menu = menu.item(command("pane-zoom", text, icon, State::toggle_pane_size));
    }
    layout::commands(state, menu).separator().item(command(
        "pane-close",
        t("关闭当前终端", "Close terminal"),
        &glyphs::CLOSE,
        |s, tx| {
            if let Some(id) = s.selected.clone() {
                s.close_and_refocus(id, tx)
            }
        },
    ))
}

pub(super) fn view(state: &State, kit: &Kit, node: &Node, scale: f32) -> El {
    match node {
        Node::Leaf(tab) => pane(state, kit, tab, scale),
        Node::Branch {
            id,
            axis,
            ratio,
            first,
            second,
        } => {
            let branch = *id;
            let (direction, min, label) = match axis {
                Axis::Right => (
                    SplitAxis::Horizontal,
                    122.,
                    t("调整窗格宽度", "Resize pane widths"),
                ),
                Axis::Down => (
                    SplitAxis::Vertical,
                    76.,
                    t("调整窗格高度", "Resize pane heights"),
                ),
            };
            SplitPane::new(
                direction,
                *ratio,
                view(state, kit, first, scale),
                view(state, kit, second, scale),
            )
            .key(format!("split-{branch}"))
            .handle_key(format!("split-divider-{branch}"))
            .label(label)
            .min_sizes(min, min)
            .handle_size(5.)
            .divider_width(1.)
            .divider_color(boundary())
            .hover_color(accent())
            .active_color(accent())
            .on_change_tx(move |s: &mut State, ratio, tx| {
                // Pointer drags focus the separator on down. Keep keyboard
                // resize accessible, but let users immediately type after
                // moving the handle with the mouse.
                if s.panes.set_ratio(branch, ratio) && !tx.focus_visible() {
                    tx.focus("terminal-surface", false);
                }
                tx.instant();
            })
            .on_double_press_tx(move |s: &mut State, tx| {
                if s.panes.set_ratio(branch, 0.5) {
                    tx.focus("terminal-surface", false);
                }
                tx.instant();
            })
            .build(kit)
            .min_w(0.)
            .min_h(0.)
            .w_full()
            .h_full()
        }
    }
}

fn pane(state: &State, kit: &Kit, tab: &str, scale: f32) -> El {
    let active = state.selected.as_deref() == Some(tab);
    let text_color = if active { accent() } else { quiet() };
    let target = tab.to_owned();
    let close = tab.to_owned();
    let title = state.tab_label(tab);
    let mut head = row()
        .key(format!("pane-head-{tab}"))
        .w_full()
        .h(23.)
        .items_center()
        .pl(7.)
        .pr(2.)
        .gap(5.)
        .fill(if active {
            Color::srgb(0x15281c)
        } else {
            Color::srgb(0x1b1b1b)
        })
        .child(
            row()
                .grow(1.)
                .min_w(0.)
                .h_full()
                .items_center()
                .role("button")
                .key("pane-label")
                .label(&title)
                .on_press(move |s: &mut State, tx: &mut Tx| s.activate_pane(&target, tx))
                .child(
                    text(&title)
                        .color(text_color)
                        .font(ui(11., 500.))
                        .truncate()
                        .shrink()
                        .min_w(0.)
                        .help_when_truncated(title.clone()),
                ),
        );
    if state.layout.disconnected.contains_key(tab) {
        head = head.child(
            text(t("断开", "Offline"))
                .key("pane-offline")
                .font(ui(10., 450.))
                .color(kit.c.warning.fg),
        );
    }
    head = head.child(
        icon_button(t("关闭窗格", "Close pane"), &glyphs::CLOSE)
            .side(17.)
            .skin_with(|b| b.icon(ink()))
            .on_press(move |s: &mut State, tx: &mut Tx| s.close_and_refocus(close.clone(), tx))
            .build(kit)
            .key(format!("close-pane-{tab}")),
    );
    let metrics = state.metrics_for(tab, scale);
    col()
        .key(format!("pane-{tab}"))
        .w_full()
        .h_full()
        .min_w(0.)
        .min_h(0.)
        .clip_soft(0.)
        .child(head)
        .child(
            col()
                .w_full()
                .grow(1.)
                .min_w(0.)
                .min_h(0.)
                .px(4.)
                .child(terminal_surface(state, kit, metrics, Some(tab))),
        )
}
