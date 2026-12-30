use super::groups::{Target, TreeDrag};
use super::selection::{Highlight, Origin};
use super::*;
use rune::ScrollSpec;
use rune_kit::ScrollBar;

const INDENT: f32 = 24.;
const BRANCH: f32 = 15.2;
const INSET: f32 = 32.;

fn header(state: &State, kit: &Kit, width: f32) -> El {
    let page = state.sidebar_protocol();
    let small = width < 248.;
    let tight = width < 196.;
    let hide = |s: &mut State, tx: &mut Tx| {
        if s.workspace == Workspace::Terminal {
            s.layout.hide_connections();
            tx.focus("terminal-surface", false);
            return;
        }
        s.manager.drawer = false;
        s.manager.collapsed = true;
        s.manager.force_tree = false;
    };
    let collapse = if (is_en() && small) || (small && !tight) {
        icon_button(t("收起", "Collapse"), &icons::COLLAPSE)
            .on_press(hide)
            .build(kit)
    } else {
        Button::new(t("收起", "Collapse"))
            .icon(&icons::COLLAPSE)
            .variant(ButtonVariant::Ghost)
            .on_press(hide)
            .build(kit)
            .gap(4.)
            .px(0.)
    };
    let collapse = collapse.key("collapse-tree");
    let create = tool(page.label(), &glyphs::PLUS)
        .on_press(State::open_connection_editor)
        .build(kit)
        .w(if is_en() && page == ProtocolPage::Forward {
            76.
        } else if page == ProtocolPage::Telnet {
            68.
        } else {
            55.
        })
        .px(3.)
        .gap(3.)
        .key("tree-new");
    let group = if !tight && (width < 275. || (is_en() && width < 302.)) {
        icon_tool(t("新建分组", "New group"), &glyphs::FOLDER)
            .on_press(State::open_group_editor)
            .build(kit)
    } else {
        tool(t("分 组", "Group"), &glyphs::PLUS)
            .on_press(State::open_group_editor)
            .build(kit)
            .gap(3.)
            .w(if is_en() {
                64.
            } else if tight {
                54.
            } else {
                60.
            })
            .px(4.)
    };
    let controls = row()
        .w_full()
        .h(TOOLBAR)
        .px(if small { 8. } else { 12. })
        .items_center()
        .gap(if tight {
            2.
        } else if small {
            4.
        } else {
            8.
        })
        .child(collapse)
        .child(el().grow(1.))
        .child(
            icon_tool(t("刷新列表", "Refresh list"), &icons::REFRESH)
                .on_press(State::refresh)
                .build(kit)
                .key("tree-refresh"),
        )
        .child(group.key("tree-new-group"))
        // The same new-session action is always on the main toolbar. At
        // 140 pt leave space for the unique group controls and their labels.
        .children((!tight).then_some(create));
    col()
        .key("tree-toolbar")
        .fill(Color::srgb(0x0b0c0e))
        .w_full()
        .h(TOOLBAR)
        .child(controls)
        .child(
            el().pin(Some(8.), None, Some(8.), Some(0.))
                .h(1.6)
                .offset(0., 1.6)
                .fill(boundary()),
        )
}

fn branch(x: f32, last: bool) -> El {
    let midpoint = TREE_ROW * 0.5;
    el().absolute(x, 0.)
        .w(10.)
        .h(if last { midpoint + HAIRLINE } else { TREE_ROW })
        .a11y_hidden()
        .child(el().w(HAIRLINE).h_full().fill(boundary()))
        .child(
            el().absolute(0., midpoint)
                .w(10.)
                .h(HAIRLINE)
                .fill(boundary()),
        )
}

