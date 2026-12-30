//! Named groups, including optional colour and nesting, share the existing
//! ConfigStore. A presentation change never changes the session identifier.
use super::*;
use crate::config::GroupDisplay;
use rune_kit::{Dialog, IconButton, Menu, MenuItem, Select, SelectAppearance, SelectOption};

#[derive(Default)]
pub(super) struct GroupUi {
    menu: Option<(Target, f32, f32)>,
    remove: Option<Target>,
    edit: Option<Draft>,
    error: Option<String>,
}

#[derive(Clone)]
pub(super) enum Target {
    Group(String),
    Connection(String),
}

#[derive(Default)]
struct Draft {
    rename: Option<String>,
    name: TextEdit,
    parent: String,
    color: Option<u32>,
    palette_open: bool,
    parent_open: bool,
}

#[derive(Clone)]
pub(super) enum TreeDrag {
    Session(SessionDrag),
    Folder(String),
}

const SWATCHES: [u32; 8] = [
    0x37a563, 0x26b8ad, 0x5196de, 0x9d80eb, 0xec85ba, 0xe26358, 0xe68c41, 0xeac557,
];

fn descendant(store: &ConfigStore, mut name: String, ancestor: &str) -> bool {
    let mut seen = HashSet::new();
    while !name.is_empty() && seen.insert(name.clone()) {
        if name == ancestor {
            return true;
        }
        let Some(next) = store.cache.group_display.get(&name) else {
            return false;
        };
        name = next.parent.clone();
    }
    false
}

pub(super) fn display(state: &State, name: &str) -> GroupDisplay {
    let store = state.store.borrow();
    let mut display = store
        .cache
        .group_display
        .get(name)
        .cloned()
        .unwrap_or_default();
    if display.parent.is_empty() {
        return display;
    }
    if !state.groups.iter().any(|g| g.name == display.parent)
        || descendant(&store, display.parent.clone(), name)
    {
        display.parent.clear();
        return display;
    }
    let mut parent = display.parent.as_str();
    let mut seen = HashSet::new();
    while display.color.is_none() && !parent.is_empty() && seen.insert(parent) {
        let Some(next) = store.cache.group_display.get(parent) else {
            break;
        };
        display.color = next.color;
        parent = &next.parent;
    }
    display
}

impl State {
    #[cfg(test)]
    pub(in crate::rune_ui) fn preview_drop(&mut self, global: bool) {
        self.preview_subgroups();
        self.manager.group_ui = GroupUi::default();
        {
            let mut store = self.store.borrow_mut();
            store.cache.sessions[0].group = "示例项目".into();
            store.cache.sessions[2].group = "示例项目".into();
            store.cache.groups.push("归档".into());
        }
        self.refresh();
        self.browse_scope = BrowseScope::Group("示例项目".into());
        if global {
            self.manager.search_all_groups = true;
            self.session_search.replace_text("测试");
        } else {
            self.drag_over_group = Some("开发".into());
        }
    }

    #[cfg(test)]
    pub(in crate::rune_ui) fn preview_subgroups(&mut self) {
        {
            let mut store = self.store.borrow_mut();
            store.cache.groups = vec!["示例项目".into(), "开发".into()];
            store.cache.group_display.insert(
                "示例项目".into(),
                GroupDisplay {
                    parent: String::new(),
                    color: Some(0x5196de),
                },
            );
            store.cache.group_display.insert(
                "开发".into(),
                GroupDisplay {
                    parent: "示例项目".into(),
                    color: None,
                },
            );
            store.cache.sessions[1].group = "开发".into();
            store.cache.sessions[3].group = "开发".into();
            store.cache.session_recent.truncate(2);
        }
        self.refresh();
        self.browse_scope = BrowseScope::All;
        self.group_menu(Target::Group("开发".into()), 224., 317.);
    }

    pub(in crate::rune_ui) fn open_group_editor(&mut self) {
        self.edit_group(None, String::new());
    }

    fn edit_group(&mut self, rename: Option<String>, parent: String) {
        let mut draft = Draft {
            parent,
            ..Default::default()
        };
        if let Some(old) = rename {
            draft.name = TextEdit::new(&old);
            if let Some(p) = self.store.borrow().cache.group_display.get(&old) {
                draft.parent = p.parent.clone();
                draft.color = p.color;
            }
            draft.rename = Some(old);
        }
        draft.name.focused = true;
        self.manager.group_ui = GroupUi {
            edit: Some(draft),
            ..Default::default()
        };
    }

