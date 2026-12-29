//! Standalone tunnel manager. Saved rules stay attached to the SSH profile
//! so CLI, MCP and the desktop see a single set of forwarding definitions.
use super::*;
use crate::config::PortForward;
use crate::core::tunnel;
use crate::session::protocol::SessionCommand;
use rune_kit::{Cell, Dialog, Table, TableColumn, TableStyle};
use std::borrow::Cow;

mod form;

#[derive(Default)]
pub(super) struct TunnelUi {
    editor: Option<form::Draft>,
    removing: Option<Rule>,
}

#[derive(Clone)]
struct Rule {
    owner: String,
    server: String,
    index: usize,
    definition: PortForward,
}

impl Rule {
    fn id(&self) -> String {
        format!("{}:forward:{}", self.owner, self.index)
    }
    fn title(&self) -> String {
        if self.definition.name.is_empty() {
            format!(
                "{} · {}",
                label(&self.definition.kind),
                self.definition.bind_port
            )
        } else {
            self.definition.name.clone()
        }
    }
    fn status<'a>(&self, s: &'a State) -> Option<&'a RuntimeTunnelInfo> {
        let saved = &self.definition;
        let bind = if saved.bind_addr.trim().is_empty() {
            "127.0.0.1"
        } else {
            saved.bind_addr.trim()
        };
        s.handles.get(&self.owner)?;
        s.session_aux.get(&self.owner)?.tunnels.iter().find(|t| {
            t.kind == saved.kind
                && t.bind_addr == bind
                && t.bind_port == saved.bind_port
                && (saved.kind == "dynamic"
                    || (t.host == saved.host && t.host_port == saved.host_port))
        })
    }
}

fn label(kind: &str) -> &'static str {
    match kind {
        "dynamic" => "动态代理",
        "remote" => "远程转发",
        _ => "本地转发",
    }
}

fn rows(s: &State, server: Option<&str>) -> Vec<Rule> {
    let q = if server.is_none() {
        s.session_search.text.trim().to_lowercase()
    } else {
        String::new()
    };
    let store = s.store.borrow();
    let frequent = store.frequent_sessions();
    let mut result = Vec::new();
    for owner in store
        .sessions()
        .iter()
        .filter(|r| r.kind == SessionKind::Ssh)
    {
        if let Some(id) = server {
            if owner.id != id {
                continue;
            }
        } else {
            let included = match &s.browse_scope {
                BrowseScope::All => true,
                BrowseScope::Favorites => store.is_session_favorite(&owner.id),
                BrowseScope::Recent => store.session_recent().contains(&owner.id),
                BrowseScope::Frequent => frequent.contains(&owner.id),
                BrowseScope::Group(name) => {
                    (!q.is_empty() && s.manager.search_all_groups) || &owner.group == name
                }
            };
            if !included {
                continue;
            }
        }
        for (index, f) in owner.forwards.iter().enumerate() {
            let (bind, dest) = tunnel::describe(f);
            if !q.is_empty()
                && ![
                    owner.name.as_str(),
                    f.name.as_str(),
                    label(&f.kind),
                    &bind,
                    &dest,
                ]
                .iter()
                .any(|text| text.to_lowercase().contains(&q))
            {
                continue;
            }
            result.push(Rule {
                owner: owner.id.clone(),
                server: owner.name.clone(),
                index,
                definition: f.clone(),
            });
        }
    }
    if let Some((column, dir)) = s.connection_table.sort() {
        result.sort_by(|a, b| {
            dir.apply(match column {
                "type" => a.definition.kind.cmp(&b.definition.kind),
                "server" => a.server.cmp(&b.server),
                "name" => a.title().cmp(&b.title()),
                _ => std::cmp::Ordering::Equal,
            })
        });
    }
    result
}

