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
    fn for_item(item: &SessionItem) -> Self {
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
            "default" => "未分组",
            "system" => "本地终端",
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
                    "已打开"
                } else if item.kind == SessionKind::Local {
                    "本地"
                } else {
                    page.label()
                };
                let extra = if state.manager.hide_addresses {
                    page.label().to_owned()
                } else {
                    format!("{} {}", page.label(), item.note)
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
                        let name = if f.name.is_empty() {
                            format!("{} · {}", item.name, f.bind_port)
                        } else {
                            f.name.clone()
                        };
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
                            "隧道",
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
                        format!("{}   ·   {n} 个连接", page.label()),
                        "分组",
                        &glyphs::FOLDER,
                        Choice::Folder(*page, group.name.clone()),
                        "文件夹",
                        50,
                    );
                }
            }
        }
    }
    for (i, cmd) in store.quick_commands().iter().enumerate() {
        let group = if cmd.group.is_empty() {
            "快捷命令"
        } else {
            &cmd.group
        };
        offer(
            Filter::Commands,
            &cmd.name,
            group.to_owned(),
            "填入",
            &icons::BOOK,
            Choice::Command(i),
            "命令",
            55,
        );
    }
    for page in visible {
        offer(
            Filter::Settings,
            page.new_label(),
            "连接中心".to_owned(),
            page.label(),
            &glyphs::PLUS,
            Choice::New(page),
            "新建连接",
            60,
        );
    }
    offer(
        Filter::Settings,
        "新建分组",
        "连接中心".into(),
        "分组",
        &glyphs::FOLDER,
        Choice::Group,
        "文件夹",
        61,
    );
    offer(
        Filter::Settings,
        "管理协议",
        "显示、隐藏或调整协议顺序".into(),
        "设置",
        &icons::SETTINGS,
        Choice::Protocols,
        "连接中心",
        62,
    );
    offer(
        Filter::Settings,
        if state.manager.hide_addresses {
            "显示地址"
        } else {
            "隐藏地址"
        },
        "连接列表".into(),
        "设置",
        &glyphs::EYE,
        Choice::ToggleAddresses,
        "隐私",
        63,
    );
    offer(
        Filter::Settings,
        "版本与更新",
        format!("XenTerm {}", crate::version::VERSION),
        "设置",
        &icons::REFRESH,
        Choice::Updates,
        "下载 重启",
        64,
    );
    if matches!(search.filter, Filter::Connections | Filter::All) {
        if let Some(dest) = address::parse(&search.query.text)
            .filter(|addr| state.visible_protocols().any(|p| p == addr.page))
        {
            let detail = if state.manager.hide_addresses {
                "在新建连接窗口中确认".into()
            } else {
                format!("{}  ·  端口 {}", dest.host, dest.port)
            };
            rows.push(ResultRow {
                category: Filter::Connections,
                title: format!("填写 {} 连接", dest.page.label()),
                detail,
                label: "新建",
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
                self.set_scope(BrowseScope::Group(name.clone()));
                self.manager.collapsed_groups.remove(&self.browse_scope);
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
                        self.manager.show_notice("请先打开可输入命令的终端。");
                        return;
                    }
                    self.show_terminal();
                    self.layout.show_command = true;
                    self.command_edit.replace_text(snippet.command);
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
        if !(e.mods.ctrl || e.mods.cmd) || e.mods.alt {
            return false;
        }
        if matches!(&e.key,Key::Text(s) if s.eq_ignore_ascii_case("f") && e.mods.shift)
            || (self.workspace == Workspace::Manager
                && matches!(&e.key,Key::Text(s) if s.eq_ignore_ascii_case("k") && !e.mods.shift))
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