    fn dismiss_group(&mut self) {
        self.manager.group_ui = GroupUi::default();
    }

    fn save_group(&mut self) {
        let Some(d) = &self.manager.group_ui.edit else {
            return;
        };
        let name = d.name.text.trim().to_owned();
        let old = d.rename.clone();
        let appearance = GroupDisplay {
            parent: d.parent.clone(),
            color: d.color,
        };
        let mut store = self.store.borrow_mut();
        let problem = if name.is_empty() || name.chars().any(char::is_control) {
            Some(t("请输入有效的分组名称。", "Enter a valid group name."))
        } else if crate::config::is_reserved_session_group(&name) {
            Some(t(
                "名称已由系统保留，请换一个名称。",
                "This name is reserved. Choose another.",
            ))
        } else if store.session_group_exists(&name)
            && !old.as_ref().is_some_and(|s| s.eq_ignore_ascii_case(&name))
        {
            Some(t(
                "已存在同名分组。",
                "A group with this name already exists.",
            ))
        } else if !appearance.parent.is_empty()
            && (!store.session_group_exists(&appearance.parent)
                || descendant(
                    &store,
                    appearance.parent.clone(),
                    old.as_deref().unwrap_or(&name),
                ))
        {
            Some(t(
                "不能把分组移到自身或子分组下。",
                "A group cannot be its own parent or a child of its descendants.",
            ))
        } else {
            None
        };
        if let Some(text) = problem {
            self.manager.group_ui.error = Some(text.into());
            return;
        }
        let original = store.cache.clone();
        if let Some(old) = &old {
            store.rename_group(old, name.clone());
        } else {
            store.add_group(name.clone());
        }
        if appearance == GroupDisplay::default() {
            store.cache.group_display.remove(&name);
        } else {
            store.cache.group_display.insert(name.clone(), appearance);
        }
        if store.save().is_err() {
            store.cache = original;
            self.manager.group_ui.error = Some(
                t(
                    "无法保存分组。请检查配置目录后重试。",
                    "Could not save the group. Check the config folder and try again.",
                )
                .into(),
            );
            return;
        }
        drop(store);
        self.dismiss_group();
        self.refresh();
        if let Some(old) = old {
            self.remap_group(&old, Some(&name));
        }
        self.reveal_group(&name);
        if self.workspace == Workspace::Manager {
            self.set_scope(BrowseScope::Group(name));
        }
    }

    fn remap_group(&mut self, old: &str, new: Option<&str>) {
        let previous = BrowseScope::Group(old.into());
        let remap = |active: &mut BrowseScope| {
            if *active == previous {
                *active = new
                    .map(|v| BrowseScope::Group(v.into()))
                    .unwrap_or(BrowseScope::All);
            }
        };
        let remap_fold = |collapsed: &mut HashSet<BrowseScope>| {
            if collapsed.remove(&previous) {
                if let Some(value) = new {
                    collapsed.insert(BrowseScope::Group(value.into()));
                }
            }
        };
        remap(&mut self.browse_scope);
        remap_fold(&mut self.manager.collapsed_groups);
        remap_fold(&mut self.manager.terminal_folds);
        for view in self.manager.pages.values_mut() {
            remap(&mut view.scope);
            remap_fold(&mut view.collapsed);
        }
    }

    pub(super) fn group_menu(&mut self, target: Target, x: f32, y: f32) {
        self.manager.popup = None;
        self.manager.group_ui = GroupUi {
            menu: Some((target, x, y)),
            ..Default::default()
        };
    }

    pub(super) fn drop_folder(&mut self, name: &str, target: &str) {
        if name == target || crate::config::is_reserved_session_group(name) {
            return;
        }
        let mut store = self.store.borrow_mut();
        if !store.session_group_exists(name) {
            return;
        }
        let original = store.cache.clone();
        let source_parent = store
            .cache
            .group_display
            .get(name)
            .map(|d| d.parent.clone())
            .unwrap_or_default();
        let target_parent = store
            .cache
            .group_display
            .get(target)
            .map(|d| d.parent.clone())
            .unwrap_or_default();
        if target == "default" {
            store
                .cache
                .group_display
                .entry(name.into())
                .or_default()
                .parent
                .clear();
        } else if !store.session_group_exists(target) || descendant(&store, target.to_owned(), name)
        {
            return;
        } else if source_parent == target_parent {
            if !store.move_session_group(name, target) {
                return;
            }
        } else {
            store
                .cache
                .group_display
                .entry(name.into())
                .or_default()
                .parent = target.to_owned();
        }
        if store.save().is_err() {
            store.cache = original;
            self.manager.show_notice(t(
                "分组位置保存失败。",
                "Could not save the group position.",
            ));
            return;
        }
        drop(store);
        self.refresh();
    }

