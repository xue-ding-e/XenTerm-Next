//! Saved snippets. The only terminal interaction is an explicit composer fill.
use super::theme::*;
use super::*;
use crate::config::QuickCommand;
use rune::{icon, ScrollSpec};
use rune_kit::{glyphs, Dialog, ScrollBar, Select, SelectAppearance, SelectOption, TextArea};
use std::collections::{BTreeMap, HashSet};

#[derive(Default)]
pub(super) struct Commands {
    query: TextEdit,
    folded: HashSet<String>,
    search_folded: HashSet<String>,
    managing: bool,
    draft: Draft,
    #[cfg(test)]
    preview: bool,
}

#[derive(Default)]
struct Draft {
    target: Option<Target>,
    deleting: bool,
    name: TextEdit,
    body: TextEdit,
    group: String,
    choosing: bool,
    error: Option<&'static str>,
}

enum Target {
    Command(Option<(usize, QuickCommand)>),
    Group(Option<String>),
}

impl State {
    pub(super) fn manage_commands(&mut self) {
        self.quick.managing = true;
        self.quick.draft = Draft::default();
        self.layout.terminal_focus = false;
    }
}

fn command(s: &mut State, index: Option<usize>, group: &str, deleting: bool) {
    let mut d = Draft {
        group: group.into(),
        deleting,
        ..Default::default()
    };
    let original = if let Some(i) = index {
        let Some(c) = s.store.borrow().quick_commands().get(i).cloned() else {
            return;
        };
        d.name = TextEdit::new(&c.name);
        d.body = TextEdit::new(&c.command);
        d.group = c.group.trim().into();
        Some((i, c))
    } else {
        None
    };
    d.target = Some(Target::Command(original));
    s.quick.draft = d;
    s.layout.terminal_focus = false;
}

fn folder(s: &mut State, old: Option<&str>, deleting: bool) {
    s.quick.draft = Draft {
        target: Some(Target::Group(old.map(str::to_owned))),
        name: TextEdit::new(old.unwrap_or_default()),
        deleting,
        ..Default::default()
    };
    s.layout.terminal_focus = false;
}

fn back(s: &mut State) {
    if s.quick.draft.choosing {
        s.quick.draft.choosing = false;
    } else if s.quick.draft.target.is_some() {
        s.quick.draft = Draft::default();
    } else {
        s.quick.managing = false;
    }
}

// Include both registered empty folders and folders referenced only by a snippet.
fn groups(store: &ConfigStore) -> BTreeMap<String, Vec<usize>> {
    let mut tree = BTreeMap::<String, Vec<usize>>::new();
    for name in store.quick_groups() {
        if !name.trim().is_empty() {
            tree.entry(name.trim().into()).or_default();
        }
    }
    for (i, c) in store.quick_commands().iter().enumerate() {
        tree.entry(c.group.trim().into()).or_default().push(i);
    }
    tree
}

fn label(group: &str) -> &str {
    if group.is_empty() {
        "未分组"
    } else {
        group
    }
}

const CHANGED: &str = "列表已更新，请取消后重新选择。";

impl Draft {
    fn valid(&self) -> bool {
        !self.name.text.trim().is_empty()
            && (!matches!(self.target, Some(Target::Command(_)))
                || !self.body.text.trim().is_empty())
    }

    fn apply(&self, store: &mut ConfigStore) -> Result<(), &'static str> {
        let name = self.name.text.trim();
        if !self.deleting && !self.valid() {
            return Err("请填写必填项。");
        }
        let tree = groups(store);
        match self.target.as_ref().ok_or(CHANGED)? {
            Target::Command(original) => {
                let mut entry = QuickCommand::default();
                if let Some((i, old)) = original {
                    let c = store.quick_commands().get(*i).ok_or(CHANGED)?;
                    if c.name != old.name
                        || c.command != old.command
                        || c.group != old.group
                        || c.send_enter != old.send_enter
                    {
                        return Err(CHANGED);
                    }
                    if self.deleting {
                        store.cache.quick_commands.remove(*i);
                        return Ok(());
                    }
                    entry.send_enter = old.send_enter;
                }
                if !self.group.is_empty() && !tree.contains_key(&self.group) {
                    return Err(CHANGED);
                }
                entry.name = name.into();
                entry.command = self.body.text.to_string();
                entry.group = self.group.clone();
                if let Some((i, _)) = original {
                    store.update_quick_command(*i, entry);
                } else {
                    store.cache.quick_commands.push(entry);
                }
            }
            Target::Group(old) => {
                if let Some(old) = old {
                    if old.is_empty() || !tree.contains_key(old) {
                        return Err(CHANGED);
                    }
                }
                if !self.deleting {
                    if name.eq_ignore_ascii_case("default") || name == "未分组" {
                        return Err("请换一个分组名称。");
                    }
                    if tree.contains_key(name) && old.as_deref() != Some(name) {
                        return Err("分组名称已存在。");
                    }
                }
                if let Some(old) = old {
                    // Imported folder names may have surrounding whitespace.
                    store.cache.quick_groups.retain(|g| g.trim() != old);
                    for c in &mut store.cache.quick_commands {
                        if c.group.trim() == old {
                            c.group = if self.deleting {
                                String::new()
                            } else {
                                name.into()
                            };
                        }
                    }
                }
                if !self.deleting {
                    store.add_quick_group(name.into());
                }
            }
        }
        Ok(())
    }
}

