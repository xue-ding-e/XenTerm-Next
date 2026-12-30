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
pub(in crate::rune_ui) struct Rule {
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
        "dynamic" => t("动态代理", "Dynamic proxy"),
        "remote" => t("远程转发", "Remote forwarding"),
        _ => t("本地转发", "Local forwarding"),
    }
}

pub(super) fn visible_ids(s: &State) -> HashSet<String> {
    rows(s, None).iter().map(Rule::id).collect()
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
    // Table keys contain a positional index for navigation. Keep the actual
    // rule as well: deleting an earlier sibling can reuse a still-valid key.
    pub(in crate::rune_ui) fn focused_tunnel(&self) -> Option<Rule> {
        if self.protocol_page != ProtocolPage::Forward {
            return None;
        }
        let table = &self.connection_table;
        let key = table.cursor()?;
        if !table.is_selected(key) || table.selected_len() != 1 {
            return None;
        }
        rows(self, None).into_iter().find(|rule| rule.id() == key)
    }

    pub(super) fn visible_tunnel_for(&self, owner: &str) -> Option<String> {
        rows(self, None)
            .into_iter()
            .find(|r| r.owner == owner)
            .map(|r| r.id())
    }

    pub(super) fn restore_tunnel(&mut self, previous: Option<Rule>) {
        let current = previous.and_then(|prior| {
            let mut matching = rows(self, None)
                .into_iter()
                .filter(|r| r.owner == prior.owner && r.definition == prior.definition);
            let first = matching.next()?;
            // Imported profiles can contain duplicate definitions. A
            // non-unique match is not a safe keyboard activation target.
            matching.next().is_none().then(|| first.id())
        });
        if let Some(key) = current {
            self.connection_table.select(key);
        } else {
            self.clear_checks();
        }
    }

    pub(in crate::rune_ui) fn reveal_tunnel_owner(
        &mut self,
        id: &str,
        previous: Option<Rule>,
        tx: &mut Tx,
    ) {
        if previous.as_ref().is_some_and(|r| r.owner == id) {
            self.restore_tunnel(previous);
        } else {
            self.clear_checks();
            if let Some(key) = self.visible_tunnel_for(id) {
                self.connection_table.select(key);
            }
        }
        if let Some(key) = self.connection_table.cursor() {
            tx.scroll_into_view_in("connection-table", key.to_owned());
        }
    }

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
            self.manager.show_notice(t(
                "规则已变化，请刷新列表。",
                "Rule changed. Refresh the list.",
            ));
            return;
        }
        let Some(handle) = self.handles.get(&rule.owner) else {
            // Explicit Connect on a forwarding rule opens the original
            // profile with listeners. Reusing a split PTY here would leave
            // its ports closed or silently assign them to another pane.
            let previous = self.selected.clone();
            let added = self.panes.restore_primary(&rule.owner);
            self.select(rule.owner.clone());
            self.connect_selected();
            if !self.handles.contains_key(&rule.owner) {
                if added {
                    self.panes.close(&rule.owner);
                }
                self.selected = previous;
                self.manager.show_notice(self.status.clone());
            }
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
                self.manager.show_notice(t(
                    "SSH 会话正在初始化，请等待转发列表就绪。",
                    "SSH is starting. Wait for the forwarding list to load.",
                ));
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
            self.manager.show_notice(t(
                "会话已关闭，请重新连接。",
                "Session closed. Reconnect to continue.",
            ));
        }
    }

    fn edit_tunnel(&mut self, rule: &Rule) {
        if rule.status(self).is_some_and(|r| r.active) {
            self.manager.show_notice(t(
                "请先停止此隧道。远程转发随 SSH 会话关闭。",
                "Stop this tunnel first. Remote forwarding stops when the SSH session ends.",
            ));
            return;
        }
        self.manager.tunnels.editor = Some(form::Draft::from_rule(rule.clone(), self));
    }

    fn remove_tunnel(&mut self) {
        let Some(rule) = self.manager.tunnels.removing.take() else {
            return;
        };
        if self.handles.contains_key(&rule.owner) {
            self.manager.show_notice(t(
                "请先关闭该 SSH 会话，以免已运行的转发和保存配置不一致。",
                "Close the SSH session first to keep active and saved rules in sync.",
            ));
            return;
        }
        let Some(mut profile) = self.store.borrow().get(&rule.owner).cloned() else {
            return;
        };
        if profile.forwards.get(rule.index) != Some(&rule.definition) {
            self.manager.show_notice(t(
                "规则已变化，未执行删除。",
                "Rule changed. Nothing was deleted.",
            ));
            return;
        }
        profile.forwards.remove(rule.index);
        let saved = self.store.borrow_mut().upsert_and_save(profile);
        if saved.is_err() {
            self.manager.show_notice(t(
                "未能删除转发规则。",
                "Could not delete the forwarding rule.",
            ));
            return;
        }
        // Rule keys include the index. Deleting one renumbers its siblings.
        self.clear_checks();
        self.refresh();
    }
}

