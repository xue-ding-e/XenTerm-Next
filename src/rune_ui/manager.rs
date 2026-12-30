//! Connection center. Both columns use the same session snapshot, but the
//! navigation tree is independent of the table's current folder and sort.
use super::theme::*;
use super::*;
use crate::i18n::{is_en, t};
use rune::{icon, TextStyle};
use rune_kit::{glyphs, IconButtonVariant, Sidebar, SidebarRow};
use std::collections::HashSet;

mod address;
mod batch;
mod concurrent;
mod groups;
mod integration;
mod menus;
mod platform;
mod preferences;
mod search;
mod selection;
mod table;
mod tunnels;
pub(super) use tunnels::dock as tunnel_dock;
mod tree;
pub(super) use menus::{overlays, trigger, Popup};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum BrowseScope {
    All,
    Favorites,
    Recent,
    Frequent,
    Group(String),
}

impl BrowseScope {
    fn label(&self) -> &str {
        match self {
            Self::All => t("全部", "All"),
            Self::Favorites => t("收藏", "Favorites"),
            Self::Recent => t("最近连接", "Recent"),
            Self::Frequent => t("常用连接", "Frequent"),
            Self::Group(name) => name,
        }
    }
}

#[derive(Default)]
pub(super) struct Manager {
    group_ui: groups::GroupUi,
    integration: Option<integration::Draft>,
    batch: Option<batch::Draft>,
    concurrent: Option<concurrent::Console>,
    search: search::Search,
    protocols: preferences::Protocols,
    protocol_draft: Option<preferences::Protocols>,
    protocol_sort: rune_kit::SortableState,
    protocol_error: bool,
    sidebar_width: Option<f32>,
    resize_origin: Option<(f32, Option<f32>)>,
    pub(super) drawer: bool,
    tunnels: tunnels::TunnelUi,
    collapsed: bool,
    force_tree: bool,
    pages: HashMap<ProtocolPage, PageState>,
    collapsed_groups: HashSet<BrowseScope>,
    terminal_folds: HashSet<BrowseScope>,
    // A saved session can occur in several branches. Keep the clicked
    // occurrence separate from the list filter and batch checkboxes.
    tree_origin: Option<selection::Origin>,
    terminal_origin: Option<selection::Origin>,
    search_all_groups: bool,
    pub(super) hide_addresses: bool,
    expanded_details: bool,
    pub(super) popup: Option<Popup>,
    menu_position: Option<(f32, f32)>,
    pub(super) confirm_export: bool,
    import_preview: Option<(std::path::PathBuf, usize, usize)>,
    notice: Option<String>,
    checked: HashSet<String>,
    updates: bool,
    remote_storage: bool,
}

struct PageState {
    scope: BrowseScope,
    tree_origin: Option<selection::Origin>,
    tunnel_focus: Option<tunnels::Rule>,
    search: TextEdit,
    table: TableState,
    collapsed: HashSet<BrowseScope>,
    search_all_groups: bool,
}

impl Manager {
    pub(super) fn show_notice(&mut self, s: impl Into<String>) {
        self.notice = Some(s.into());
    }
}

impl State {
    // The manager can be left on a different protocol while an open tab
    // regains focus. Its filters and table cursor belong to that page.
    pub(super) fn sidebar_protocol(&self) -> ProtocolPage {
        if self.workspace == Workspace::Terminal {
            if let Some(item) = self.selected_session() {
                return ProtocolPage::for_item(item);
            }
        }
        self.protocol_page
    }

    fn tree_folds(&self) -> &HashSet<BrowseScope> {
        match self.workspace {
            Workspace::Manager => &self.manager.collapsed_groups,
            Workspace::Terminal => &self.manager.terminal_folds,
        }
    }

    fn tree_folds_mut(&mut self) -> &mut HashSet<BrowseScope> {
        match self.workspace {
            Workspace::Manager => &mut self.manager.collapsed_groups,
            Workspace::Terminal => &mut self.manager.terminal_folds,
        }
    }