fn save(s: &mut State) {
    #[cfg(test)]
    if s.quick.preview {
        return;
    }
    let (old_group, destination, deleting, result) = {
        let d = &s.quick.draft;
        let old_group = match &d.target {
            Some(Target::Group(Some(old))) => Some(old.clone()),
            _ => None,
        };
        let destination = if matches!(d.target, Some(Target::Group(_))) {
            d.name.text.trim().to_owned()
        } else {
            d.group.clone()
        };
        let deleting = d.deleting;
        let mut store = s.store.borrow_mut();
        let commands = store.quick_commands().to_vec();
        let folders = store.quick_groups().to_vec();
        let result = d
            .apply(&mut store)
            .and_then(|_| store.save().map_err(|_| "保存失败，请重试。"));
        if let Err(message) = result {
            store.set_quick_commands(commands);
            store.cache.quick_groups = folders;
            (old_group, destination, deleting, Err(message))
        } else {
            (old_group, destination, deleting, Ok(()))
        }
    };
    if let Err(message) = result {
        s.quick.draft.error = Some(message);
        return;
    }
    if let Some(old) = old_group {
        s.quick.folded.remove(&old);
    }
    if !deleting {
        s.quick.folded.remove(&destination);
        s.quick.query = TextEdit::default();
    }
    s.quick.draft = Draft::default();
}

fn fill(s: &mut State, tx: &mut Tx, i: usize) {
    if s.workspace != Workspace::Terminal || s.selected.is_none() {
        return;
    }
    #[cfg(feature = "remote-desktop")]
    if s.selected
        .as_ref()
        .is_some_and(|id| s.desktops.contains_key(id))
    {
        return;
    }
    let store = s.store.borrow();
    if let Some(c) = store.quick_commands().get(i) {
        // Even legacy entries with send_enter set only populate the editable field.
        s.layout.show_command = true;
        s.command_edit.replace_text(c.command.clone());
        tx.focus_in("command-input", "input", true);
    }
}

fn toolbar(s: &State, kit: &Kit, manager: bool) -> El {
    let key = if manager { "quick-list" } else { "quick-tree" };
    let search = TextInput::new(&s.quick.query)
        .label("搜索快捷命令")
        .plain()
        .width(None)
        .height(32.)
        .leading_icon(&glyphs::SEARCH)
        .leading_icon_size(14.)
        .placeholder("搜索命令或分组")
        .text_style(kit.ty.ui)
        .clear_button()
        .on_edit(|s: &mut State| &mut s.quick.query)
        .on_change(move |s: &mut State, tx: &mut Tx| {
            s.quick.search_folded.clear();
            tx.scroll_to_y(key, 0.);
        })
        .build(kit)
        .key(format!("{key}-query"))
        .radius(4.)
        .fill(Color::srgb(0x191919))
        .border(
            HAIRLINE,
            if s.quick.query.focused {
                accent()
            } else {
                Color::srgb(0x454545)
            },
        );
    let buttons = row()
        .w_full()
        .items_center()
        .gap(6.)
        .child(icon(&icons::BOOK, 14.).color(accent()))
        .child(
            text(if manager {
                "本地命令"
            } else {
                "快捷命令"
            })
            .font(kit.ty.ui_medium)
            .color(ink())
            .min_w(0.)
            .shrink()
            .truncate(),
        )
        .child(el().grow(1.))
        .child(
            tool("分组", &glyphs::PLUS)
                .on_press(|s: &mut State| folder(s, None, false))
                .build(kit)
                .size(56., TOOL)
                .px(4.)
                .gap(3.),
        )
        .child(
            action("命令")
                .icon(&glyphs::PLUS)
                .on_press(|s: &mut State| command(s, None, "", false))
                .build(kit)
                .size(60., if manager { ACTION_HEIGHT } else { TOOL })
                .px(4.)
                .gap(3.),
        )
        .children((!manager).then(|| {
            icon_tool("管理快捷命令", &icons::SETTINGS)
                .on_press(State::manage_commands)
                .build(kit)
        }));
    col().w_full().gap(8.).child(buttons).child(search)
}