fn drop_target(state: &State, element: El, group: &str) -> El {
    let target = group.to_owned();
    let hover = target.clone();
    let active = state.drag_over_group.as_deref() == Some(group);
    let e = element
        .accepts_payload(|_: &State, p| p.is::<TreeDrag>())
        .on_payload_hover(move |s: &mut State, event, _| match event.phase() {
            PayloadHoverPhase::Enter | PayloadHoverPhase::Over => {
                s.drag_over_group = Some(hover.clone())
            }
            PayloadHoverPhase::Leave => {
                if s.drag_over_group.as_ref() == Some(&hover) {
                    s.drag_over_group = None;
                }
            }
        })
        .on_payload_drop_as(move |s: &mut State, payload: &TreeDrag, _, tx| {
            s.drag_over_group = None;
            match payload {
                TreeDrag::Session(drag) => {
                    s.move_session_to_group(drag.clone(), target.clone());
                    if s.workspace == Workspace::Manager {
                        if let Some(id) = s.connection_table.cursor() {
                            tx.scroll_into_view_in("connection-table", id.to_owned());
                        }
                    }
                }
                TreeDrag::Folder(source) => s.drop_folder(source, &target),
            }
        });
    if active {
        // A transient drop destination must not look like a second selection.
        e.fill(Color::srgb(0x163653))
            .border(1., Color::srgb(0x6aace9))
            .radius(5.)
            .child(el().grow(1.))
            .child(
                text(if group == "default" {
                    t("移出分组", "Ungroup")
                } else {
                    t("移入", "Move")
                })
                .font(ui(11., 450.))
                .color(Color::srgb(0xb6dcff))
                .pr(4.),
            )
    } else {
        e
    }
}

fn leaf(
    state: &State,
    item: &SessionItem,
    kit: &Kit,
    highlight: &Highlight<'_>,
    branch_scope: &BrowseScope,
    last: bool,
    root_continues: bool,
) -> El {
    let nested = branch_scope != &BrowseScope::All;
    let id = item.id.clone();
    let open = id.clone();
    let context = id.clone();
    let chosen = &highlight.branch == branch_scope && highlight.item == Some(id.as_str());
    let source = branch_scope.clone();
    let mut link = SidebarRow::new(&item.name)
        .height(TOOL)
        .title_style(kit.ty.ui_medium)
        .selected(chosen)
        .on_select(move |s: &mut State, tx| {
            if s.workspace == Workspace::Terminal {
                if s.profile_is_open(&id) {
                    s.select(s.profile_tab(&id).to_owned());
                    s.manager.terminal_origin = Some(Origin {
                        id: id.clone(),
                        branch: source.clone(),
                    });
                    tx.focus("terminal-surface", false);
                }
            } else {
                s.manager.drawer = false;
                let visible_key = |state: &State| {
                    if state.protocol_page == ProtocolPage::Forward {
                        state.visible_tunnel_for(&id)
                    } else {
                        scope_items(state)
                            .into_iter()
                            .find(|entry| entry.id == id)
                            .map(|row| row.id)
                    }
                };
                let mut row = visible_key(s);
                if row.is_none() {
                    s.set_scope(source.clone());
                    row = visible_key(s);
                    if row.is_none() && !s.session_search.text.is_empty() {
                        s.session_search.replace_text("");
                        row = visible_key(s);
                    }
                }
                let Some(row_id) = row else {
                    s.clear_checks();
                    return;
                };
                s.manager.checked.clear();
                s.manager.tree_origin = Some(Origin {
                    id: id.clone(),
                    branch: source.clone(),
                });
                s.connection_table.reveal(row_id, tx);
            }
        })
        .on_double_click(move |s: &mut State, tx| {
            // The platform can pair two presses across Escape. A press
            // that re-selects a cleared row must not also open a connection.
            if chosen || s.workspace == Workspace::Terminal {
                s.open_focused(&open, tx);
            }
        })
        .build(kit)
        .key(format!("tree-item-{}", item.id))
        .hover(Color::WHITE.alpha(0.13))
        .on_secondary_press(move |s: &mut State, p, _| {
            s.group_menu(Target::Connection(context.clone()), p.x, p.y)
        })
        .pl(8.)
        .pr(6.)
        .radius(6.);
    if !state.manager.hide_addresses {
        link = link.help(item.detail.clone());
    }
    if chosen {
        link = link
            .fill(selected())
            .border(HAIRLINE, green())
            .current(rune::Current::Location);
    }
    if !item.id.starts_with("system:") {
        let payload = item.id.clone();
        link = link
            .drag_preview_label(item.name.clone())
            .long_press_delay(Duration::from_millis(380))
            .drag_threshold(5.)
            .on_drag_payload(move |_: &State| {
                Some(DragPayload::new(TreeDrag::Session(SessionDrag {
                    id: payload.clone(),
                })))
            })
            .on_payload_drag_end(|s: &mut State, _, _| s.drag_over_group = None);
    }
    let offset = if nested { INDENT } else { 0. };
    let mut r = row()
        .w_full()
        .h(TREE_ROW)
        .items_center()
        .key(format!("leaf-{}", item.id))
        .child(branch(BRANCH + offset, last))
        .child(el().w(INSET + offset))
        .child(el().grow(1.).min_w(0.).child(link));
    if nested && root_continues {
        r = r.child(
            el().absolute(BRANCH, 0.)
                .w(HAIRLINE)
                .h_full()
                .fill(boundary())
                .a11y_hidden(),
        );
    }
    r
}