    fn reveal_group(&mut self, target: &str) {
        let mut current = target.to_owned();
        let mut visited = HashSet::new();
        while !current.is_empty() && visited.insert(current.clone()) {
            self.tree_folds_mut()
                .remove(&BrowseScope::Group(current.clone()));
            current = groups::display(self, &current).parent;
        }
    }

    fn move_session_to_group(&mut self, drag: SessionDrag, target: String) {
        let destination = if target == "default" {
            String::new()
        } else {
            target
        };
        let mut store = self.store.borrow_mut();
        if !destination.is_empty()
            && (crate::config::is_reserved_session_group(&destination)
                || !store.session_group_exists(&destination))
        {
            self.manager.show_notice(t(
                "目标分组已变化，请刷新后重试。",
                "Group changed. Refresh and try again.",
            ));
            return;
        }
        let Some(mut session) = store.get(&drag.id).cloned() else {
            self.manager
                .show_notice(t("这条连接已不在列表中。", "Connection no longer listed."));
            return;
        };
        if session.group != destination {
            session.group = destination.clone();
            if store.upsert_and_save(session).is_err() {
                self.manager.show_notice(t(
                    "无法保存新的分组，连接仍在原来的位置。",
                    "Could not save. Connection stayed in its group.",
                ));
                return;
            }
        }
        drop(store);
        self.refresh();
        self.reveal_group(&destination);
        if self.workspace == Workspace::Manager {
            self.set_scope(if destination.is_empty() {
                BrowseScope::All
            } else {
                BrowseScope::Group(destination)
            });
            self.session_search.replace_text("");
            self.connection_table
                .select(if self.protocol_page == ProtocolPage::Forward {
                    format!("{}:forward:0", drag.id)
                } else {
                    drag.id
                });
        }
        self.status = t("连接分组已更新", "Connection group updated").into();
    }

    pub(super) fn set_scope(&mut self, scope: BrowseScope) {
        // Explicit navigation (including a drop or search result) can land
        // on the same group with different rows. Folding alone bypasses this.
        self.clear_checks();
        self.manager.drawer = false;
        if self.browse_scope != scope {
            self.browse_scope = scope;
            self.manager.search_all_groups = false;
        }
    }

    pub(super) fn set_protocol(&mut self, page: ProtocolPage) {
        if self.protocol_page != page {
            // Checkboxes and Shift ranges are temporary. Preserve a single
            // focused row, never a range without the matching batch actions.
            if !self.manager.checked.is_empty() || self.connection_table.selected_len() > 1 {
                self.clear_checks();
            }
            let tunnel_focus = self.focused_tunnel();
            let next = self
                .manager
                .pages
                .remove(&page)
                .unwrap_or_else(|| PageState {
                    scope: BrowseScope::All,
                    tree_origin: None,
                    tunnel_focus: None,
                    search: TextEdit::default(),
                    table: self.restored_table(page),
                    collapsed: HashSet::new(),
                    search_all_groups: false,
                });
            self.session_search.focused = false;
            self.manager.pages.insert(
                self.protocol_page,
                PageState {
                    tunnel_focus,
                    scope: std::mem::replace(&mut self.browse_scope, next.scope),
                    tree_origin: std::mem::replace(&mut self.manager.tree_origin, next.tree_origin),
                    table: std::mem::replace(&mut self.connection_table, next.table),
                    search_all_groups: std::mem::replace(
                        &mut self.manager.search_all_groups,
                        next.search_all_groups,
                    ),
                    search: std::mem::replace(&mut self.session_search, next.search),
                    collapsed: std::mem::replace(
                        &mut self.manager.collapsed_groups,
                        next.collapsed,
                    ),
                },
            );
            self.protocol_page = page;
            if page == ProtocolPage::Forward {
                self.restore_tunnel(next.tunnel_focus);
            } else {
                self.reconcile_rows();
            }
        }
        self.workspace = Workspace::Manager;
        self.manager.drawer = false;
        self.manager.popup = None;
    }

