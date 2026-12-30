use super::*;
use rune::ScrollSpec;
use rune_kit::{Dialog, ScrollBar, Select, SelectAppearance, SelectOption};

fn dismiss(s: &mut State) {
    s.manager.batch = None;
}

fn groups(state: &State, d: &Draft, kit: &Kit, popups: &mut Vec<El>) -> El {
    let entries = std::iter::once(SelectOption::new("default", t("未分组", "Ungrouped")))
        .chain(
            state
                .groups
                .iter()
                .filter(|g| !crate::config::is_reserved_session_group(&g.name))
                .map(|g| SelectOption::new(&g.name, &g.name)),
        )
        .collect::<Vec<_>>();
    let picker = Select::options("batch-destination", &entries)
        .label(t("目标分组", "Group"))
        .fill()
        .appearance(SelectAppearance::Field)
        .placeholder(t("请选择目标分组", "Choose a group"))
        .current((!d.target.is_empty()).then_some(d.target.as_str()))
        .open(d.picker)
        .max_height(208.)
        .on_toggle(|s: &mut State| {
            if let Some(d) = &mut s.manager.batch {
                d.picker = !d.picker;
            }
        })
        .on_close(|s: &mut State| {
            if let Some(d) = &mut s.manager.batch {
                d.picker = false;
            }
        })
        .on_choose(|s: &mut State, key, _| {
            if let Some(d) = &mut s.manager.batch {
                d.target = key.to_owned();
                d.picker = false;
                d.error = None;
            }
        })
        .build(kit, popups)
        .h(32.)
        .radius(5.)
        .fill(Color::srgb(0x292929))
        .border(
            1.,
            if d.picker {
                accent()
            } else {
                Color::srgb(0x505050)
            },
        );
    row()
        .w_full()
        .items_center()
        .gap(10.)
        .child(text(t("目标分组", "Group")).font(kit.ty.ui).color(ink()))
        .child(el().grow(1.).min_w(0.).child(picker))
}

pub(in crate::rune_ui::manager) fn overlay(
    state: &State,
    kit: &Kit,
    (width, height): (f32, f32),
    layers: &mut Vec<El>,
) -> bool {
    let Some(d) = state.manager.batch.as_ref() else {
        return false;
    };
    let mut popups = vec![];
    let count = d.items.len();
    let (explain, verb) = match d.action {
        Action::Duplicate => (
            t(
                "副本会保留原连接的认证方式、跳板与转发设置。",
                "Copies keep authentication, jump hosts and forwarding settings.",
            ),
            t("创建副本", "Duplicate"),
        ),
        Action::Move => (
            t(
                "移动连接不会中断已打开的会话。",
                "Moving connections keeps open sessions running.",
            ),
            t("移动", "Move"),
        ),
        Action::Remove => (
            t(
                "删除后将同时移除本地保存的连接配置和凭据。此操作无法撤销。",
                "This permanently deletes local connection settings and saved credentials.",
            ),
            t("删除", "Delete"),
        ),
        Action::Connect => (
            t(
                "每个连接将在独立的标签中打开。已打开的连接会沿用原会话。",
                "Each connection opens in its own tab. Existing tabs are reused.",
            ),
            t("打开", "Open"),
        ),
        _ => return false,
    };
    let danger = d.action == Action::Remove;
    let mut records = col().w_full().pr(8.);
    for item in &d.items {
        records = records.child(
            row()
                .w_full()
                .h(32.)
                .items_center()
                .gap(8.)
                .px(8.)
                .child(icon(&icons::SERVER, 14.).color(quiet()))
                .child(
                    text(&item.name)
                        .font(kit.ty.ui_medium)
                        .color(ink())
                        .min_w(0.)
                        .shrink()
                        .truncate()
                        .help_when_truncated(item.name.clone()),
                )
                .child(el().grow(1.))
                .children((!state.manager.hide_addresses).then(|| {
                    text(&item.address)
                        .font(kit.ty.ui)
                        .color(quiet())
                        .max_w(if width < 410. { 110. } else { 175. })
                        .min_w(0.)
                        .shrink()
                        .truncate()
                        .help_when_truncated(item.address.clone())
                })),
        );
    }
    let mut body = col()
        .w_full()
        .gap(12.)
        .child(
            text(explain)
                .w_full()
                .wrap()
                .font(kit.ty.ui)
                .color(if danger {
                    Color::srgb(0xff8984)
                } else {
                    kit.c.text_muted
                }),
        )
        .child(
            col()
                .key("batch-items")
                .w_full()
                .min_h(0.)
                .max_h(if height < 440. { 64. } else { 160. })
                .fill(Color::srgb(0x191919))
                .radius(5.)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(records)
                .scroll_bar_styled(scroll_style(kit)),
        );
    if d.action == Action::Move {
        body = body.child(groups(state, d, kit, &mut popups));
        if !state
            .groups
            .iter()
            .any(|g| !crate::config::is_reserved_session_group(&g.name))
        {
            body = body.child(
                row()
                    .w_full()
                    .items_center()
                    .gap(8.)
                    .child(
                        text(t("当前还没有自定义分组", "No custom groups yet"))
                            .font(kit.ty.ui)
                            .color(quiet())
                            .min_w(0.)
                            .shrink()
                            .wrap(),
                    )
                    .child(el().grow(1.))
                    .child(
                        tool(t("新建分组", "New group"), &glyphs::PLUS)
                            .on_press(|s: &mut State| {
                                dismiss(s);
                                s.open_group_editor();
                            })
                            .build(kit),
                    ),
            );
        }
    }
    if let Some(error) = &d.error {
        body = body.child(
            text(error)
                .font(kit.ty.ui)
                .color(kit.c.danger.fg)
                .w_full()
                .wrap(),
        );
    }
    let no_change = if d.action == Action::Move {
        let store = state.store.borrow();
        d.target.is_empty()
            || d.items.iter().all(|i| {
                store
                    .get(&i.id)
                    .is_some_and(|s| display_group(s) == d.target)
            })
    } else {
        false
    };
    let mut submit = action(verb).disabled(no_change || d.action.blocked(state, &d.items));
    if danger {
        submit = submit.skin_with(|b| primary(b).fill(Color::srgb(0xb73537)));
    }
    let footer = row()
        .w_full()
        .gap(6.)
        .items_center()
        .child(
            text(if is_en() {
                if width < 420. {
                    count.to_string()
                } else if count == 1 {
                    "1 connection".into()
                } else {
                    format!("{count} connections")
                }
            } else {
                format!("{count} 个连接")
            })
            .font(kit.ty.ui)
            .color(quiet())
            .min_w(0.)
            .shrink()
            .truncate(),
        )
        .child(el().grow(1.))
        .child(
            Button::new(t("取消", "Cancel"))
                .variant(ButtonVariant::Outline)
                .on_press(dismiss)
                .build(kit)
                .size(if is_en() { 76. } else { 60. }, 32.),
        )
        .child(
            submit
                .on_press(State::confirm_batch)
                .build(kit)
                .min_w(60.)
                .h(32.)
                .key("batch-submit"),
        );
    Dialog::new("batch-review", d.action.label())
        .content_key("batch-dialog")
        .open(true)
        .width(460.)
        .fit()
        .on_close(dismiss)
        .click_outside(false)
        .layer_margin(if height < 520. { TITLEBAR } else { 16. })
        .body_padded(true)
        .body_scrollable(true)
        .child(body)
        .footer(footer)
        .build(kit, layers);
    layers.extend(popups);
    true
}