impl State {
    fn toggle_group(&mut self, scope: &BrowseScope) {
        let folds = self.tree_folds_mut();
        if !folds.remove(scope) {
            folds.insert(scope.clone());
        }
    }
}

fn disclosure(
    state: &State,
    kit: &Kit,
    highlight: &Highlight<'_>,
    scope: BrowseScope,
    title: &str,
    items: &[SessionItem],
    has_children: bool,
    last: bool,
    available: f32,
) -> El {
    let compact = available < 168.;
    let active = highlight.folder(&scope);
    let can_expand = !items.is_empty() || has_children;
    let open = !state.tree_folds().contains(&scope) && can_expand;
    let group = match &scope {
        BrowseScope::Group(name) if !crate::config::is_reserved_session_group(name) => {
            Some(name.clone())
        }
        _ => None,
    };
    let kind = match &scope {
        BrowseScope::Recent => "recent".into(),
        BrowseScope::Favorites => "favorites".into(),
        BrowseScope::Frequent => "frequent".into(),
        BrowseScope::Group(name) => format!("group-{name}"),
        BrowseScope::All => "all".into(),
    };
    let folder_color = group
        .as_ref()
        .and_then(|name| groups::display(state, name).color)
        .map(Color::srgb)
        .unwrap_or_else(ink);
    let toggle = scope.clone();
    let select = scope.clone();
    let label = format!("{title}({})", items.len());
    let mut folder = row()
        .key(format!("tree-folder-{kind}"))
        .grow(1.)
        .min_w(0.)
        .h(TOOL)
        .radius(6.)
        .gap(if compact { 4. } else { 6.4 })
        .px(if compact { 4. } else { 7. })
        .items_center()
        .role("button")
        .label(label.clone())
        .focusable(true)
        .focus_ring(1., -1., accent())
        .hover(Color::WHITE.alpha(0.13))
        .on_press(move |s: &mut State| {
            // There is no filtered table in the terminal dock. Both the
            // label and disclosure arrow fold the group in place.
            if s.workspace == Workspace::Terminal {
                if can_expand {
                    s.toggle_group(&select);
                }
                return;
            }
            // A group header is a navigation target. The first press selects
            // its table scope and opens it. Pressing the already selected
            // header again folds it. Read the live state here instead of the
            // render-time `current_branch` snapshot so a pointer press cannot
            // leave a stale open/selected combination behind.
            let same_tree_branch = s
                .manager
                .tree_origin
                .as_ref()
                .is_none_or(|origin| origin.branch == select);
            if can_expand && s.browse_scope == select && same_tree_branch {
                s.clear_checks();
                s.toggle_group(&select);
                return;
            }
            s.set_scope(select.clone());
            s.manager.collapsed_groups.remove(&select);
        })
        .child(icon(&glyphs::FOLDER, 13.).color(folder_color).a11y_hidden())
        .child(
            row()
                .items_center()
                .shrink()
                .min_w(0.)
                .child(
                    text(title)
                        .help_when_truncated(label)
                        .font(kit.ty.ui_medium)
                        .color(ink())
                        .truncate()
                        .shrink()
                        .min_w(0.),
                )
                .child(
                    text(format!("({})", items.len()))
                        .key(format!("tree-count-{kind}"))
                        .font(kit.ty.ui_medium)
                        .color(ink())
                        .single_line(),
                ),
        );
    if can_expand {
        folder = folder.expanded(open);
    }
    if active {
        folder = folder
            .fill(selected())
            .border(HAIRLINE, green())
            .current(rune::Current::Location);
    }
    if let Some(name) = group.as_ref() {
        let context = name.clone();
        let source = name.clone();
        folder = drop_target(state, folder, name)
            .on_secondary_press(move |s: &mut State, p, _| {
                s.group_menu(Target::Group(context.clone()), p.x, p.y)
            })
            .drag_preview_label(format!("{} · {name}", t("分组", "Group")))
            .drag_threshold(6.)
            .on_drag_payload(move |_: &State| {
                Some(DragPayload::new(TreeDrag::Folder(source.clone())))
            })
            .on_payload_drag_end(|s: &mut State, _, _| s.drag_over_group = None);
    }
    let mut head = row()
        .w_full()
        .h(TREE_ROW)
        .items_center()
        .child(branch(BRANCH, last));
    if can_expand {
        let glyph = if open {
            &glyphs::TRIANGLE_DOWN
        } else {
            &glyphs::TRIANGLE_RIGHT
        };
        let arrow = icon_button(
            format!(
                "{} {title}",
                if open {
                    t("收起", "Collapse")
                } else {
                    t("展开", "Expand")
                }
            ),
            glyph,
        )
        .side(20.)
        .skin_with(|s| s.fill(Color::BLACK))
        .on_press(move |s: &mut State| {
            if s.workspace == Workspace::Manager {
                // The arrow changes visibility, so it also establishes the
                // folder as the only navigation selection. This prevents a
                // stale table range or batch selection from remaining lit
                // alongside the collapsed folder.
                s.clear_checks();
            }
            s.toggle_group(&toggle)
        })
        .build(kit)
        .expanded(open)
        .key(format!("toggle-{kind}"));
        head = head
            .child(el().w(5.6))
            .child(arrow)
            .child(el().w(INSET - 25.6));
    } else {
        head = head.child(el().w(INSET));
    }
    let mut section = col()
        .key(format!("branch-{kind}"))
        .w_full()
        .child(head.child(folder));
    if open {
        section = section.children(items.iter().enumerate().map(|(i, item)| {
            leaf(
                state,
                item,
                kit,
                highlight,
                &scope,
                i + 1 == items.len() && !has_children,
                !last,
            )
        }));
    }
    section
}