    fn session_open(&self, id: &str) -> bool {
        #[cfg(feature = "remote-desktop")]
        if self.desktop_handles.contains_key(id) {
            return true;
        }
        self.handles.keys().any(|tab| self.panes.source(tab) == id)
    }

    fn open_focused(&mut self, id: &str, tx: &mut Tx) {
        self.open_saved(id);
        if self.workspace == Workspace::Terminal
            && self.selected.as_deref().map(|tab| self.panes.source(tab)) == Some(id)
        {
            tx.instant();
            tx.focus("terminal-surface", false);
        }
    }

    fn open_saved(&mut self, id: &str) {
        self.manager.drawer = false;
        self.select(self.profile_tab(id).to_owned());
        self.connect_selected();
        #[cfg(feature = "remote-desktop")]
        if self.desktop_login.is_some() {
            return;
        }
        if self.workspace == Workspace::Manager {
            self.manager.notice = Some(self.status.clone());
        }
    }

    fn matches_filter(&self, item: &SessionItem, query: &str) -> bool {
        self.matches_page(self.protocol_page, item, query)
    }

    fn matches_page(&self, page: ProtocolPage, item: &SessionItem, query: &str) -> bool {
        let kind = match page {
            ProtocolPage::Ssh => matches!(
                item.kind,
                SessionKind::Ssh | SessionKind::Local | SessionKind::Serial
            ),
            ProtocolPage::Rdp => item.kind == SessionKind::Rdp,
            ProtocolPage::Vnc => item.kind == SessionKind::Vnc,
            ProtocolPage::Telnet => item.kind == SessionKind::Telnet,
            ProtocolPage::Forward => {
                item.kind == SessionKind::Ssh
                    && self
                        .store
                        .borrow()
                        .get(&item.id)
                        .is_some_and(|s| !s.forwards.is_empty())
            }
        };
        let builtin = item.kind == SessionKind::Local && item.id.starts_with("system:");
        kind && (!builtin || self.workspace == Workspace::Terminal)
            && (query.is_empty()
                || item.name.to_lowercase().contains(query)
                || item.detail.to_lowercase().contains(query)
                || item.note.to_lowercase().contains(query))
    }
}

fn saved_items(state: &State, ids: &[String]) -> Vec<SessionItem> {
    saved_on_page(state, state.protocol_page, ids)
}

fn saved_on_page(state: &State, page: ProtocolPage, ids: &[String]) -> Vec<SessionItem> {
    let all = state
        .groups
        .iter()
        .flat_map(|g| &g.sessions)
        .map(|s| (s.id.as_str(), s))
        .collect::<HashMap<_, _>>();
    let mut seen = HashSet::new();
    ids.iter()
        .filter(|id| seen.insert(id.as_str()))
        .filter_map(|id| all.get(id.as_str()))
        .filter(|s| state.matches_page(page, s, ""))
        .map(|s| (*s).clone())
        .collect()
}

pub(super) fn recent_items(state: &State) -> Vec<SessionItem> {
    saved_items(state, state.store.borrow().session_recent())
}

