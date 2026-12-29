use super::groups::{Target, TreeDrag};
use super::*;
use rune::ScrollSpec;
use rune_kit::ScrollBar;

const INDENT: f32 = 24.;
const BRANCH: f32 = 15.2;
const INSET: f32 = 32.;

fn header(state: &State, kit: &Kit, width: f32) -> El {
    let collapse = Button::new("收起")
        .icon(&icons::COLLAPSE)
        .variant(ButtonVariant::Ghost)
        .on_press(|s: &mut State| {
            s.manager.drawer = false;
            s.manager.collapsed = true;
            s.manager.force_tree = false;
        })
        .build(kit)
        .gap(4.)
        .px(0.)
        .key("collapse-tree");
    let create = tool(state.protocol_page.label(), &glyphs::PLUS)
        .on_press(State::open_connection_editor)
        .build(kit)
        .w(if state.protocol_page == ProtocolPage::Telnet {
            68.
        } else {
            55.
        })
        .px(3.)
        .gap(3.)
        .key("tree-new");
    let group = if width < 275. {
        icon_tool("新建分组", &glyphs::FOLDER)
            .on_press(State::open_group_editor)
            .build(kit)
    } else {
        tool("分 组", &glyphs::PLUS)
            .on_press(State::open_group_editor)
            .build(kit)
            .gap(3.)
            .w(60.)
            .px(4.)
    };
    let controls = row()
        .w_full()
        .h(TOOLBAR)
        .px(12.)
        .items_center()
        .gap(8.)
        .child(collapse)
        .child(el().grow(1.))
        .child(
            icon_tool("刷新列表", &icons::REFRESH)
                .on_press(State::refresh)
                .build(kit)
                .key("tree-refresh"),
        )
        .child(group.key("tree-new-group"))
        .child(create);
    col()
        .key("tree-toolbar")
        .w_full()
        .h(TOOLBAR)
        .child(controls)
        .child(
            el().pin(Some(8.), None, Some(8.), Some(0.))
                .h(1.6)
                .offset(0., 1.6)
                .fill(Color::srgb(0x303030)),
        )
}

fn branch(x: f32, last: bool) -> El {
    let midpoint = TREE_ROW * 0.5;
    el().absolute(x, 0.)
        .w(10.)
        .h(if last { midpoint + HAIRLINE } else { TREE_ROW })
        .a11y_hidden()
        .child(el().w(HAIRLINE).h_full().fill(Color::srgb(0x404040)))
        .child(
            el().absolute(0., midpoint)
                .w(10.)
                .h(HAIRLINE)
                .fill(Color::srgb(0x404040)),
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
        .on_payload_drop_as(move |s: &mut State, payload: &TreeDrag, _, _| {
            s.drag_over_group = None;
            match payload {
                TreeDrag::Session(drag) => s.move_session_to_group(drag.clone(), target.clone()),
                TreeDrag::Folder(source) => s.drop_folder(source, &target),
            }
        });
    if active {
        e.fill(selected()).border(1., accent())
    } else {
        e
    }
}

fn leaf(
    state: &State,
    item: &SessionItem,
    kit: &Kit,
    nested: bool,
    last: bool,
    root_continues: bool,
) -> El {
    let id = item.id.clone();
    let open = id.clone();
    let context = id.clone();
    let chosen = if state.workspace == Workspace::Terminal {
        state.selected.as_ref() == Some(&id)
    } else {
        state.connection_table.is_selected(&id)
    };
    let mut link = SidebarRow::new(&item.name)
        .height(TOOL)
        .title_style(kit.ty.ui_medium)
        .selected(chosen)
        .on_select(move |s: &mut State, tx| {
            if s.workspace == Workspace::Terminal {
                if s.open_tabs.contains(&id) {
                    s.select(id.clone());
                }
            } else {
                let row_id = if s.protocol_page == ProtocolPage::Forward {
                    format!("{id}:forward:0")
                } else {
                    id.clone()
                };
                s.connection_table.reveal(row_id, tx);
            }
        })
        .on_double_click(move |s: &mut State, _| s.open_saved(&open))
        .build(kit)
        .key(format!("tree-item-{}", item.id))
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
        link = link.fill(selected());
    }
    if !item.id.starts_with("system:") {
        let payload = item.id.clone();
        link = link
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
                .fill(Color::srgb(0x404040))
                .a11y_hidden(),
        );
    }
    r
}

