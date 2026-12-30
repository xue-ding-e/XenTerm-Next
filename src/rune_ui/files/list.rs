//! SFTP detail view. Use the same virtual table as the connection center.
//! The table's column sizes and sort order belong to this tab only.
use super::*;
use rune_kit::{Cell, Checkbox, CheckboxColors, Table, TableColumn, TableStyle};
use std::{borrow::Cow, rc::Rc};

fn optional_columns() -> [(&'static str, &'static str); 3] {
    [
        ("size", t("大小", "Size")),
        ("mode", t("权限", "Permissions")),
        ("mtime", t("修改时间", "Modified")),
    ]
}

fn mode_string(mode: u32) -> String {
    if mode == 0 {
        return "—".into();
    }
    let mut bits = String::with_capacity(9);
    for (shift, mask, special) in [(6, 0o4000, 's'), (3, 0o2000, 's'), (0, 0o1000, 't')] {
        let triad = mode >> shift;
        bits.push(if triad & 4 != 0 { 'r' } else { '-' });
        bits.push(if triad & 2 != 0 { 'w' } else { '-' });
        bits.push(match (mode & mask != 0, triad & 1 != 0) {
            (true, true) => special,
            (true, false) => special.to_ascii_uppercase(),
            (false, true) => 'x',
            _ => '-',
        });
    }
    bits
}

fn settings(tab: &str) -> String {
    format!("file-columns-{tab}")
}

pub(super) fn columns(view: &SftpTabState, kit: &Kit, tab: &str, layers: &mut Vec<El>) {
    let mut menu = Menu::new(settings(tab))
        .open(true)
        .min_width(184.)
        .max_width(192.)
        .padding(4.)
        .separator_spacing(4., 4.)
        .placement(rune_kit::Placement::BottomEnd)
        .check_placement(rune_kit::MenuCheckPlacement::Leading)
        .check_color(theme::accent())
        .surface_fill(Color::srgb(0x303030))
        .border_color(edge())
        .group_label(t("列显示设置", "Choose columns"))
        .on_close(|s: &mut State| {
            if let Some(v) = s.active_sftp_view_mut() {
                v.ui.columns_open = false;
            }
        });
    for (key, label) in optional_columns() {
        let visible = !view.ui.table.is_column_hidden(key);
        menu = menu.item(
            MenuItem::new(label)
                .checked(visible)
                .on_select(move |s: &mut State| {
                    if let Some(v) = s.active_sftp_view_mut() {
                        v.ui.table.set_column_hidden(key, visible);
                    }
                }),
        );
    }
    let mut bulk = row().key("columns-bulk").w_full().gap(6.).px(6.).py(4.);
    for (label, hide) in [
        (t("全选", "Show all"), false),
        (t("全不选", "Hide all"), true),
    ] {
        bulk = bulk.child(
            rune_kit::Button::new(label)
                .variant(rune_kit::ButtonVariant::Outline)
                .disabled(
                    optional_columns()
                        .iter()
                        .all(|(key, _)| view.ui.table.is_column_hidden(key) == hide),
                )
                .on_press(move |s: &mut State| {
                    if let Some(v) = s.active_sftp_view_mut() {
                        for (id, _) in optional_columns() {
                            v.ui.table.set_column_hidden(id, hide);
                        }
                    }
                })
                .build(kit)
                .w(76.)
                .h(theme::TOOL),
        );
    }
    menu.separator().custom(bulk).build_overlay(kit, layers);
}

fn columns_button(view: &SftpTabState, kit: &Kit, tab: &str) -> El {
    let button = toolbar::tool(
        t("列显示设置", "Choose columns"),
        &icons::SETTINGS,
        view.ui.columns_open,
    );
    Menu::new(settings(tab))
        .open(view.ui.columns_open)
        .trigger(
            button
                .on_press(|s: &mut State| {
                    if let Some(v) = s.active_sftp_view_mut() {
                        v.ui.menu = None;
                        v.ui.overflow = None;
                        v.ui.columns_open = !v.ui.columns_open;
                    }
                })
                .build(kit),
        )
        .build_trigger(kit)
}