fn scope_items(state: &State) -> Vec<SessionItem> {
    let query = state.session_search.text.trim().to_lowercase();
    let mut rows = match &state.browse_scope {
        BrowseScope::Favorites => saved_items(state, state.store.borrow().session_favorites()),
        BrowseScope::Recent => recent_items(state),
        BrowseScope::Frequent => saved_items(state, &state.store.borrow().frequent_sessions()),
        scope => state
            .groups
            .iter()
            .filter(|g| {
                (!query.is_empty() && state.manager.search_all_groups)
                    || !matches!(scope,BrowseScope::Group(name) if &g.name!=name)
            })
            .flat_map(|g| &g.sessions)
            .filter(|item| state.matches_filter(item, &query))
            .cloned()
            .collect(),
    };
    if matches!(
        state.browse_scope,
        BrowseScope::Favorites | BrowseScope::Recent | BrowseScope::Frequent
    ) && !query.is_empty()
    {
        rows.retain(|s| state.matches_filter(s, &query));
    }
    if let Some((column, dir)) = state.connection_table.sort() {
        rows.sort_by(|a, b| {
            dir.apply(match column {
                "name" => a.name.cmp(&b.name),
                "address" => a.address.cmp(&b.address),
                "note" => a.note.cmp(&b.note),
                "login" => a.login.cmp(&b.login),
                "display" => a.display_mode.cmp(b.display_mode),
                "latency" => state
                    .session_aux
                    .get(state.profile_tab(&a.id))
                    .and_then(|v| v.round_trip_ms)
                    .cmp(
                        &state
                            .session_aux
                            .get(state.profile_tab(&b.id))
                            .and_then(|v| v.round_trip_ms),
                    ),
                _ => std::cmp::Ordering::Equal,
            })
        });
    }
    rows
}

pub(super) fn focus_search(s: &mut State, tx: &mut Tx) {
    s.show_manager();
    s.manager.popup = None;
    tx.focus_in("manager-search", "input", true);
}

fn search(state: &State, kit: &Kit, width: f32) -> El {
    let mut field_kit = kit.clone();
    let mut field = rune_kit::FieldMetrics::kit(&field_kit);
    field.padding_x = if width < 104. { 6. } else { 10. };
    field_kit.metrics.field = Some(field);
    field_kit.c.text_faint = Color::srgb(0x93979c);
    let placeholder = if width < if is_en() { 190. } else { 162. } {
        t("搜索", "Search")
    } else {
        match state.protocol_page {
            ProtocolPage::Ssh => t("ssh root@** / 搜索", "ssh root@** / Search"),
            ProtocolPage::Telnet => t("telnet 192.168.** / 搜索", "telnet 192.168.** / Search"),
            ProtocolPage::Rdp => t("rdp 192.168.** / 搜索", "rdp 192.168.** / Search"),
            ProtocolPage::Vnc => t("vnc 192.168.** / 搜索", "vnc 192.168.** / Search"),
            ProtocolPage::Forward => t("搜索隧道或转发地址", "Find tunnel or address"),
        }
    };
    let border = if state.session_search.focused {
        accent()
    } else {
        boundary()
    };
    TextInput::new(&state.session_search)
        .plain()
        .placeholder(placeholder)
        .label(t("搜索连接", "Search connections"))
        .leading_icon(&glyphs::SEARCH)
        .leading_icon_size(15.)
        .height(TOOL)
        .width(Some(width))
        .text_style(kit.ty.ui)
        .clear_button()
        .on_change(|s: &mut State, _| s.clear_checks())
        .on_edit(|s: &mut State| &mut s.session_search)
        .on_key_preview(|s: &mut State, event, _| {
            if event.key == Key::Enter && s.address_draft().is_some() {
                s.new_from_search();
                true
            } else if event.key == Key::Escape && !s.session_search.text.is_empty() {
                s.session_search.replace_text("");
                s.clear_checks();
                true
            } else {
                false
            }
        })
        .build(&field_kit)
        .radius(6.)
        .border(HAIRLINE, border)
        .key("manager-search")
}