    fn remove_confirmed(&mut self) {
        let Some(target) = self.manager.group_ui.remove.clone() else {
            return;
        };
        let mut store = self.store.borrow_mut();
        let original = store.cache.clone();
        match &target {
            Target::Group(name) => {
                if crate::config::is_reserved_session_group(name) {
                    return;
                }
                store.remove_group(name);
            }
            Target::Connection(id) => {
                if self.open_tabs.contains(id)
                    || store
                        .sessions()
                        .iter()
                        .any(|s| s.jump_session_id == *id || s.jump_session_ids.contains(id))
                {
                    self.manager.group_ui.error = Some(
                        t(
                            "请先关闭会话，并移除其他连接对它的跳板引用。",
                            "Close this session and remove it as a jump host first.",
                        )
                        .into(),
                    );
                    return;
                }
                if store.get(id).is_none() {
                    return;
                }
                store.remove(id);
            }
        }
        if store.save().is_err() {
            store.cache = original;
            self.manager.group_ui.error = Some(
                t(
                    "删除未保存，请重试。",
                    "Could not save the deletion. Try again.",
                )
                .into(),
            );
            return;
        }
        drop(store);
        if let Target::Group(name) = target {
            self.remap_group(&name, None);
        }
        self.manager.checked.clear();
        self.dismiss_group();
        self.refresh();
    }
}

fn menu(s: &State, kit: &Kit, layers: &mut Vec<El>, target: &Target, x: f32, y: f32) {
    let mut menu = Menu::new("connection-tree-context")
        .open(true)
        .at(x, y)
        .min_width(188.)
        .surface_fill(Color::srgb(0x161616))
        .border_color(Color::srgb(0x414141))
        .padding(4.)
        .on_close(|s: &mut State| s.manager.group_ui.menu = None);
    let item = |label: &str, f: fn(&mut State, Target)| {
        let item = target.clone();
        MenuItem::new(label).on_select(move |s: &mut State| {
            s.dismiss_group();
            f(s, item.clone());
        })
    };
    let delete = item(t("删除", "Delete"), |s, t| {
        s.manager.group_ui.remove = Some(t)
    })
    .danger(true);
    let protocol = match s.sidebar_protocol() {
        ProtocolPage::Forward => t("隧道", "tunnel"),
        page => page.label(),
    };
    let new = item(&format!("{}{protocol}", t("新建", "New ")), |s, t| {
        if let Target::Group(name) = t {
            if s.workspace == Workspace::Terminal {
                s.new_in_terminal_folder(name);
                return;
            }
            s.set_scope(BrowseScope::Group(name));
        }
        s.open_connection_editor();
    });
    match target {
        Target::Group(_) => {
            menu = menu
                .item(item(t("新建分组", "New group"), |s, t| {
                    if let Target::Group(name) = t {
                        s.edit_group(None, name)
                    }
                }))
                .item(item(t("编辑", "Edit"), |s, t| {
                    if let Target::Group(name) = t {
                        s.edit_group(Some(name), String::new())
                    }
                }))
                .item(delete)
                .item(new);
        }
        Target::Connection(id) => {
            menu = menu.item(new);
            if !id.starts_with("system:") {
                menu = menu.item(item(t("编辑", "Edit"), |s, t| {
                    if let Target::Connection(id) = t {
                        s.edit_connection(id)
                    }
                }));
            }
            menu = menu.item(item(t("连接", "Connect"), |s, t| {
                if let Target::Connection(id) = t {
                    s.open_saved(&id)
                }
            }));
            if !id.starts_with("system:") {
                menu = menu.item(delete);
            }
        }
    }
    menu.build_overlay(kit, layers);
}