impl State {
    pub(in crate::rune_ui) fn open_forward_editor(&mut self) {
        let mut d = form::Draft::default();
        if let BrowseScope::Group(g) = &self.browse_scope {
            d.group = g.clone();
        }
        if self.workspace == Workspace::Terminal {
            if let Some(item) = self
                .selected_session()
                .filter(|r| r.kind == SessionKind::Ssh)
            {
                d.owner = item.id.clone();
                d.group = self
                    .store
                    .borrow()
                    .get(&item.id)
                    .map(|s| s.group.clone())
                    .unwrap_or_default();
            }
        }
        self.manager.tunnels.editor = Some(d);
    }

    fn change_tunnel(&mut self, rule: &Rule) {
        if !self
            .store
            .borrow()
            .get(&rule.owner)
            .is_some_and(|s| s.forwards.get(rule.index) == Some(&rule.definition))
        {
            self.manager.show_notice("规则已变化，请刷新列表。");
            return;
        }
        let Some(handle) = self.handles.get(&rule.owner) else {
            self.open_saved(&rule.owner);
            return;
        };
        if rule.definition.kind == "remote" {
            self.select(rule.owner.clone());
            self.show_terminal();
            return;
        }
        let active = rule.status(self);
        let command = if let Some(tunnel) = active.filter(|r| r.active) {
            SessionCommand::StopTunnel(tunnel.id.clone())
        } else {
            if !self
                .session_aux
                .get(&rule.owner)
                .is_some_and(|a| a.tunnels_ready)
            {
                self.manager
                    .show_notice("SSH 会话正在初始化，请等待转发列表就绪。");
                return;
            }
            let id = active
                .map(|t| t.id.clone())
                .unwrap_or_else(|| format!("runtime-{}", uuid::Uuid::new_v4()));
            SessionCommand::AddTunnel {
                id,
                forward: rule.definition.clone(),
            }
        };
        if handle.commands.send(command).is_err() {
            self.manager.show_notice("会话已关闭，请重新连接。");
        }
    }

    fn edit_tunnel(&mut self, rule: &Rule) {
        if rule.status(self).is_some_and(|r| r.active) {
            self.manager
                .show_notice("请先停止此隧道。远程转发随 SSH 会话关闭。");
            return;
        }
        self.manager.tunnels.editor = Some(form::Draft::from_rule(rule.clone(), self));
    }

    fn remove_tunnel(&mut self) {
        let Some(rule) = self.manager.tunnels.removing.take() else {
            return;
        };
        if self.handles.contains_key(&rule.owner) {
            self.manager
                .show_notice("请先关闭该 SSH 会话，以免已运行的转发和保存配置不一致。");
            return;
        }
        let Some(mut profile) = self.store.borrow().get(&rule.owner).cloned() else {
            return;
        };
        if profile.forwards.get(rule.index) != Some(&rule.definition) {
            self.manager.show_notice("规则已变化，未执行删除。");
            return;
        }
        profile.forwards.remove(rule.index);
        let saved = self.store.borrow_mut().upsert_and_save(profile);
        if saved.is_err() {
            self.manager.show_notice("未能删除转发规则。");
            return;
        }
        self.refresh();
    }
}

fn main_action(s: &State, kit: &Kit, rule: &Rule) -> El {
    let saved = rule.clone();
    let label = if !s.handles.contains_key(&rule.owner) {
        "连接"
    } else if rule.definition.kind == "remote" {
        "查看"
    } else if rule.status(s).is_some_and(|t| t.active) {
        "停止"
    } else {
        "启动"
    };
    let button = if label == "停止" {
        Button::new(label)
            .variant(ButtonVariant::Outline)
            .skin_with(|b| b.ink(Color::srgb(0xfab061)))
    } else {
        action(label)
    };
    button
        .help(if label == "连接" {
            "连接 SSH 并启动该主机已保存的转发规则"
        } else if label == "查看" {
            "远程转发随 SSH 会话启停"
        } else {
            "控制当前 SSH 会话中的转发"
        })
        .on_press(move |s: &mut State| s.change_tunnel(&saved))
        .build(kit)
        .size(ACTION_WIDTH, ACTION_HEIGHT)
        .key(format!("tunnel-action-{}", rule.id()))
        .px(4.)
}