fn toolbar(state: &State, kit: &Kit, available: f32, collapsed: bool, rows: &[SessionItem]) -> El {
    if let Some(tools) = batch::toolbar(state, kit, available, rows) {
        return tools;
    }
    let mut bar = row()
        .key("manager-toolbar")
        .fill(Color::srgb(0x0b0c0e))
        .w_full()
        .h(TOOLBAR)
        .pl(11.2)
        .pr(18.)
        .pb(1.6)
        .gap(8.)
        .items_center();
    if collapsed {
        let expand = move |s: &mut State| {
            if available < 613.6 {
                s.manager.drawer = true;
            } else {
                s.manager.collapsed = false;
                s.manager.force_tree = true;
            }
        };
        let button = if available >= RUNE_MIN_WINDOW_SIZE.0 - 6.4 {
            Button::new(t("展开", "Expand"))
                .variant(ButtonVariant::Ghost)
                .icon(&icons::EXPAND)
                .on_press(expand)
                .build(kit)
                .px(0.)
                .gap(4.)
                .w(if is_en() { 64. } else { 40. })
        } else {
            icon_button(t("展开连接树", "Show connection tree"), &icons::EXPAND)
                .on_press(expand)
                .build(kit)
        };
        bar = bar.child(button.key("show-sidebar"));
    }
    let full = available >= 540.;
    let grouped = matches!(state.browse_scope, BrowseScope::Group(_));
    let show_title = available >= 485. && !collapsed;
    let title = state.browse_scope.label();
    let title_width = if !show_title {
        0.
    } else if grouped && available < 655. {
        56.
    } else {
        match state.browse_scope {
            BrowseScope::Favorites | BrowseScope::Frequent | BrowseScope::Recent if is_en() => 64.,
            BrowseScope::Recent | BrowseScope::Frequent => 53.6,
            BrowseScope::All | BrowseScope::Favorites => 29.6,
            _ => 104.,
        }
    };
    if show_title {
        bar = bar.child(
            text(title)
                .key("current-scope")
                .w(title_width)
                .truncate()
                .font(ui(12., 560.).lh(18.))
                .color(ink())
                .help(title),
        );
    }
    let used = if full {
        335.
    } else if available >= 485. {
        225.
    } else {
        174.
    };
    let segmented = grouped && available >= 620.;
    let scope_width = if segmented {
        112.
    } else if grouped {
        68.
    } else {
        0.
    };
    let expand_width = if !collapsed {
        0.
    } else if available < RUNE_MIN_WINDOW_SIZE.0 - 6.4 {
        32.
    } else if is_en() {
        72.
    } else {
        48.
    };
    let search_width =
        (available - used - title_width - scope_width - expand_width).clamp(78., 248.);
    bar = bar.child(search(state, kit, search_width));
    if grouped {
        let all = state.manager.search_all_groups;
        let select = |s: &mut State, value: bool, tx: &mut Tx| {
            s.manager.search_all_groups = value;
            s.clear_checks();
            tx.focus_in("manager-search", "input", true);
        };
        let control = if segmented {
            let active = usize::from(all);
            let mut scope_kit = kit.clone();
            scope_kit.metrics.segmented = Some(rune_kit::SegmentedMetrics {
                height: TOOL,
                padding_x: 6.,
                radius: 4.,
                inset: 1.,
                gap: 0.,
            });
            rune_kit::SegmentedControl::new(&[t("当前组", "Group"), t("全局", "All")], Some(active))
                .label(t("搜索范围", "Search scope"))
                .flat()
                .width(Some(104.))
                .segment_active_tint(active, selected(), ink())
                .on_pick(move |s: &mut State, i, tx| select(s, i == 1, tx))
                .build(&scope_kit)
                .size(104., TOOL)
        } else {
            Button::new(if all {
                t("全局", "All")
            } else {
                t("当前组", "Group")
            })
            .variant(ButtonVariant::Outline)
            .help(if all {
                t("仅搜索当前组", "Search this group only")
            } else {
                t("搜索全部分组", "Search all groups")
            })
            .on_press(move |s: &mut State, tx: &mut Tx| select(s, !all, tx))
            .build(kit)
            .size(60., TOOL)
        };
        bar = bar.child(control.key("group-search-scope"));
    }
    if available >= 860. + scope_width + if is_en() { 48. } else { 0. } {
        let shortcut = Button::new(t("管理连接分组", "Manage groups"))
            .variant(ButtonVariant::Ghost)
            .skin_with(|s| s.ink(accent()).hover(green().alpha(0.18)))
            .on_press(|s: &mut State| s.open_group_editor())
            .build(kit)
            .key("manage-groups");
        bar = bar.child(el().w(9.)).child(shortcut).child(trigger(
            state,
            kit,
            Popup::List,
            icon_tool(t("连接视图", "Connection view"), &icons::CONTACTS).build(kit),
        ));
    }
    bar = bar.child(el().grow(1.));
    if available >= 375. {
        bar = bar
            .child(
                icon_tool(t("刷新列表", "Refresh list"), &icons::REFRESH)
                    .on_press(State::refresh)
                    .build(kit)
                    .key("manager-refresh"),
            )
            .child(
                icon_tool(
                    if state.manager.hide_addresses {
                        t("显示地址", "Show addresses")
                    } else {
                        t("隐藏地址", "Hide addresses")
                    },
                    if state.manager.hide_addresses {
                        &glyphs::EYE_OFF
                    } else {
                        &glyphs::EYE
                    },
                )
                .on_press(State::toggle_addresses)
                .build(kit)
                .key("toggle-addresses"),
            );
    }
    bar = bar.child(
        icon_button(state.protocol_page.new_label(), &glyphs::PLUS)
            .variant(IconButtonVariant::Contrast)
            .skin_with(primary)
            .on_press(State::open_connection_editor)
            .build(kit)
            .radius(4.)
            .key("new-connection"),
    );
    let local = |s: &mut State| {
        s.set_scope(BrowseScope::All);
        s.session_search.replace_text("");
    };
    let cloud = |s: &mut State| s.manager.remote_storage = true;
    if full {
        bar = bar
            .child(
                tool(t("本地仓库", "Local"), &icons::LOCAL)
                    .skin_with(|b| {
                        b.fill(Color::srgb(0x2e2e2e))
                            .ring(Some((HAIRLINE, green())))
                            .ink(green())
                            .icon(green())
                    })
                    .on_press(local)
                    .build(kit)
                    .w(92.)
                    .offset(1.6, 0.)
                    .key("local-repository"),
            )
            .child(
                Button::new(t("云端仓库", "Cloud"))
                    .variant(ButtonVariant::Ghost)
                    .icon(&icons::CLOUD)
                    .on_press(cloud)
                    .build(kit)
                    .w(81.)
                    .offset(4., 0.)
                    .key("cloud-repository"),
            );
    } else if available >= 485. {
        // A manually widened tree can leave 494 points for the toolbar at
        // the native minimum. Keep both targets and their accessible names.
        bar = bar
            .child(
                icon_tool(t("本地仓库", "Local"), &icons::LOCAL)
                    .skin_with(|s| s.icon(green()).ring(Some((HAIRLINE, green()))))
                    .on_press(local)
                    .build(kit)
                    .key("local-repository"),
            )
            .child(
                icon_tool(t("云端仓库", "Cloud"), &icons::CLOUD)
                    .on_press(cloud)
                    .build(kit)
                    .key("cloud-repository"),
            );
    }
    bar
}