/// Walk a flat stack so custom group depth cannot exhaust the layout stack.
/// Only the indentation is capped: descendants remain reachable on small screens.
fn named_branches(
    state: &State,
    kit: &Kit,
    highlight: &Highlight<'_>,
    map: &HashMap<String, Vec<&GroupItem>>,
    width: f32,
    tail: bool,
) -> Vec<El> {
    let mut stack = Vec::new();
    if let Some(roots) = map.get("") {
        for (i, g) in roots.iter().enumerate().rev() {
            stack.push((*g, 0usize, i + 1 == roots.len() && !tail));
        }
    }
    let max_depth = ((width - 164.).max(0.) / INDENT).floor() as usize;
    let page = state.sidebar_protocol();
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    while let Some((group, depth, last)) = stack.pop() {
        if !seen.insert(&group.name) {
            continue;
        }
        let scope = BrowseScope::Group(group.name.clone());
        let open = !state.tree_folds().contains(&scope);
        let children = map.get(&group.name);
        let sessions = group
            .sessions
            .iter()
            .filter(|s| state.matches_page(page, s, ""))
            .cloned()
            .collect::<Vec<_>>();
        let name = if group.name == "system" {
            t("本地终端", "Local terminal")
        } else {
            group.name.as_str()
        };
        let indent = depth.min(max_depth) as f32 * INDENT;
        let section = disclosure(
            state,
            kit,
            highlight,
            scope,
            name,
            &sessions,
            children.is_some(),
            last,
            width - indent,
        );
        if depth == 0 {
            rows.push(section);
        } else {
            let line = el()
                .absolute(BRANCH, 0.)
                .w(HAIRLINE)
                .h_full()
                .fill(boundary())
                .a11y_hidden();
            rows.push(
                row()
                    .w_full()
                    .pl(indent)
                    .children((!last && indent > 0.).then_some(line))
                    .child(el().grow(1.).min_w(0.).child(section)),
            );
        }
        if open {
            if let Some(children) = children {
                for (i, g) in children.iter().enumerate().rev() {
                    stack.push((*g, depth + 1, last && i + 1 == children.len()));
                }
            }
        }
    }
    rows
}

