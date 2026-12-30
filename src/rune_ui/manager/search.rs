//! Search the current profile without contacting hosts or looking at credentials.
//! Query text and results are kept out of the persisted view settings.
use super::*;
use rune::Icon;

mod panel;
pub(super) use panel::overlay;

#[derive(Default)]
pub(super) struct Search {
    open: bool,
    query: TextEdit,
    index: usize,
    filter: Filter,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Filter {
    #[default]
    All,
    Connections,
    Groups,
    Commands,
    Settings,
}

enum Choice {
    Connect(ProtocolPage, String),
    Draft(address::Address),
    Tunnel(String),
    Folder(ProtocolPage, String),
    New(ProtocolPage),
    Command(usize),
    Protocols,
    Updates,
    ToggleAddresses,
    Group,
}

struct ResultRow {
    category: Filter,
    title: String,
    detail: String,
    label: &'static str,
    glyph: &'static Icon,
    choice: Choice,
    rank: usize,
}

impl ProtocolPage {
    pub(super) fn for_item(item: &SessionItem) -> Self {
        match item.kind {
            SessionKind::Rdp => Self::Rdp,
            SessionKind::Vnc => Self::Vnc,
            SessionKind::Telnet => Self::Telnet,
            _ => Self::Ssh,
        }
    }
}

fn tag_icon(page: ProtocolPage) -> &'static Icon {
    match page {
        ProtocolPage::Rdp | ProtocolPage::Vnc => &icons::MONITOR,
        ProtocolPage::Telnet => &icons::NETWORK,
        ProtocolPage::Ssh => &icons::SERVER,
        ProtocolPage::Forward => &icons::TUNNEL,
    }
}

fn protocol_label(page: ProtocolPage) -> &'static str {
    match page {
        ProtocolPage::Forward => t("隧道", "Tunnel"),
        _ => page.label(),
    }
}

fn tunnel_title(owner: &str, name: &str, index: usize, visible_port: Option<u16>) -> String {
    if !name.is_empty() {
        return name.to_owned();
    }
    match visible_port {
        Some(port) => format!("{owner} · {port}"),
        None => format!("{owner} · {} {}", t("隧道", "Tunnel"), index + 1),
    }
}