fn edit_dialog(s: &State, d: &Draft, kit: &Kit, layers: &mut Vec<El>) {
    let mut floating = vec![];
    let title = if d.rename.is_some() {
        t("编辑分组", "Edit group")
    } else {
        t("创建分组", "Create group")
    };
    let heading = row()
        .w_full()
        .h(42.)
        .items_center()
        .px(10.)
        .child(el().w(24.))
        .child(el().grow(1.))
        .child(text(title).font(ui(14., 550.)).color(ink()))
        .child(el().grow(1.))
        .child(
            icon_button(t("关闭", "Close"), &glyphs::CLOSE)
                .on_press(State::dismiss_group)
                .build(kit),
        )
        .child(rule());
    let name = TextInput::new(&d.name)
        .label(t("名称", "Name"))
        .plain()
        .height(32.)
        .width(None)
        .placeholder(t("输入分组名称", "Enter a group name"))
        .text_style(kit.ty.ui)
        .on_edit_opt(|s: &mut State| Some(&mut s.manager.group_ui.edit.as_mut()?.name))
        .on_key_preview(|s: &mut State, e, _| {
            if e.key == Key::Enter {
                s.save_group();
                true
            } else {
                false
            }
        })
        .build(kit)
        .key("group-editor-input")
        .fill(Color::srgb(0x252525))
        .border(
            1.,
            if d.name.focused {
                green()
            } else {
                Color::srgb(0x4b4b4b)
            },
        )
        .radius(5.);
    let field = |label: &str, value: El| {
        row()
            .w_full()
            .items_center()
            .gap(4.)
            .child(
                text(format!("{label}{}", t("：", ":")))
                    .font(kit.ty.ui)
                    .color(ink())
                    .w(if is_en() { 54. } else { 41. }),
            )
            .child(el().min_w(0.).grow(1.).child(value))
    };
    let mut swatches = row().w_full().items_center().gap(8.);
    static NO_COLOR: rune::Icon = rune::Icon {
        name: "empty-color-swatch",
        view: 16.,
        body: r#"<rect x="1" y="1" width="14" height="14" rx="2" stroke="currentColor" opacity="0.24" fill="none"/><path d="M1.5 14.5L14.5 1.5" stroke="currentColor" stroke-width="1.4"/>"#,
    };
    let badge = |value: Option<u32>| {
        IconButton::from_el(if let Some(color) = value {
            el().size(19., 19.).radius(4.).fill(Color::srgb(color))
        } else {
            icon(&NO_COLOR, 20.).color(Color::srgb(0xc43c48))
        })
        .label(
            value
                .map(|v| format!("{} #{v:06x}", t("颜色", "Color")))
                .unwrap_or_else(|| t("无颜色", "No color").into()),
        )
        .side(32.)
    };
    swatches = swatches.child(
        badge(d.color)
            .on_press(|s: &mut State| {
                if let Some(d) = s.manager.group_ui.edit.as_mut() {
                    d.palette_open = !d.palette_open;
                }
            })
            .build(kit)
            .key("group-swatch"),
    );
    if d.palette_open {
        let palette = row().gap(4.).children(
            std::iter::once(None)
                .chain(SWATCHES.into_iter().map(Some))
                .map(|value| {
                    badge(value)
                        .on_press(move |s: &mut State| {
                            if let Some(d) = s.manager.group_ui.edit.as_mut() {
                                d.color = value;
                                d.palette_open = false;
                            }
                        })
                        .build(kit)
                }),
        );
        swatches = swatches.child(row().grow(1.).min_w(0.).scroll_x().child(palette));
    }
    let mut body = col()
        .w_full()
        .px(17.)
        .pt(36.)
        .pb(17.)
        .gap(20.)
        .child(field(t("名称", "Name"), name))
        .child(field(t("颜色", "Color"), swatches));
    if !d.parent.is_empty() || d.rename.is_some() {
        let mut choices = vec![SelectOption::new("default", t("顶级分组", "Top level"))];
        let store = s.store.borrow();
        for g in s
            .groups
            .iter()
            .filter(|g| !crate::config::is_reserved_session_group(&g.name))
        {
            if d.rename
                .as_deref()
                .is_some_and(|old| descendant(&store, g.name.clone(), old))
            {
                continue;
            }
            choices.push(SelectOption::new(&g.name, &g.name));
        }
        let parent = Select::options("parent-group", &choices)
            .label(t("上级分组", "Parent group"))
            .fill()
            .appearance(SelectAppearance::Field)
            .current(Some(if d.parent.is_empty() {
                "default"
            } else {
                &d.parent
            }))
            .open(d.parent_open)
            .on_toggle(|s: &mut State| {
                if let Some(d) = &mut s.manager.group_ui.edit {
                    d.parent_open = !d.parent_open
                }
            })
            .on_close(|s: &mut State| {
                if let Some(d) = &mut s.manager.group_ui.edit {
                    d.parent_open = false
                }
            })
            .on_choose(|s: &mut State, value, _| {
                if let Some(d) = &mut s.manager.group_ui.edit {
                    d.parent_open = false;
                    d.parent = if value == "default" {
                        String::new()
                    } else {
                        value.to_string()
                    };
                }
            })
            .build(kit, &mut floating);
        body = body.child(field(t("上级", "Parent"), parent));
    }
    if let Some(msg) = &s.manager.group_ui.error {
        body = body.child(text(msg).font(kit.ty.ui).color(kit.c.danger.fg).wrap());
    }
    let footer = row()
        .w_full()
        .h(56.)
        .items_center()
        .gap(8.)
        .child(
            el().pin(Some(0.), Some(0.), Some(0.), None)
                .h(HAIRLINE)
                .fill(Color::srgb(0x383838)),
        )
        .child(el().grow(1.))
        .child(
            Button::new(t("取 消", "Cancel"))
                .variant(ButtonVariant::Outline)
                .on_press(State::dismiss_group)
                .build(kit)
                .size(if is_en() { 76. } else { 55. }, 32.),
        )
        .child(
            action(t("确 认", "Save"))
                .on_press(State::save_group)
                .build(kit)
                .size(if is_en() { 76. } else { 55. }, 32.),
        );
    let dialog = col()
        .key("group-editor-overlay")
        .role("dialog")
        .label(title)
        .modal(true, State::dismiss_group)
        .w_full()
        .max_w(520.)
        .max_h(380.)
        .radius(9.)
        .fill(Color::srgb(0x171717))
        .border(HAIRLINE, Color::srgb(0x343434))
        .child(heading)
        .child(body)
        .child(el().w_full().px(17.).child(footer));
    layers.push(
        el().pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .padding(12.)
            .center()
            .fill(Color::BLACK.alpha(0.55))
            .child(dialog),
    );
    layers.extend(floating);
}