pub(super) fn sidebar(state: &State, kit: &Kit, width: f32) -> El {
    let page = state.sidebar_protocol();
    let mut tree_kit = kit.clone();
    tree_kit.c.text_muted = ink();
    let shortcuts = [
        (
            BrowseScope::Favorites,
            t("收藏", "Favorites"),
            saved_on_page(state, page, state.store.borrow().session_favorites()),
        ),
        (
            BrowseScope::Recent,
            t("最近", "Recent"),
            saved_on_page(state, page, state.store.borrow().session_recent()),
        ),
        (
            BrowseScope::Frequent,
            t("常用", "Frequent"),
            saved_on_page(state, page, &state.store.borrow().frequent_sessions()),
        ),
    ];
    let highlight = Highlight::resolve(state, &shortcuts);
    let root = Button::new(t("全部", "All"))
        .variant(ButtonVariant::Ghost)
        .on_press(|s: &mut State| {
            if s.workspace == Workspace::Terminal {
                s.manager.terminal_folds.clear();
                return;
            }
            s.set_scope(BrowseScope::All);
        })
        .build(kit)
        .key("tree-all")
        .px(0.)
        .w(36.);
    let root = if highlight.folder(&BrowseScope::All) {
        root.fill(selected())
            .border(HAIRLINE, green())
            .current(rune::Current::Location)
    } else {
        root
    };
    let root = root.help(if state.workspace == Workspace::Terminal {
        t(
            "展开所有分组，拖到这里可移出分组",
            "Expand all groups. Drop here to ungroup.",
        )
    } else {
        t(
            "显示全部连接，拖到这里可移出分组",
            "Show all connections. Drop here to ungroup.",
        )
    });
    let title = row()
        .w_full()
        .h(40.4)
        .pl(6.)
        .pt(5.)
        .items_center()
        .child(root)
        .child(el().grow(1.))
        .child(trigger(
            state,
            kit,
            Popup::Tree,
            compact_icon(t("分组设置", "Group settings"), &icons::PREFERENCES, 11.)
                .side(21.)
                .skin_with(|s| s.icon(quiet()))
                .build(kit),
        ));
    let title = drop_target(state, title, "default");
    let mut list = col()
        .key("connection-tree")
        .w_full()
        .pr(8.8)
        .pb(6.)
        .child(title);
    let mut map = HashMap::<String, Vec<&GroupItem>>::new();
    let mut ungrouped = Vec::new();
    for g in &state.groups {
        match g.name.as_str() {
            "default" => {
                ungrouped = g
                    .sessions
                    .iter()
                    .filter(|s| state.matches_page(page, s, ""))
                    .collect()
            }
            "system" if state.workspace == Workspace::Manager || g.sessions.is_empty() => {}
            _ => map
                .entry(groups::display(state, &g.name).parent)
                .or_default()
                .push(g),
        }
    }
    for (scope, label, entries) in shortcuts {
        let last = scope == BrowseScope::Frequent && map.is_empty() && ungrouped.is_empty();
        list = list.child(disclosure(
            state, &tree_kit, &highlight, scope, label, &entries, false, last, width,
        ));
    }
    list = list.children(named_branches(
        state,
        &tree_kit,
        &highlight,
        &map,
        width,
        !ungrouped.is_empty(),
    ));
    list = list.children(ungrouped.iter().enumerate().map(|(i, item)| {
        leaf(
            state,
            item,
            &tree_kit,
            &highlight,
            &BrowseScope::All,
            i + 1 == ungrouped.len(),
            false,
        )
    }));
    let scroll = col()
        .key("tree-scroll")
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(list)
        .scroll_bar_styled(scroll_style(kit));
    let sidebar = Sidebar::new()
        .inset(0.)
        .header_padding(0., 0.)
        .header(header(state, kit, width))
        .body(scroll)
        .build(kit);
    col()
        .key("manager-sidebar")
        .w(width)
        .h_full()
        .min_h(0.)
        .child(sidebar)
        .child(right_rule().fill(boundary()))
}