fn mapping(rule: &Rule, hidden: bool) -> String {
    if hidden {
        return "••••••••".into();
    }
    let (from, to) = tunnel::describe(&rule.definition);
    if rule.definition.kind == "dynamic" {
        format!("{from}  ←  SOCKS5")
    } else {
        format!("{from}  →  {to}")
    }
}

fn render_cell(s: &State, kit: &Kit, rule: &Rule, col: &str) -> Cell {
    match col {
        "type" => Cell::text(label(&rule.definition.kind)),
        "server" => Cell::text(rule.server.clone()),
        "name" => Cell::text(rule.title()),
        "mapping" => Cell::text(mapping(rule, s.manager.hide_addresses)),
        "status" => {
            let runtime = rule.status(s);
            let running = runtime.is_some_and(|t| t.active);
            Cell::el(
                row()
                    .gap(7.)
                    .items_center()
                    .child(el().size(6., 6.).radius(3.).fill(if running {
                        green()
                    } else {
                        quiet()
                    }))
                    .child(
                        text(runtime.map(|r| r.status.as_str()).unwrap_or("未启动"))
                            .font(kit.ty.ui)
                            .color(if running { accent() } else { quiet() })
                            .truncate()
                            .shrink(),
                    ),
            )
        }
        "actions" => {
            let edit = rule.clone();
            let remove = rule.clone();
            Cell::el(
                row()
                    .w_full()
                    .items_center()
                    .gap(5.)
                    .child(el().grow(1.))
                    .child(main_action(s, kit, rule))
                    .child(
                        Button::new("编辑")
                            .variant(ButtonVariant::Ghost)
                            .on_press(move |s: &mut State| s.edit_tunnel(&edit))
                            .build(kit)
                            .size(44., ACTION_HEIGHT),
                    )
                    .child(
                        icon_button("删除规则", &icons::TRASH)
                            .on_press(move |s: &mut State| {
                                s.manager.tunnels.removing = Some(remove.clone())
                            })
                            .build(kit),
                    ),
            )
        }
        _ => Cell::text(""),
    }
}

pub(super) fn table(state: &State, kit: &Kit) -> El {
    let entries = Rc::new(rows(state, None));
    let count = entries.len();
    let keys = entries.clone();
    let open = entries.clone();
    let mut surface_kit = kit.clone();
    surface_kit.c.bg_base = Color::srgb(0x080808);
    let k = kit.clone();
    let head = kit.clone();
    let descending = state
        .connection_table
        .sort()
        .filter(|(_, dir)| !dir.is_ascending())
        .map(|(key, _)| key.to_owned());
    let table = Table::new(
        |s: &State| &s.connection_table,
        |s: &mut State| &mut s.connection_table,
        move |_| count,
        move |_, i| Cow::Owned(keys[i].id()),
    )
    .key("connection-table")
    .name("隧道列表")
    .scroll_wide(true)
    .frozen_trailing_columns(1)
    .on_reorder(|s, _, _, _| s.persist_columns())
    .on_header_secondary_press(|s, _, p, _| s.table_menu(Popup::Columns, p.x, p.y))
    .on_sort(move |s, column, dir, _| {
        if dir.is_ascending() && descending.as_deref() == Some(column) {
            s.connection_table.clear_sort();
        }
    })
    .header_cell(move |s, id, _| {
        (id == "actions").then(|| super::table::operation_heading(s, &head, 0.))
    })
    .on_column_resize_end(|s, _, _| s.persist_columns())
    .fit_on_double_click(true)
    .column(TableColumn::new("type", "类型").width(103.).sortable())
    .column(
        TableColumn::new("name", "名称")
            .min(124.)
            .flex(1.)
            .sortable(),
    )
    .column(
        TableColumn::new("server", "服务器")
            .min(120.)
            .flex(1.)
            .sortable(),
    )
    .column(TableColumn::new("mapping", "转发映射").min(216.).flex(1.65))
    .column(
        TableColumn::new("status", "状态")
            .width(95.)
            .resizable(false),
    )
    .column(
        TableColumn::new("actions", "操作")
            .width(170.)
            .resizable(false),
    )
    .cell(move |s, i, c| render_cell(s, &k, &entries[i], c))
    .on_open(move |s, id, _| {
        if let Some(item) = open.iter().find(|r| r.id() == id) {
            s.edit_tunnel(item);
        }
    })
    .row(|_, _, r| r.child(rule()))
    .style(TableStyle {
        row_height: ROW,
        header_height: HEADER,
        rule: line(),
        selected: selected(),
        cell_pad: 12.,
        ..TableStyle::from_kit(kit)
    })
    .zebra(false)
    .build(state, &surface_kit)
    .w_full()
    .h_full();
    col()
        .key("tunnels-table-frame")
        .grow(1.)
        .min_h(0.)
        .w_full()
        .border(HAIRLINE, line())
        .clip_rounded(6.)
        .child(table)
        .children((count == 0).then(|| {
            col()
                .pin(Some(0.), Some(HEADER), Some(0.), Some(0.))
                .center()
                .gap(12.)
                .child(icon(&icons::TUNNEL, 36.).color(quiet()))
                .child(text("暂无匹配的隧道").font(kit.ty.ui).color(quiet()))
                .child(
                    action("新建隧道")
                        .on_press(State::open_forward_editor)
                        .build(kit),
                )
        }))
}