pub(super) fn overlays(s: &State, kit: &Kit, layers: &mut Vec<El>) -> bool {
    let ui = &s.manager.group_ui;
    if let Some((target, x, y)) = &ui.menu {
        menu(s, kit, layers, target, *x, *y);
    } else if let Some(d) = &ui.edit {
        edit_dialog(s, d, kit, layers);
    } else if let Some(target) = &ui.remove {
        let message = match target {
            Target::Connection(id) => s
                .store
                .borrow()
                .get(id)
                .map(|r| {
                    if is_en() {
                        format!("Delete “{}” and its saved connection settings?", r.name)
                    } else {
                        format!("删除本地连接「{}」？已保存的连接设置将被移除。", r.name)
                    }
                })
                .unwrap_or_default(),
            Target::Group(name) if is_en() => {
                format!("Delete “{name}”? Connections will move to Ungrouped. Subgroups will move up one level.")
            }
            Target::Group(name) => {
                format!("删除「{name}」？组内连接会移到未分组，子分组会移到上一级。")
            }
        };
        let footer = row()
            .w_full()
            .gap(8.)
            .items_center()
            .child(el().grow(1.))
            .child(
                Button::new(t("取消", "Cancel"))
                    .variant(ButtonVariant::Ghost)
                    .on_press(State::dismiss_group)
                    .build(kit),
            )
            .child(
                action(t("删除", "Delete"))
                    .skin_with(|b| primary(b).fill(Color::srgb(0xb73537)))
                    .on_press(State::remove_confirmed)
                    .build(kit),
            );
        Dialog::new("delete-local", t("确认删除", "Confirm deletion"))
            .open(true)
            .fit()
            .width(420.)
            .body_padded(true)
            .child(text(message).w_full().font(kit.ty.ui).color(ink()).wrap())
            .child(
                text(ui.error.clone().unwrap_or_default())
                    .font(kit.ty.ui)
                    .color(kit.c.danger.fg)
                    .w_full()
                    .wrap(),
            )
            .on_close(State::dismiss_group)
            .footer(footer)
            .build(kit, layers);
    } else {
        return false;
    }
    true
}