fn sidebar_divider(left: f32, max: f32) -> El {
    el().key("sidebar-width")
        .pin(Some(left - 2.4), Some(0.), None, Some(0.))
        .w(4.8)
        .cursor(rune::Cursor::ResizeEw)
        .hover(accent().alpha(0.85))
        .help(t(
            "拖动调整宽度，双击恢复默认",
            "Drag to resize, double-click to reset",
        ))
        .on_double_press(|s: &mut State| {
            s.manager.sidebar_width = None;
            s.manager.resize_origin = None;
            s.persist_view();
        })
        .on_drag(move |s: &mut State, d, tx| {
            if d.phase == Phase::Down {
                s.manager.resize_origin = Some((left, s.manager.sidebar_width));
            }
            let Some((start, previous)) = s.manager.resize_origin else {
                return;
            };
            if d.cancelled() {
                s.manager.sidebar_width = previous;
                s.manager.resize_origin = None;
            } else if d.phase != Phase::Down {
                s.manager.sidebar_width = Some((start + d.dx).clamp(MIN_TREE, max));
                if d.phase == Phase::Up {
                    s.manager.resize_origin = None;
                    if previous != s.manager.sidebar_width {
                        s.persist_view();
                    }
                }
            }
            tx.instant();
        })
}

fn close_drawer(s: &mut State) {
    s.manager.drawer = false;
}