fn columns_heading(
    view: &SftpTabState,
    kit: &Kit,
    tab: &str,
    id: &str,
    items: &Rc<Vec<RemoteEntry>>,
) -> El {
    if id == "actions" {
        return columns_button(view, kit, tab);
    }
    if id == "check" {
        let selected = items
            .iter()
            .filter(|e| view.browser.is_selected(&e.full_path))
            .count();
        let all = !items.is_empty() && selected == items.len();
        let entries = Rc::clone(items);
        return Checkbox::new(all)
            .indeterminate(selected != 0 && !all)
            .label(t("全选可见文件", "Select all visible files"))
            .hide_label()
            .on_toggle(move |s: &mut State| {
                if let Some(v) = s.active_sftp_view_mut() {
                    for entry in entries.iter() {
                        if v.browser.is_selected(&entry.full_path) == all {
                            v.browser.toggle_selected(&entry.full_path);
                        }
                    }
                }
            })
            .build(kit);
    }
    let label = match id {
        "name" => t("文件名", "Name"),
        "size" => t("大小", "Size"),
        "mode" => t("权限", "Permissions"),
        "mtime" => t("修改时间", "Modified"),
        _ => "",
    };
    let mut header = row()
        .w_full()
        .items_center()
        .gap(4.)
        .child(icon(&icons::GRIP, 12.).color(theme::quiet()))
        .child(
            text(label)
                .font(kit.ty.ui_medium)
                .color(theme::ink())
                .min_w(0.)
                .shrink()
                .truncate()
                .help_when_truncated(label),
        );
    if !view.ui.table.sort().is_some_and(|(key, _)| key == id) {
        header = header
            .child(el().grow(1.))
            .child(icon(&icons::SORT, 12.).color(theme::quiet()));
    }
    header
}

fn data_cell(view: &SftpTabState, kit: &Kit, tab: &str, entry: &RemoteEntry, id: &str) -> Cell {
    match id {
        "check" => {
            let path = entry.full_path.clone();
            Cell::el(
                Checkbox::new(view.browser.is_selected(&path))
                    .label(format!("{} {}", t("选择", "Select"), entry.name))
                    .hide_label()
                    .on_toggle(move |s: &mut State| {
                        if let Some(v) = s.active_sftp_view_mut() {
                            v.browser.toggle_selected(&path);
                        }
                    })
                    .build(kit),
            )
        }
        "name" => Cell::el(
            row()
                .w_full()
                .items_center()
                .gap(5.)
                .child(if entry.is_dir {
                    folder(false)
                } else {
                    document_icon(&entry.name)
                })
                .child(
                    text(entry.name.clone())
                        .font(kit.ty.ui)
                        .color(theme::ink())
                        .truncate()
                        .min_w(0.)
                        .shrink()
                        .help_when_truncated(entry.name.clone()),
                ),
        ),
        "size" => Cell::text(if entry.is_dir {
            "—".into()
        } else {
            format_size(entry.size)
        }),
        "mode" => Cell::text(mode_string(entry.mode)).mono(),
        "mtime" => Cell::text(if entry.modified == 0 {
            "—".into()
        } else {
            format_mtime(entry.modified)
        }),
        "actions" => Cell::el(more(view, kit, tab, entry).group_opacity(
            if view.ui.menu.as_ref() == Some(&entry.full_path) {
                1.
            } else {
                0.
            },
            1.,
        )),
        _ => Cell::text(""),
    }
}