fn main_action(s: &State, kit: &Kit, rule: &Rule) -> El {
    let saved = rule.clone();
    let connected = s.handles.contains_key(&rule.owner);
    let remote = rule.definition.kind == "remote";
    let stopping = connected && !remote && rule.status(s).is_some_and(|t| t.active);
    let (label, help) = if !connected {
        (
            t("连接", "Connect"),
            t(
                "连接 SSH 并启动该主机已保存的转发规则",
                "Connect via SSH and start all saved forwards for this host",
            ),
        )
    } else if remote {
        (
            t("查看", "View"),
            t(
                "远程转发随 SSH 会话启停",
                "Remote forwarding starts and stops with the SSH session",
            ),
        )
    } else {
        (
            if stopping {
                t("停止", "Stop")
            } else {
                t("启动", "Start")
            },
            t(
                "控制当前 SSH 会话中的转发",
                "Control forwarding in this SSH session",
            ),
        )
    };
    let button = if stopping {
        Button::new(label)
            .variant(ButtonVariant::Outline)
            .skin_with(|b| b.ink(Color::srgb(0xfab061)))
    } else {
        action(label)
    };
    button
        .help(help)
        .on_press(move |s: &mut State| s.change_tunnel(&saved))
        .build(kit)
        .size(if is_en() { 70. } else { ACTION_WIDTH }, ACTION_HEIGHT)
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
                        text(
                            runtime
                                .map(|r| r.status.as_str())
                                .unwrap_or(t("未启动", "Not started")),
                        )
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
                        Button::new(t("编辑", "Edit"))
                            .variant(ButtonVariant::Ghost)
                            .on_press(move |s: &mut State| s.edit_tunnel(&edit))
                            .build(kit)
                            .size(44., ACTION_HEIGHT),
                    )
                    .child(
                        icon_button(t("删除规则", "Delete rule"), &icons::TRASH)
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

pub(super) fn table(state: &State, kit: &Kit, height: f32) -> El {
    let entries = Rc::new(rows(state, None));
    let count = entries.len();
    let keys = entries.clone();
    let open = entries.clone();
    let can_open = state.table_activation();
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
    .name(t("隧道列表", "Tunnels"))
    .scroll_wide(true)
    .scroll_bar_styled(scroll_style(kit).width(7.).hover_width(9.))
    .frozen_trailing_columns(1)
    .on_select(|s, _, _| s.manager.tree_origin = None)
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
    .column(
        TableColumn::new("type", t("类型", "Type"))
            .width(if is_en() { 164. } else { 103. })
            .sortable(),
    )
    .column(
        TableColumn::new("name", t("名称", "Name"))
            .min(124.)
            .flex(1.)
            .sortable(),
    )
    .column(
        TableColumn::new("server", t("服务器", "Server"))
            .min(120.)
            .flex(1.)
            .sortable(),
    )
    .column(
        TableColumn::new("mapping", t("转发映射", "Port mapping"))
            .min(216.)
            .flex(1.65),
    )
    .column(
        TableColumn::new("status", t("状态", "Status"))
            .width(if is_en() { 116. } else { 95. })
            .resizable(false),
    )
    .column(
        TableColumn::new("actions", t("操作", "Actions"))
            .width(if is_en() { 196. } else { 170. })
            .resizable(false),
    )
    .cell(move |s, i, c| render_cell(s, &k, &entries[i], c))
    .on_open(move |s, id, tx| {
        if !can_open(id, tx) {
            return;
        }
        if let Some(item) = open.iter().find(|r| r.id() == id) {
            s.edit_tunnel(item);
        }
    })
    .row(|_, _, r| r.child(rule()))
    .style(TableStyle {
        row_height: ROW,
        header_height: HEADER,
        rule: line(),
        selected: focused_row(),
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
        .border(1., boundary())
        .clip_rounded(6.)
        .child(table)
        .children(table_background(state, count, HEADER, height))
        .children((count == 0).then(|| {
            col()
                .pin(Some(0.), Some(HEADER), Some(0.), Some(0.))
                .center()
                .gap(12.)
                .child(icon(&icons::TUNNEL, 36.).color(quiet()))
                .child(
                    text(t("暂无匹配的隧道", "No matching tunnels"))
                        .font(kit.ty.ui)
                        .color(quiet()),
                )
                .child(
                    action(t("新建隧道", "New tunnel"))
                        .on_press(State::open_forward_editor)
                        .build(kit),
                )
        }))
}

pub(in crate::rune_ui) fn dock(state: &State, kit: &Kit) -> El {
    let items = state
        .selected
        .as_deref()
        .map(|id| rows(state, Some(state.panes.source(id))))
        .unwrap_or_default();
    let mut list = col().w_full().padding(10.).gap(8.).child(
        row()
            .w_full()
            .items_center()
            .child(
                text(t("端口转发", "Port forwarding"))
                    .font(kit.ty.ui_medium)
                    .color(ink()),
            )
            .child(el().grow(1.))
            .child(
                icon_tool(t("新建隧道", "New tunnel"), &glyphs::PLUS)
                    .on_press(State::open_forward_editor)
                    .build(kit),
            ),
    );
    if items.is_empty() {
        list = list.child(
            text(t("未配置转发规则", "No forwarding rules"))
                .font(kit.ty.ui)
                .color(quiet()),
        );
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
        Dialog::new("remove-tunnel", t("删除转发规则", "Delete forwarding rule"))
            .open(true)
            .width(420_f32.min((size.0 - 32.).max(1.)))
            .fit()
            .body_padded(true)
            .child(
                text(if is_en() {
                    format!("Delete “{}” from “{}”?", rule.title(), rule.server)
                } else {
                    format!("从「{}」删除「{}」？", rule.server, rule.title())
                })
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
                        Button::new(t("取消", "Cancel"))
                            .variant(ButtonVariant::Ghost)
                            .on_press(|s: &mut State| s.manager.tunnels.removing = None)
                            .build(kit),
                    )
                    .child(
                        action(t("删除", "Delete"))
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