fn results(state: &State) -> Vec<ResultRow> {
    let search = &state.manager.search;
    let query = search.query.text.trim().to_lowercase();
    let terms: Vec<_> = query.split_whitespace().collect();
    let mut rows = Vec::new();
    let mut offer = |category,
                     title: &str,
                     detail: String,
                     label: &'static str,
                     glyph: &'static Icon,
                     choice,
                     keywords: &str,
                     rank: usize| {
        if search.filter != Filter::All && search.filter != category {
            return;
        }
        let mut priority = rank;
        if !terms.is_empty() {
            let name = title.to_lowercase();
            let haystack = format!("{name} {detail} {label} {keywords}").to_lowercase();
            if !terms.iter().all(|t| haystack.contains(t)) {
                return;
            }
            if name == query {
                priority = 0;
            } else if name.starts_with(&query) {
                priority = 1;
            } else if name.contains(&query) {
                priority = 2;
            }
        }
        rows.push(ResultRow {
            category,
            title: title.to_owned(),
            detail,
            label,
            glyph,
            choice,
            rank: priority,
        });
    };
    let store = state.store.borrow();
    let recent = store.session_recent();
    let visible = state.visible_protocols().collect::<Vec<_>>();
    for group in &state.groups {
        let folder = match group.name.as_str() {
            "default" => t("未分组", "Ungrouped"),
            "system" => t("本地终端", "Local terminal"),
            _ => &group.name,
        };
        let mut counts = HashMap::<ProtocolPage, usize>::new();
        for item in &group.sessions {
            let page = ProtocolPage::for_item(item);
            if visible.contains(&page) {
                *counts.entry(page).or_default() += 1;
                let open = state.open_tabs.contains(&item.id);
                let description = if state.manager.hide_addresses || item.kind == SessionKind::Local
                {
                    folder.to_owned()
                } else {
                    format!("{}   ·   {folder}", item.detail)
                };
                let icon = if item.kind == SessionKind::Local {
                    &icons::TERMINAL
                } else {
                    tag_icon(page)
                };
                let label = if open {
                    t("已打开", "Open")
                } else if item.kind == SessionKind::Local {
                    t("本地", "Local")
                } else {
                    protocol_label(page)
                };
                let extra = if state.manager.hide_addresses {
                    protocol_label(page).to_owned()
                } else {
                    format!("{} {}", protocol_label(page), item.note)
                };
                let order = if open {
                    3
                } else if let Some(index) = recent.iter().position(|id| id == &item.id) {
                    4 + index.min(30)
                } else {
                    40
                };
                offer(
                    Filter::Connections,
                    &item.name,
                    description,
                    label,
                    icon,
                    Choice::Connect(page, item.id.clone()),
                    &extra,
                    order,
                );
            }
            if item.kind == SessionKind::Ssh && visible.contains(&ProtocolPage::Forward) {
                if let Some(owner) = store.get(&item.id) {
                    for (i, f) in owner.forwards.iter().enumerate() {
                        let name = tunnel_title(
                            &item.name,
                            &f.name,
                            i,
                            (!state.manager.hide_addresses).then_some(f.bind_port),
                        );
                        let detail = if state.manager.hide_addresses {
                            item.name.clone()
                        } else {
                            let (from, to) = crate::core::tunnel::describe(f);
                            format!("{}   ·   {from} → {to}", item.name)
                        };
                        offer(
                            Filter::Connections,
                            &name,
                            detail,
                            t("隧道", "Tunnel"),
                            &icons::TUNNEL,
                            Choice::Tunnel(format!("{}:forward:{i}", item.id)),
                            &f.kind,
                            42,
                        );
                    }
                }
            }
        }
        if !crate::config::is_reserved_session_group(&group.name) {
            for page in &visible {
                if let Some(n) = counts.get(page) {
                    offer(
                        Filter::Groups,
                        folder,
                        if is_en() {
                            let unit = if *n == 1 { "connection" } else { "connections" };
                            format!("{}   ·   {n} {unit}", protocol_label(*page))
                        } else {
                            format!("{}   ·   {n} 个连接", protocol_label(*page))
                        },
                        t("分组", "Group"),
                        &glyphs::FOLDER,
                        Choice::Folder(*page, group.name.clone()),
                        t("文件夹", "folder"),
                        50,
                    );
                }
            }
        }
    }
    for (i, cmd) in store.quick_commands().iter().enumerate() {
        let group = if cmd.group.is_empty() {
            t("快捷命令", "Quick commands")
        } else {
            &cmd.group
        };
        offer(
            Filter::Commands,
            &cmd.name,
            group.to_owned(),
            t("填入", "Insert"),
            &icons::BOOK,
            Choice::Command(i),
            t("命令", "command"),
            55,
        );
    }
    for page in visible {
        offer(
            Filter::Settings,
            if is_en() {
                match page {
                    ProtocolPage::Ssh => "New SSH connection",
                    ProtocolPage::Rdp => "New RDP connection",
                    ProtocolPage::Vnc => "New VNC connection",
                    ProtocolPage::Telnet => "New Telnet connection",
                    ProtocolPage::Forward => "New tunnel",
                }
            } else {
                page.new_label()
            },
            t("连接中心", "Connection center").to_owned(),
            protocol_label(page),
            &glyphs::PLUS,
            Choice::New(page),
            t("新建连接", "new connection"),
            60,
        );
    }
    offer(
        Filter::Settings,
        t("新建分组", "New group"),
        t("连接中心", "Connection center").into(),
        t("分组", "Group"),
        &glyphs::FOLDER,
        Choice::Group,
        t("文件夹", "folder"),
        61,
    );
    offer(
        Filter::Settings,
        t("管理协议", "Manage protocols"),
        t(
            "显示、隐藏或调整协议顺序",
            "Show, hide or reorder protocols",
        )
        .into(),
        t("设置", "Settings"),
        &icons::SETTINGS,
        Choice::Protocols,
        t("连接中心", "Connection center"),
        62,
    );
    offer(
        Filter::Settings,
        if state.manager.hide_addresses {
            t("显示地址", "Show addresses")
        } else {
            t("隐藏地址", "Hide addresses")
        },
        t("连接列表", "Connection list").into(),
        t("设置", "Settings"),
        &glyphs::EYE,
        Choice::ToggleAddresses,
        t("隐私", "privacy"),
        63,
    );
    offer(
        Filter::Settings,
        t("版本与更新", "Version and updates"),
        format!("XenTerm {}", crate::version::VERSION),
        t("设置", "Settings"),
        &icons::REFRESH,
        Choice::Updates,
        t("下载 重启", "download restart"),
        64,
    );
    if matches!(search.filter, Filter::Connections | Filter::All) {
        if let Some(dest) = address::parse(&search.query.text)
            .filter(|addr| state.visible_protocols().any(|p| p == addr.page))
        {
            let detail = if state.manager.hide_addresses {
                t(
                    "在新建连接窗口中确认",
                    "Confirm in the new connection dialog",
                )
                .into()
            } else {
                format!("{}  ·  {} {}", dest.host, t("端口", "Port"), dest.port)
            };
            rows.push(ResultRow {
                category: Filter::Connections,
                title: if is_en() {
                    format!("Set up {} connection", protocol_label(dest.page))
                } else {
                    format!("填写 {} 连接", protocol_label(dest.page))
                },
                detail,
                label: t("新建", "New"),
                glyph: &glyphs::PLUS,
                choice: Choice::Draft(dest),
                rank: 39,
            });
        }
    }
    rows.sort_by_key(|r| r.rank);
    rows
}