/// A scroll viewport owns bare pointer hits, so an outer panel handler
/// cannot clear a selection. Expose just the unused rows and leave the
/// horizontal scrollbar and the last data row entirely to the table.
fn table_background(state: &State, count: usize, header: f32, height: f32) -> Option<El> {
    let top = header + count as f32 * ROW;
    (count > 0 && state.has_row_selection() && top + 12. < height).then(|| {
        el().key("unselect-table-background")
            .pin(Some(1.), Some(top), Some(1.), Some(12.))
            .on_background_press(State::clear_checks)
            .on_wheel(|_: &mut State, event, tx| {
                if event.cancelled || event.dx == 0. {
                    return false;
                }
                tx.scroll_by_f64("viewport", Some(-f64::from(event.dx)), None);
                true
            })
            .a11y_hidden()
    })
}

const MIN_TREE: f32 = 140.;
const MAX_TREE: f32 = 540.;

pub(super) fn workspace(state: &State, kit: &Kit, (width, height): (f32, f32)) -> El {
    // A fractionally scaled native minimum can round down by part of a point.
    // Only collapse on genuinely smaller embedded or transient surfaces.
    let auto_compact = width < RUNE_MIN_WINDOW_SIZE.0 - 1.;
    let show_tree =
        !state.manager.collapsed && (!auto_compact || state.manager.force_tree && width >= 620.);
    // A narrow window constrains the effective split, never the saved width.
    // The native workbench uses 1/5 of the window at 700 and 1536 points.
    let max = (width - 500.).clamp(MIN_TREE, MAX_TREE);
    let initial = (width * 0.2).ceil().clamp(MIN_TREE, MAX_TREE);
    let left = if show_tree {
        state
            .manager
            .sidebar_width
            .unwrap_or(initial)
            .clamp(MIN_TREE, max)
    } else {
        0.
    };
    let drawer = (!show_tree && state.manager.drawer).then(|| {
        let w = (width - 32.).clamp(248., SIDEBAR);
        row()
            .key("drawer")
            .role("dialog")
            .label(t("连接分组", "Connection groups"))
            .modal(true, close_drawer)
            .pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .fill(Color::BLACK.alpha(0.52))
            .child(tree::sidebar(state, kit, w).fill(Color::BLACK))
            .child(el().h_full().grow(1.).on_press(close_drawer))
    });
    let rows = Rc::new(scope_items(state));
    let content = col()
        .key("manager-content")
        .h_full()
        .grow(1.)
        .min_w(0.)
        .px(3.2)
        .child(toolbar(state, kit, width - left - 6.4, !show_tree, &rows))
        .child(if state.protocol_page == ProtocolPage::Forward {
            tunnels::table(state, kit, height - TITLEBAR - PROTOCOL - TOOLBAR)
        } else {
            table::connections(
                state,
                kit,
                rows,
                width - left - 6.4,
                height - TITLEBAR - PROTOCOL - TOOLBAR,
            )
        });
    col()
        .key("manager")
        .w_full()
        .h_full()
        .min_h(0.)
        .child(chrome::protocols(state, kit, width))
        .child(
            row()
                .key("manager-body")
                .w_full()
                .grow(1.)
                .min_h(0.)
                .children(show_tree.then(|| tree::sidebar(state, kit, left)))
                .child(content)
                .children(show_tree.then(|| sidebar_divider(left, max)))
                .children(drawer),
        )
}

pub(super) fn terminal_sidebar(state: &State, kit: &Kit, width: f32) -> El {
    tree::sidebar(state, kit, width)
}