fn clickable(title: String) -> El {
    row()
        .grow(1.)
        .min_w(0.)
        .h(TREE_ROW)
        .items_center()
        .px(5.)
        .gap(6.)
        .role("button")
        .label(title)
        .focusable(true)
        .focus_ring(1., -1., accent())
        .radius(4.)
        .hover_fill(Color::WHITE.alpha(0.08))
}

fn item(kit: &Kit, i: usize, c: &QuickCommand, manager: bool) -> El {
    let mut line = clickable(if manager {
        format!("编辑 {}", c.name)
    } else {
        format!("填入 {}", c.name)
    })
    .child(icon(&icons::TERMINAL, 14.).color(Color::srgb(0xe6b957)));
    let title = text(&c.name)
        .font(kit.ty.ui)
        .color(ink())
        .w_full()
        .truncate();
    if manager {
        let snippet: String = c
            .command
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(120)
            .collect();
        line = line
            .h(44.)
            .child(
                col().min_w(0.).grow(1.).gap(1.).child(title).child(
                    text(snippet)
                        .font(ui(11., 400.))
                        .color(quiet())
                        .w_full()
                        .truncate(),
                ),
            )
            .on_press(move |s: &mut State| command(s, Some(i), "", false));
    } else {
        line = line
            .child(el().grow(1.).min_w(0.).child(title))
            .on_press(move |s: &mut State, tx: &mut Tx| fill(s, tx, i));
    }
    let mut entry = row()
        .key(format!("quick-item-{i}"))
        .w_full()
        .items_center()
        .pl(18.)
        .gap(2.)
        .child(line);
    if manager {
        entry = entry
            .child(
                icon_button("编辑或移动分组", &icons::EDIT)
                    .on_press(move |s: &mut State| command(s, Some(i), "", false))
                    .build(kit),
            )
            .child(
                icon_button("删除命令", &icons::TRASH)
                    .on_press(move |s: &mut State| command(s, Some(i), "", true))
                    .build(kit),
            );
    }
    entry
}