impl State {
    pub(in crate::rune_ui) fn search_open(&self) -> bool {
        self.manager.search.open
    }

    pub(in crate::rune_ui) fn open_search(&mut self, tx: &mut Tx) {
        self.manager.popup = None;
        self.manager.drawer = false;
        self.manager.search = Search {
            open: true,
            ..Default::default()
        };
        tx.focus_in("global-query", "input", true);
    }

    fn close_search(&mut self) {
        self.manager.search = Search::default();
    }

    fn choose_search(&mut self, choice: &Choice, tx: &mut Tx) {
        if !self.manager.search.open {
            return;
        }
        self.close_search();
        match choice {
            Choice::Draft(addr) => {
                self.set_protocol(addr.page);
                self.open_connection_editor();
                self.prefill_destination(&addr.host, &addr.user, addr.port);
            }
            Choice::Connect(page, id) => {
                self.set_protocol(*page);
                self.open_saved(id);
                if self.workspace == Workspace::Terminal {
                    tx.focus("terminal-surface", false);
                }
            }
            Choice::Folder(page, name) => {
                self.set_protocol(*page);
                self.session_search.replace_text("");
                self.manager.search_all_groups = false;
                self.set_scope(BrowseScope::Group(name.clone()));
                self.reveal_group(name);
            }
            Choice::Tunnel(id) => {
                self.set_protocol(ProtocolPage::Forward);
                self.session_search.replace_text("");
                self.set_scope(BrowseScope::All);
                self.connection_table.reveal(id.clone(), tx);
            }
            Choice::New(page) => {
                self.set_protocol(*page);
                self.open_connection_editor();
            }
            Choice::Command(index) => {
                let snippet = self.store.borrow().quick_commands().get(*index).cloned();
                if let Some(snippet) = snippet {
                    if !self
                        .selected
                        .as_ref()
                        .is_some_and(|id| self.handles.contains_key(id))
                    {
                        self.manager.show_notice(t(
                            "请先打开可输入命令的终端。",
                            "Open a terminal that accepts commands first.",
                        ));
                        return;
                    }
                    self.show_terminal();
                    self.fill_command(snippet.command);
                    tx.focus_in("command-input", "input", true);
                }
            }
            Choice::Protocols => self.open_protocols(),
            Choice::Group => {
                self.show_manager();
                self.open_group_editor();
            }
            Choice::Updates => self.manager.updates = true,
            Choice::ToggleAddresses => self.toggle_addresses(),
        }
    }

    pub(in crate::rune_ui) fn global_keys(&mut self, e: &KeyEvent, tx: &mut Tx) -> bool {
        // Let text fields, menus, dialogs and active drags handle Escape first.
        if self.workspace == Workspace::Manager
            && e.key == Key::Escape
            && self.manager.popup.is_none()
            && self.manager.resize_origin.is_none()
            && self.drag_over_group.is_none()
            && !(self.session_search.focused && !self.session_search.text.is_empty())
            && self.has_row_selection()
        {
            self.clear_checks();
            tx.instant();
            return true;
        }
        let hotkey = terminal_shortcuts::chord(e);
        if self.workspace == Workspace::Manager && !e.mods.shift && hotkey == Some('f') {
            super::focus_search(self, tx);
            return true;
        }
        if e.mods.shift && hotkey == Some('f')
            || (self.workspace == Workspace::Manager && !e.mods.shift && hotkey == Some('k'))
        {
            self.open_search(tx);
            return true;
        }
        false
    }

    #[cfg(test)]
    pub(in crate::rune_ui) fn preview_palette(&mut self, query: &str) {
        self.manager.search = Search {
            open: true,
            query: TextEdit::new(query),
            ..Default::default()
        };
    }
}

#[cfg(test)]
mod tests {
    use super::tunnel_title;

    #[test]
    fn hidden_tunnel_uses_ordinal_and_keeps_custom_names() {
        let hidden = tunnel_title("demo", "", 1, None);
        assert!(hidden.ends_with(" 2"));
        assert!(!hidden.contains("10080"));
        assert_eq!(tunnel_title("demo", "", 1, Some(10080)), "demo · 10080");
        assert_eq!(tunnel_title("demo", "开发", 1, None), "开发");
    }
}