pub(in crate::rune_ui) fn dock(state: &State, kit: &Kit) -> El {
    let items = state
        .selected
        .as_deref()
        .map(|id| rows(state, Some(id)))
        .unwrap_or_default();
    let mut list = col().w_full().padding(10.).gap(8.).child(
        row()
            .w_full()
            .items_center()
            .child(text("端口转发").font(kit.ty.ui_medium).color(ink()))
            .child(el().grow(1.))
            .child(
                icon_tool("新建隧道", &glyphs::PLUS)
                    .on_press(State::open_forward_editor)
                    .build(kit),
            ),
    );
    if items.is_empty() {
        list = list.child(text("未配置转发规则").font(kit.ty.ui).color(quiet()));
    }
    for item in items {
        let title = item.title();
        list = list.child(
            col()
                .key(item.id())
                .w_full()
                .gap(6.)
                .pb(9.)
                .child(rule())
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .child(
                            text(title)
                                .font(kit.ty.ui_medium)
                                .color(ink())
                                .min_w(0.)
                                .shrink()
                                .truncate(),
                        )
                        .child(el().grow(1.))
                        .child(main_action(state, kit, &item)),
                )
                .child(
                    text(mapping(&item, state.manager.hide_addresses))
                        .font(kit.ty.ui)
                        .color(quiet())
                        .wrap(),
                ),
        );
    }
    col()
        .w_full()
        .h_full()
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .child(list)
}

pub(super) fn overlays(s: &State, kit: &Kit, layers: &mut Vec<El>, size: (f32, f32)) -> bool {
    if let Some(d) = &s.manager.tunnels.editor {
        form::show(s, d, kit, layers, size);
        return true;
    }
    if let Some(rule) = &s.manager.tunnels.removing {
        Dialog::new("remove-tunnel", "删除转发规则")
            .open(true)
            .width(420.)
            .fit()
            .body_padded(true)
            .child(
                text(format!("从「{}」删除「{}」？", rule.server, rule.title()))
                    .font(kit.ty.ui)
                    .color(ink())
                    .wrap(),
            )
            .on_close(|s: &mut State| s.manager.tunnels.removing = None)
            .footer(
                row()
                    .w_full()
                    .gap(8.)
                    .items_center()
                    .child(el().grow(1.))
                    .child(
                        Button::new("取消")
                            .variant(ButtonVariant::Ghost)
                            .on_press(|s: &mut State| s.manager.tunnels.removing = None)
                            .build(kit),
                    )
                    .child(
                        action("删除")
                            .skin_with(|b| primary(b).fill(Color::srgb(0xb73537)))
                            .on_press(State::remove_tunnel)
                            .build(kit),
                    ),
            )
            .build(kit, layers);
        return true;
    }
    false
}