fn tree(s: &State, kit: &Kit, manager: bool) -> El {
    let store = s.store.borrow();
    let query = s.quick.query.text.trim().to_lowercase();
    let mut list = col().w_full().pr(6.).gap(2.);
    let mut empty = true;
    for (n, (group, mut members)) in groups(&store).into_iter().enumerate() {
        let title = label(&group);
        if !query.is_empty() && !title.to_lowercase().contains(&query) {
            members.retain(|&i| {
                let c = &store.quick_commands()[i];
                c.name.to_lowercase().contains(&query) || c.command.to_lowercase().contains(&query)
            });
            if members.is_empty() {
                continue;
            }
        }
        empty = false;
        let open = if query.is_empty() {
            !s.quick.folded.contains(&group)
        } else {
            !s.quick.search_folded.contains(&group)
        };
        let toggle = group.clone();
        let mut heading = clickable(title.into())
            .child(
                icon(
                    if open {
                        &glyphs::TRIANGLE_DOWN
                    } else {
                        &glyphs::TRIANGLE_RIGHT
                    },
                    9.,
                )
                .color(quiet()),
            )
            .child(icon(&glyphs::FOLDER, 15.).color(Color::srgb(0xffda65)))
            .child(
                text(title)
                    .font(kit.ty.ui_medium)
                    .color(ink())
                    .min_w(0.)
                    .shrink()
                    .truncate(),
            )
            .child(
                text(members.len().to_string())
                    .font(ui(11., 400.))
                    .color(quiet()),
            );
        heading = heading.on_press(move |s: &mut State| {
            let folded = if s.quick.query.text.trim().is_empty() {
                &mut s.quick.folded
            } else {
                &mut s.quick.search_folded
            };
            if open {
                folded.insert(toggle.clone());
            } else {
                folded.remove(&toggle);
            }
        });
        let add = group.clone();
        let mut header = row()
            .key(format!("quick-folder-{n}"))
            .w_full()
            .items_center()
            .gap(2.)
            .child(heading)
            .child(
                icon_button("在此分组添加命令", &glyphs::PLUS)
                    .on_press(move |s: &mut State| command(s, None, &add, false))
                    .build(kit),
            );
        if manager && !group.is_empty() {
            let edit = group.clone();
            header = header
                .child(
                    icon_button("重命名分组", &icons::EDIT)
                        .on_press(move |s: &mut State| folder(s, Some(&edit), false))
                        .build(kit),
                )
                .child(
                    icon_button("删除分组", &icons::TRASH)
                        .on_press(move |s: &mut State| folder(s, Some(&group), true))
                        .build(kit),
                );
        }
        list = list.child(header);
        if open {
            for i in members {
                list = list.child(item(kit, i, &store.quick_commands()[i], manager));
            }
        }
    }
    if empty {
        list = list.child(
            col()
                .w_full()
                .py(28.)
                .center()
                .gap(8.)
                .child(icon(&icons::BOOK, 22.).color(quiet()))
                .child(
                    text(if query.is_empty() {
                        "暂无快捷命令"
                    } else {
                        "没有匹配的命令或分组"
                    })
                    .font(kit.ty.ui)
                    .color(quiet()),
                ),
        );
    }
    col()
        .key(if manager { "quick-list" } else { "quick-tree" })
        .w_full()
        .min_h(0.)
        .grow(1.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(list)
        .scroll_bar_styled(scroll_style(kit))
}

pub(super) fn panel(state: &State, kit: &Kit) -> El {
    col()
        .key("quick-panel")
        .w_full()
        .h_full()
        .min_h(0.)
        .padding(9.)
        .gap(8.)
        .child(toolbar(state, kit, false))
        .child(el().w_full().h(HAIRLINE).fill(chrome()))
        .child(tree(state, kit, false))
        .child(
            text("单击命令填入输入框")
                .font(ui(11., 400.))
                .color(quiet()),
        )
}

fn editor(state: &State, kit: &Kit, size: (f32, f32), floating: &mut Vec<El>) -> El {
    let d = &state.quick.draft;
    let snippet = matches!(d.target, Some(Target::Command(_)));
    let mut body = col().w_full().gap(12.);
    if d.deleting {
        let message = if snippet {
            format!("确定删除快捷命令“{}”吗？", d.name.text)
        } else {
            format!("确定删除分组“{}”吗？组内命令将移至“未分组”。", d.name.text)
        };
        return body.child(
            text(message)
                .w_full()
                .wrap_anywhere()
                .font(kit.ty.ui)
                .color(ink()),
        );
    }
    let field = |title: &'static str, control: El| {
        let caption = text(title).font(kit.ty.ui).color(ink());
        if size.0 < 410. {
            col().w_full().gap(5.).child(caption).child(control)
        } else {
            row()
                .w_full()
                .gap(8.)
                .child(el().w(54.).h(32.).center_y().child(caption))
                .child(el().grow(1.).min_w(0.).child(control))
        }
    };
    let frame = |input: El, focused: bool| {
        input.radius(5.).fill(Color::srgb(0x292929)).border(
            1.,
            if focused {
                accent()
            } else {
                Color::srgb(0x505050)
            },
        )
    };
    let title = if snippet {
        "命令名称"
    } else {
        "分组名称"
    };
    let name = TextInput::new(&d.name)
        .plain()
        .width(None)
        .height(32.)
        .label(title)
        .placeholder(format!("请输入{title}"))
        .text_style(kit.ty.ui)
        .on_edit(|s: &mut State| &mut s.quick.draft.name)
        .build(kit)
        .key("quick-name");
    body = body.child(field(title, frame(name, d.name.focused)));
    if snippet {
        let mut choices = vec![SelectOption::new("", "未分组")];
        for name in groups(&state.store.borrow())
            .keys()
            .filter(|g| !g.is_empty())
        {
            choices.push(SelectOption::new(name, name));
        }
        let select = Select::options("quick-group", &choices)
            .label("所属分组")
            .fill()
            .appearance(SelectAppearance::Field)
            .current(Some(d.group.as_str()))
            .open(d.choosing)
            .on_toggle(|s: &mut State| s.quick.draft.choosing = !s.quick.draft.choosing)
            .on_close(|s: &mut State| s.quick.draft.choosing = false)
            .on_choose(|s: &mut State, id, _| {
                s.quick.draft.group = id.to_string();
                s.quick.draft.choosing = false;
            })
            .build(kit, floating);
        let content = TextArea::new(&d.body)
            .plain()
            .width(None)
            .rows(4)
            .return_inserts_newline(true)
            .label("命令内容")
            .placeholder("请输入命令")
            .on_edit(|s: &mut State| &mut s.quick.draft.body)
            .build(kit)
            .key("quick-body")
            .h(if size.1 < 460. { 80. } else { 104. });
        body = body
            .child(field("所属分组", select.h(32.)))
            .child(field("命令内容", frame(content, d.body.focused)))
            .child(
                text("选择命令仅填入输入框，需手动发送。")
                    .w_full()
                    .wrap_anywhere()
                    .font(kit.ty.ui)
                    .color(quiet()),
            );
    }
    body
}