fn disclosure(
    state: &State,
    kit: &Kit,
    scope: BrowseScope,
    title: &str,
    items: &[SessionItem],
    children: Vec<El>,
    last: bool,
) -> El {
    let active = scope == state.browse_scope;
    let can_expand = !items.is_empty() || !children.is_empty();
    let open = !state.manager.collapsed_groups.contains(&scope) && can_expand;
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
        _ => format!("group-{title}"),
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
        .gap(6.4)
        .px(7.)
        .items_center()
        .role("button")
        .label(label.clone())
        .focusable(true)
        .focus_ring(1., -1., accent())
        .hover(Color::WHITE.alpha(0.09))
        .on_press(move |s: &mut State| {
            s.set_scope(select.clone());
            s.manager.collapsed_groups.remove(&select);
        })
        .child(icon(&glyphs::FOLDER, 13.).color(folder_color).a11y_hidden())
        .child(
            text(label)
                .font(kit.ty.ui_medium)
                .color(ink())
                .truncate()
                .shrink()
                .min_w(0.),
        );
    if active {
        folder = folder.fill(selected());
    }
    if let Some(name) = group.as_ref() {
        let context = name.clone();
        let source = name.clone();
        folder = drop_target(state, folder, name)
            .on_secondary_press(move |s: &mut State, p, _| {
                s.group_menu(Target::Group(context.clone()), p.x, p.y)
            })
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
            format!("{} {title}", if open { "收起" } else { "展开" }),
            glyph,
        )
        .side(20.)
        .skin_with(|s| s.fill(Color::BLACK))
        .on_press(move |s: &mut State| {
            if !s.manager.collapsed_groups.insert(toggle.clone()) {
                s.manager.collapsed_groups.remove(&toggle);
            }
        })
        .build(kit)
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
        for child in children {
            section = section.child(
                row()
                    .w_full()
                    .pl(INDENT)
                    .child(el().grow(1.).min_w(0.).child(child)),
            );
        }
        section = section.children(
            items
                .iter()
                .enumerate()
                .map(|(i, item)| leaf(state, item, kit, true, i + 1 == items.len(), !last)),
        );
    }
    section
}

fn named_branch(
    state: &State,
    kit: &Kit,
    g: &GroupItem,
    map: &HashMap<String, Vec<&GroupItem>>,
    depth: usize,
    last: bool,
) -> El {
    let scope = BrowseScope::Group(g.name.clone());
    let entries = g
        .sessions
        .iter()
        .filter(|s| state.matches_filter(s, ""))
        .cloned()
        .collect::<Vec<_>>();
    let mut nested = vec![];
    // The store never accepts cycles. Bound descendants even for a hand-edited file.
    if depth < 12 {
        if let Some(kids) = map.get(&g.name) {
            for (i, child) in kids.iter().enumerate() {
                nested.push(named_branch(
                    state,
                    kit,
                    child,
                    map,
                    depth + 1,
                    i + 1 == kids.len() && entries.is_empty(),
                ));
            }
        }
    }
    let name = if g.name == "system" {
        "本地终端"
    } else {
        g.name.as_str()
    };
    disclosure(state, kit, scope, name, &entries, nested, last)
}

pub(super) fn sidebar(state: &State, kit: &Kit, width: f32) -> El {
    let mut tree_kit = kit.clone();
    tree_kit.c.text_muted = ink();
    let root = Button::new("全部")
        .variant(ButtonVariant::Ghost)
        .on_press(|s: &mut State| s.set_scope(BrowseScope::All))
        .build(kit)
        .key("tree-all")
        .px(0.)
        .w(36.);
    let root = drop_target(state, root, "default").help("显示全部连接，拖到这里可移出分组");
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
            compact_icon("分组设置", &icons::PREFERENCES, 11.)
                .side(21.)
                .skin_with(|s| s.icon(quiet()))
                .build(kit),
        ));
    let mut list = col()
        .key("connection-tree")
        .w_full()
        .pr(8.8)
        .pb(6.)
        .child(title);
    let shortcuts = [
        (
            BrowseScope::Favorites,
            "收藏",
            saved_items(state, state.store.borrow().session_favorites()),
        ),
        (BrowseScope::Recent, "最近", recent_items(state)),
        (
            BrowseScope::Frequent,
            "常用",
            saved_items(state, &state.store.borrow().frequent_sessions()),
        ),
    ];
    let mut map = HashMap::<String, Vec<&GroupItem>>::new();
    let mut ungrouped = Vec::new();
    for g in &state.groups {
        match g.name.as_str() {
            "default" => {
                ungrouped = g
                    .sessions
                    .iter()
                    .filter(|s| state.matches_filter(s, ""))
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
            state,
            &tree_kit,
            scope,
            label,
            &entries,
            vec![],
            last,
        ));
    }
    if let Some(roots) = map.get("") {
        list = list.children(roots.iter().enumerate().map(|(i, g)| {
            named_branch(
                state,
                &tree_kit,
                g,
                &map,
                0,
                i + 1 == roots.len() && ungrouped.is_empty(),
            )
        }));
    }
    list = list.children(ungrouped.iter().enumerate().map(|(i, item)| {
        leaf(
            state,
            item,
            &tree_kit,
            false,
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
        .child(right_rule().fill(Color::srgb(0x2d2d2d)))
}