pub(super) fn table(state: &State, view: &SftpTabState, kit: &Kit, tab: &str) -> El {
    let mut kit = kit.clone();
    kit.c.bg_base = Color::srgb(0x282b2e);
    kit.metrics.checkbox = Some(CheckboxColors {
        size: 15.,
        radius: 4.,
        fill: theme::green(),
        mark: Color::WHITE,
        unchecked_border: Some(Color::srgb(0x767b80)),
        ..CheckboxColors::kit(&kit)
    });
    let query = if view.ui.searching {
        view.ui.search.text.trim().to_lowercase()
    } else {
        String::new()
    };
    let mut entries = view
        .entries
        .iter()
        .filter(|e| view.visible(e, &query))
        .cloned()
        .collect::<Vec<_>>();
    if let Some((column, sort)) = view.ui.table.sort() {
        entries.sort_by(|a, b| {
            sort.apply(match column {
                "size" => a.size.cmp(&b.size),
                "mode" => a.mode.cmp(&b.mode),
                "mtime" => a.modified.cmp(&b.modified),
                _ => a.name.cmp(&b.name),
            })
        });
    }
    let rows = Rc::new(entries);
    let keys = rows.clone();
    let cells = rows.clone();
    let head = rows.clone();
    let count = rows.len();
    let mut style = TableStyle::from_kit(&kit);
    const HEADER: f32 = 36.;
    style.row_height = 32.;
    style.header_height = HEADER;
    style.cell_pad = 7.;
    style.font = kit.ty.ui;
    style.mono = theme::ui(11., 400.).mono();
    style.rule = edge();
    style.selected = theme::selected();
    let cell_kit = kit.clone();
    let head_kit = kit.clone();
    let owner = tab.to_owned();
    let header_owner = owner.clone();
    let lookup = owner.clone();
    let edit = owner.clone();
    let actions = owner.clone();
    let table = Table::new_opt(
        move |s: &State| s.sftp_views.get(&lookup).map(|v| &v.ui.table),
        move |s: &mut State| s.sftp_views.get_mut(&edit).map(|v| &mut v.ui.table),
        move |_| count,
        move |_, i| Cow::Owned(keys[i].full_path.clone()),
    )
    .key(format!("remote-table-{tab}"))
    .name(t("远程文件列表", "Remote files"))
    .column(
        TableColumn::new("check", t("选择", "Select"))
            .width(34.)
            .min(34.)
            .resizable(false),
    )
    .column(
        TableColumn::new("name", t("文件名", "Name"))
            .flex(1.)
            .min(126.)
            .sortable(),
    )
    .column(
        TableColumn::new("size", t("大小", "Size"))
            .width(88.)
            .min(80.)
            .sortable(),
    )
    .column(
        TableColumn::new("mode", t("权限", "Permissions"))
            .width(if is_en() { 124. } else { 100. })
            .min(92.)
            .sortable(),
    )
    .column(
        TableColumn::new("mtime", t("修改时间", "Modified"))
            .width(135.)
            .min(120.)
            .sortable(),
    )
    .column(
        TableColumn::new("actions", t("操作", "Actions"))
            .width(40.)
            .min(40.)
            .resizable(false),
    )
    .style(style)
    .scroll_wide(true)
    .frozen_trailing_columns(1)
    .zebra(false)
    .header_cell(move |s, id, _| {
        s.sftp_views
            .get(&header_owner)
            .map(|v| columns_heading(v, &head_kit, &header_owner, id, &head))
    })
    .cell(move |s, i, id| {
        let Some(view) = s.sftp_views.get(&owner) else {
            return Cell::text("");
        };
        data_cell(view, &cell_kit, &owner, &cells[i], id)
    })
    .row(move |_, i, row| {
        let path = rows[i].full_path.clone();
        row.hover_group()
            .child(theme::rule().fill(Color::srgb(0x34383b)))
            .on_secondary_press(move |s: &mut State, p, _| {
                if let Some(v) = s.active_sftp_view_mut() {
                    v.ui.menu_position = Some((p.x, p.y));
                    v.ui.menu = Some(path.clone());
                    v.ui.selected = Some(path.clone());
                }
            })
    })
    .on_open(move |s, path, _| {
        if s.selected.as_ref() != Some(&actions) {
            return;
        }
        if let Some(entry) = s
            .active_sftp_view()
            .and_then(|v| v.entries.iter().find(|e| e.full_path == path))
        {
            s.files_open(path, entry.is_dir, false);
        }
    })
    .on_reorder(|_, _, _, _| {})
    .build(state, &kit)
    .w_full()
    .h_full()
    .min_h(0.);
    col()
        .key("files-list")
        .w_full()
        .grow(1.)
        .min_h(0.)
        .clip_rounded(4.)
        .fill(Color::srgb(0x16181a))
        .border(1., edge())
        .child(table)
        .children((count == 0).then(|| {
            el().pin(Some(0.), Some(HEADER), Some(0.), Some(0.))
                .center()
                .child(
                    text(if query.is_empty() {
                        t("暂无文件", "No files")
                    } else {
                        t("没有匹配的文件", "No matching files")
                    })
                    .font(kit.ty.ui)
                    .color(theme::quiet()),
                )
        }))
}