pub(super) fn overlay(state: &State, kit: &Kit, size: (f32, f32), layers: &mut Vec<El>) -> bool {
    let d = &state.quick.draft;
    let margin = if size.0 < 420. || size.1 < 440. {
        8.
    } else {
        16.
    };
    let Some(target) = &d.target else {
        if !state.quick.managing {
            return false;
        }
        let body = col()
            .w_full()
            .gap(10.)
            .child(toolbar(state, kit, true))
            .child(el().w_full().h(HAIRLINE).fill(chrome()))
            .child(tree(state, kit, true).h((size.1 - 206.).clamp(72., 344.)));
        Dialog::new("quick-manage", "管理快捷命令")
            .open(true)
            .width(508.)
            .fit()
            .layer_margin(margin)
            .body_padded(true)
            .body_scrollable(true)
            .on_close(back)
            .child(body)
            .build(kit, layers);
        return true;
    };
    let title = match (target, d.deleting) {
        (Target::Command(_), true) => "删除命令",
        (Target::Group(_), true) => "删除分组",
        (Target::Command(Some(_)), false) => "编辑快捷命令",
        (Target::Command(None), false) => "新建快捷命令",
        (Target::Group(Some(_)), false) => "重命名分组",
        (Target::Group(None), false) => "新建分组",
    };
    let mut floating = Vec::new();
    let mut body = editor(state, kit, size, &mut floating);
    if let Some(error) = d.error {
        body = body.child(
            text(error)
                .w_full()
                .wrap_anywhere()
                .font(kit.ty.ui)
                .color(kit.c.danger.fg),
        );
    }
    let ok = if d.deleting {
        action("删除").skin_with(|skin| primary(skin).fill(Color::srgb(0xb73537)))
    } else {
        action("保存").disabled(!d.valid())
    };
    let footer = row()
        .w_full()
        .items_center()
        .gap(6.)
        .child(el().grow(1.))
        .child(
            Button::new("取消")
                .variant(ButtonVariant::Outline)
                .on_press(back)
                .build(kit)
                .size(60., ACTION_HEIGHT),
        )
        .child(
            ok.on_press(save)
                .build(kit)
                .key("quick-confirm")
                .size(60., ACTION_HEIGHT),
        );
    Dialog::new("quick-edit", title)
        .open(true)
        .width(if d.deleting { 384. } else { 456. })
        .fit()
        .layer_margin(margin)
        .body_padded(true)
        .body_scrollable(true)
        .click_outside(false)
        .on_close(back)
        .child(body)
        .footer(footer)
        .build(kit, layers);
    layers.extend(floating);
    true
}

#[cfg(test)]
pub(super) fn preview(s: &mut State, scene: &str) {
    if !matches!(scene, "quick-panel" | "quick-manage" | "quick-edit") {
        return;
    }
    s.quick = Commands {
        preview: true,
        ..Default::default()
    };
    {
        let mut store = s.store.borrow_mut();
        store.cache.quick_groups = vec!["开发调试".into(), "系统状态".into(), "日志".into()];
        store.set_quick_commands(
            [
                ("当前目录", "pwd", ""),
                ("查看文件", "ls -lah", ""),
                ("工作区变更", "git status --short", "开发调试"),
                ("最近提交", "git log -5 --oneline", "开发调试"),
                ("磁盘使用情况", "df -h", "系统状态"),
                ("运行时间", "uptime", "系统状态"),
                ("查看应用日志", "tail -n 50 demo.log", "日志"),
            ]
            .into_iter()
            .map(|(name, command, group)| QuickCommand {
                name: name.into(),
                command: command.into(),
                group: group.into(),
                send_enter: false,
            })
            .collect(),
        );
    }
    s.quick.folded.insert("日志".into());
    if scene != "quick-panel" {
        s.manage_commands();
    }
    if scene == "quick-edit" {
        command(s, Some(2), "", false);
    }
}
