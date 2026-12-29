use super::*;
use rune_kit::{
    Cell, Checkbox, CheckboxColors, ControlSize, Switch, Table, TableColumn, TableStyle,
};
use std::borrow::Cow;

const CHECK: f32 = 43.8;
const STAR: f32 = 44.;
const SYSTEM: f32 = 80.;
const LATENCY: f32 = 85.6;
const OPERATIONS: f32 = 201.;

fn checkbox(
    kit: &Kit,
    label: String,
    checked: bool,
    mixed: bool,
    f: impl Fn(&mut State) + 'static,
) -> El {
    Checkbox::new(checked)
        .indeterminate(mixed)
        .label(label)
        .hide_label()
        .on_toggle(f)
        .build(kit)
}
pub(super) fn operation_heading(state: &State, kit: &Kit, inset: f32) -> El {
    row()
        .w_full()
        .items_center()
        .gap(6.)
        .px(inset)
        .child(text("操作").font(kit.ty.ui_medium).color(kit.c.text_muted))
        .child(el().grow(1.))
        .child(trigger(
            state,
            kit,
            Popup::Columns,
            compact_icon("设置显示列", &icons::SETTINGS, 12.8)
                .variant(IconButtonVariant::Outline)
                .skin_with(|s| s.icon(quiet()).ring(Some((HAIRLINE, line()))))
                .side(22.4)
                .build(kit),
        ))
}

fn heading(state: &State, id: &str, kit: &Kit, rows: &Rc<Vec<SessionItem>>) -> El {
    let mut cell = row()
        .w_full()
        .items_center()
        .gap(if id == "latency" { 7.6 } else { 9.6 })
        .px(12.);
    if id == "check" {
        let count = rows
            .iter()
            .filter(|r| state.manager.checked.contains(&r.id))
            .count();
        let all = count > 0 && count == rows.len();
        let entries = Rc::clone(rows);
        return cell.center().child(
            checkbox(
                kit,
                "全选当前列表".into(),
                all,
                count > 0 && !all,
                move |s| {
                    s.connection_table.reset_selection();
                    for entry in entries.iter() {
                        if all {
                            s.manager.checked.remove(&entry.id);
                        } else {
                            s.manager.checked.insert(entry.id.clone());
                        }
                    }
                },
            )
            .key("table-check-all"),
        );
    }
    if id == "operation" {
        return operation_heading(state, kit, 12.8);
    }
    if matches!(id, "display" | "login" | "note") {
        cell = cell.gap(6.).px(9.);
    }
    cell = cell.child(
        el().size(14., 16.)
            .radius(3.)
            .fill(Color::BLACK)
            .center()
            .a11y_hidden()
            .child(icon(&icons::GRIP, 13.).color(Color::srgb(0x999999))),
    );
    let label = match id {
        "system" => "系统",
        "latency" => "延迟",
        "name" => "名称",
        "address" => "地址",
        "info" => "信息",
        "login" => "用户名",
        "display" => "显示模式",
        "note" => "备注",
        _ => "",
    };
    if !label.is_empty() {
        cell = cell.child(
            text(label)
                .font(kit.ty.ui_medium)
                .color(kit.c.text_muted)
                .shrink()
                .truncate(),
        );
    }
    if id == "info" {
        cell = cell.child(
            Switch::new(state.manager.expanded_details)
                .label("显示详细信息")
                .hide_label()
                .flat()
                .control_size(ControlSize::Small)
                .track_on_color(green())
                .on_toggle(State::toggle_details)
                .build(kit),
        );
    }
    if matches!(id, "name" | "address" | "note" | "display" | "login")
        && !state
            .connection_table
            .sort()
            .is_some_and(|(key, _)| key == id)
    {
        cell = cell.child(el().grow(1.)).child(
            icon(&icons::SORT, 14.)
                .color(Color::srgb(0x747474))
                .a11y_hidden(),
        );
    }
    cell
}

fn system_badge(item: &SessionItem, details: Option<&SessionAuxState>) -> El {
    let (image, title) = match item.kind {
        SessionKind::Ssh => (&icons::SERVER, "SSH"),
        SessionKind::Local => (&icons::TERMINAL, "本地终端"),
        SessionKind::Telnet => (&icons::NETWORK, "Telnet"),
        SessionKind::Serial => (&icons::SERIAL, "串口"),
        SessionKind::Rdp => (&icons::MONITOR, "RDP"),
        SessionKind::Vnc => (&icons::MONITOR, "VNC"),
    };
    let title = details.and_then(|d| d.system.as_deref()).unwrap_or(title);
    el().size(35., 35.)
        .radius(5.)
        .center()
        .border(HAIRLINE, line())
        .help(title)
        .label(title)
        .child(
            platform::badge(title).unwrap_or_else(|| icon(image, 21.).color(Color::srgb(0xd5d5d5))),
        )
}

const TAG_PAD: f32 = 7.;
const TAG_GAP: f32 = 8.;
const TAG_INSET: f32 = 11.2;

fn tag_font() -> TextStyle {
    ui(10., 400.).lh(15.).tracking(-0.08)
}

fn info_tag(label: &str, width: f32) -> El {
    row()
        .size(width, 19.2)
        .px(TAG_PAD)
        .radius(4.)
        .items_center()
        .fill(Color::srgb(0x1d1d1d))
        .border(HAIRLINE, Color::srgb(0x404040))
        .child(
            text(label)
                .font(tag_font())
                .color(Color::srgb(0xdadada))
                .truncate()
                .shrink()
                .min_w(0.),
        )
}

fn detail_tags(state: &State, item: &SessionItem, aux: Option<&SessionAuxState>) -> El {
    let mut entries = Vec::with_capacity(6);
    if state.manager.expanded_details {
        if let Some(s) = state.store.borrow().get(&item.id) {
            if !state.manager.hide_addresses && !s.user.is_empty() {
                entries.push(s.user.clone());
            }
            entries.push(format!("端口 {}", s.port));
        }
    }
    if let Some(aux) = aux {
        if let Some(os) = &aux.system {
            entries.push(os.split_whitespace().next().unwrap_or(os).to_string());
        }
        if let Some(n) = aux.cores.filter(|n| *n > 0) {
            entries.push(format!("{n} 核"));
        }
        if let Some((_, total)) = aux.resource_memory.filter(|(_, n)| *n > 0) {
            entries.push(format!("{} 内存", memory_size(total)));
        }
        if let Some(n) = aux.storage.filter(|v| *v > 0) {
            entries.push(format!("{} 硬盘", memory_size(n / 1024)));
        }
    } else if state.session_open(&item.id) {
        entries.push("已连接".into());
    }
    // A flexible information column can end underneath the sticky action cell.
    // Fit complete tags, reserving space for a count with the remaining text.
    let mut tags = row()
        .key(format!("system-tags-{}", item.id))
        .w_full()
        .gap(TAG_GAP)
        .items_center()
        .pl(TAG_INSET)
        .offset(0., -HAIRLINE)
        .clip_soft(0.);
    let available = state
        .connection_table
        .laid_out_width("info")
        .or_else(|| state.connection_table.column_width("info"))
        .unwrap_or(115.);
    let mut space = (available - TAG_INSET - 8.).max(0.);
    let measure = |value: &str| {
        (rune::text::measure(value, &[], tag_font(), None).0 + TAG_PAD * 2.)
            .ceil()
            .min(96.)
    };
    for (index, label) in entries.iter().enumerate() {
        let more = format!("+{}", entries.len() - index);
        let width = measure(label);
        let reserve = if index + 1 < entries.len() {
            TAG_GAP + measure(&more)
        } else {
            0.
        };
        if space < width + reserve {
            let hidden = entries[index..].join(" · ");
            tags = tags.child(
                info_tag(&more, measure(&more).min(space))
                    .key(format!("more-tags-{}", item.id))
                    .label(&hidden)
                    .help(&hidden),
            );
            break;
        }
        tags = tags.child(info_tag(label, width).help(label));
        space -= width + TAG_GAP;
    }
    tags
}

fn memory_size(kib: u64) -> String {
    if kib < 1_048_576 {
        format!("{}M", kib / 1024)
    } else {
        format!("{}G", kib / 1_048_576)
    }
}

fn actions(state: &State, kit: &Kit, item: &SessionItem, compact: bool) -> El {
    let launch = item.id.clone();
    let edit = item.id.clone();
    let action_title = if state.session_open(&item.id) {
        "打开"
    } else {
        "连接"
    };
    let connect = action(action_title)
        .label_with(move |_, ink| {
            text(action_title)
                .font(ui(12., 590.).lh(18.))
                .color(ink)
                .offset(0., -HAIRLINE)
        })
        .on_press(move |s: &mut State| s.open_saved(&launch))
        .build(kit)
        .key(format!("connect-{}", item.id))
        .px(4.)
        .size(ACTION_WIDTH, ACTION_HEIGHT);
    let editor = Button::new("编辑")
        .label_with(|_, ink| {
            text("编 辑")
                .font(ui(12., 450.).lh(18.))
                .color(ink)
                .offset(2.8, -HAIRLINE)
        })
        .variant(ButtonVariant::Ghost)
        .disabled(item.id.starts_with("system:"))
        .on_press(move |s: &mut State| s.edit_connection(edit.clone()))
        .build(kit)
        .key(format!("edit-{}", item.id))
        .size(44., ACTION_HEIGHT)
        .px(3.);
    let more_button = if compact {
        icon_button("更多操作", &icons::MORE).side(28.).build(kit)
    } else {
        Button::new("更多")
            .variant(ButtonVariant::Ghost)
            .trailing(icon(&icons::MORE, 12.).color(quiet()))
            .build(kit)
            .size(46., ACTION_HEIGHT)
            .offset(1.2, -HAIRLINE)
            .gap(1.)
            .px(2.)
    };
    let more = trigger(state, kit, Popup::Session(item.id.clone()), more_button);
    row()
        .w_full()
        .h(ROW)
        .pb(HAIRLINE)
        .items_center()
        .pr(if compact { 4. } else { 10.8 })
        .gap(if compact { 4. } else { 8. })
        .child(
            el().pin(Some(0.), Some(1.6), None, Some(1.6))
                .w(HAIRLINE)
                .fill(Color::srgb(0x191919))
                .a11y_hidden(),
        )
        .child(el().grow(1.))
        .child(connect)
        .children((!compact).then_some(editor))
        .child(more)
}

fn address(item: &SessionItem, kit: &Kit, private: bool) -> El {
    let mut cell = row().w_full().px(12.).gap(4.).items_center();
    if private {
        return cell.child(text("••••••••").font(kit.ty.ui).color(quiet()));
    }
    let value = item.address.clone();
    cell = cell.child(
        text(value.clone())
            .font(kit.ty.ui_medium)
            .color(ink())
            .min_w(0.)
            .shrink()
            .truncate()
            .help(&item.detail),
    );
    if !matches!(item.kind, SessionKind::Local) {
        cell = cell.child(
            icon_button("复制地址", &glyphs::COPY)
                .side(18.)
                .skin_with(|s| s.icon(green()))
                .on_press(move |_: &mut State, tx: &mut Tx| tx.copy(value.clone()))
                .build(kit)
                .key(format!("copy-{}", item.id)),
        );
    }
    cell
}

fn cell(state: &State, kit: &Kit, item: &SessionItem, id: &str, compact: bool) -> Cell {
    let aux = state.session_aux.get(&item.id);
    let centered = || row().w_full().center();
    match id {
        "check" => {
            let key = item.id.clone();
            let checked = state.manager.checked.contains(&key);
            Cell::el(centered().child(checkbox(
                kit,
                format!("选择 {}", item.name),
                checked,
                false,
                move |s| {
                    s.connection_table.reset_selection();
                    if !s.manager.checked.remove(&key) {
                        s.manager.checked.insert(key.clone());
                    }
                },
            )))
        }
        "favorite" => {
            let key = item.id.clone();
            let on = state.store.borrow().is_session_favorite(&key);
            let glyph = if on {
                &glyphs::STAR_FILLED
            } else {
                &glyphs::STAR
            };
            let control = icon_button(if on { "取消收藏" } else { "收藏" }, glyph)
                .control_size(ControlSize::ExtraLarge)
                .disabled(item.id.starts_with("system:"))
                .skin_with(move |s| s.icon(if on { Color::srgb(0xf5ba42) } else { quiet() }))
                .on_press(move |s: &mut State| s.toggle_favorite(key.clone()))
                .build(kit);
            Cell::el(centered().child(control.offset(-HAIRLINE, -HAIRLINE)))
        }
        "system" => Cell::el(centered().child(system_badge(item, aux).offset(-1.2, 0.))),
        "latency" => {
            let mut cell = row().w_full().items_center().pl(18.4).gap(5.);
            if let Some(ms) = aux.and_then(|data| data.round_trip_ms) {
                let tint = match ms {
                    0..=100 => 0x65b82b,
                    101..=250 => 0xe6a224,
                    _ => 0xe45d55,
                };
                cell = cell
                    .help("本次 SSH 连接建立后的往返时间")
                    .child(icon(&glyphs::CLOCK, 14.).color(Color::srgb(tint)))
                    .child(
                        text(format!("{ms} ms"))
                            .font(ui(12., 400.).lh(18.))
                            .color(ink()),
                    );
            } else {
                cell = cell.child(
                    icon(&icons::DISCONNECTED, 12.)
                        .color(Color::srgb(0x868686))
                        .help("暂无延迟采样"),
                );
            }
            Cell::el(cell)
        }
        "name" => Cell::el(
            row().w_full().pl(12.).pr(2.).child(
                text(&item.name)
                    .font(kit.ty.ui_medium)
                    .color(ink())
                    .min_w(0.)
                    .shrink()
                    .truncate()
                    .help_when_truncated(item.name.clone()),
            ),
        ),
        "address" => Cell::el(address(item, kit, state.manager.hide_addresses)),
        "login" | "note" | "display" => {
            let label = if id == "display" {
                item.display_mode
            } else if state.manager.hide_addresses {
                "••••"
            } else if id == "login" {
                item.login.as_str()
            } else {
                item.note.as_str()
            };
            Cell::el(
                row().w_full().px(12.).child(
                    text(label)
                        .font(kit.ty.ui_medium)
                        .color(ink())
                        .min_w(0.)
                        .shrink()
                        .truncate()
                        .help_when_truncated(label.to_string()),
                ),
            )
        }
        "info" => Cell::el(detail_tags(state, item, aux)),
        "operation" => Cell::el(actions(state, kit, item, compact)),
        _ => Cell::text(""),
    }
}

pub(super) fn connections(state: &State, kit: &Kit, rows: Rc<Vec<SessionItem>>, width: f32) -> El {
    // Capture one immutable, ordered snapshot. Virtual rows, keys and cell
    // callbacks all refer to this same snapshot for the duration of a frame.
    let count = rows.len();
    let keys = Rc::clone(&rows);
    let headings = Rc::clone(&rows);
    let context = Rc::clone(&rows);
    let descending = state
        .connection_table
        .sort()
        .filter(|(_, dir)| !dir.is_ascending())
        .map(|(key, _)| key.to_owned());
    let mut cell_kit = kit.clone();
    cell_kit.metrics.checkbox = Some(CheckboxColors {
        fill: green(),
        border: green(),
        mark: Color::WHITE,
        unchecked_border: Some(Color::srgb(0x161616)),
        size: 13.,
        radius: 4.,
        border_width: HAIRLINE,
        ..CheckboxColors::kit(kit)
    });
    cell_kit.c.bg_base = Color::srgb(0x080808);
    cell_kit.c.layer_04 = Color::srgb(0x484848);
    cell_kit.c.knob = Color::WHITE;
    cell_kit.metrics.switch = Some(rune_kit::BySize {
        small: rune_kit::SwitchMetrics {
            track_width: 28.,
            track_height: 15.,
            knob_width: 12.,
            knob_height: 12.,
            inset: 1.5,
        },
        ..rune_kit::SwitchMetrics::NS_SWITCH
    });
    let head_kit = cell_kit.clone();
    let compact = width < 655.;
    let wide = width >= 830.;
    let ssh = state.protocol_page == ProtocolPage::Ssh;
    let mut table = Table::new(
        |s: &State| &s.connection_table,
        |s: &mut State| &mut s.connection_table,
        move |_: &State| count,
        move |_: &State, i| Cow::Owned(keys[i].id.clone()),
    )
    .key("connection-table")
    .name("连接列表");
    let fixed = |id: &str, label: &str, width: f32| {
        TableColumn::new(id, label)
            .width(width)
            .min(width)
            .resizable(false)
    };
    if !compact {
        table = table
            .column(fixed("check", "选择", CHECK))
            .column(fixed("favorite", "收藏", STAR));
    }
    if ssh && width >= 710. {
        table = table.column(fixed("system", "系统", SYSTEM));
    }
    if wide && state.protocol_page != ProtocolPage::Vnc {
        table = table.column(fixed("latency", "延迟", LATENCY).sortable());
    }
    let name_column = TableColumn::new("name", "名称").min(100.).sortable();
    let address_column = TableColumn::new("address", "地址").min(120.).sortable();
    if wide && ssh && !state.connection_table.is_column_hidden("info") {
        table = table
            .column(name_column.width(150.))
            .column(address_column.width(150.));
        let info = TableColumn::new("info", "信息").min(115.);
        if width >= 1130. && !state.connection_table.is_column_hidden("note") {
            table = table.column(info.width(280.)).column(
                TableColumn::new("note", "备注")
                    .flex(1.)
                    .min(92.)
                    .sortable(),
            );
        } else {
            table = table.column(info.flex(1.));
        }
    } else {
        table = table
            .column(name_column.flex(1.))
            .column(address_column.flex(1.1));
        if !ssh && wide && matches!(state.protocol_page, ProtocolPage::Rdp | ProtocolPage::Vnc) {
            table = table.column(
                TableColumn::new("login", "用户名")
                    .min(105.)
                    .flex(0.8)
                    .sortable(),
            );
        }
        if state.protocol_page == ProtocolPage::Vnc && width >= 775. {
            table = table.column(
                TableColumn::new("display", "显示模式")
                    .min(116.)
                    .flex(0.88)
                    .sortable(),
            );
        }
        if wide {
            table = table.column(
                TableColumn::new("note", "备注")
                    .min(90.)
                    .flex(0.75)
                    .sortable(),
            );
        }
    }
    let style = TableStyle {
        row_height: ROW,
        header_height: HEADER + HAIRLINE,
        cell_pad: 0.,
        font: kit.ty.ui_medium,
        header_font: kit.ty.ui_medium,
        header_text: kit.c.text_muted,
        rule: Color::srgb(0x1f1f1f),
        selected: selected(),
        stripe: Color::BLACK,
        ..TableStyle::from_kit(kit)
    };
    let table = table
        .column(fixed(
            "operation",
            "操作",
            if compact { 98. } else { OPERATIONS },
        ))
        .header_cell(move |s, id, _| Some(heading(s, id, &head_kit, &headings)))
        .cell(move |s, i, id| cell(s, &cell_kit, &rows[i], id, compact))
        .row(move |_, i, row| {
            let id = context[i].id.clone();
            row.child(rule())
                .on_secondary_press(move |s: &mut State, p, _| {
                    if !s.connection_table.is_selected(&id) {
                        s.connection_table.select(id.clone());
                    }
                    s.table_menu(Popup::Session(id.clone()), p.x, p.y);
                })
        })
        .on_header_secondary_press(|s, _, p, _| s.table_menu(Popup::Columns, p.x, p.y))
        .on_sort(move |s, column, dir, _| {
            if dir.is_ascending() && descending.as_deref() == Some(column) {
                s.connection_table.clear_sort();
            }
        })
        .on_open(|s: &mut State, id, _| s.open_saved(id))
        .on_select(|s, _, _| s.sync_selection())
        .on_reorder(|s, _, _, _| s.persist_columns())
        .on_column_resize_end(|s, _, _| s.persist_columns())
        .fit_on_double_click(true)
        .style(style)
        .zebra(false)
        .scroll_wide(true)
        .frozen_columns(usize::from(
            !compact && !state.connection_table.is_column_hidden("check"),
        ))
        .frozen_trailing_columns(1)
        .build(state, &kit_for_table(kit))
        .w_full()
        .h_full()
        .min_h(0.);
    let mut frame = col()
        .key("connection-table-frame")
        .w_full()
        .grow(1.)
        .min_h(0.)
        .clip_corners([6., 6., 0., 0.])
        .fill(Color::BLACK)
        .child(table)
        .child(
            el().pin(Some(0.), Some(HEADER), Some(0.), None)
                .h(HAIRLINE)
                .fill(Color::srgb(0x2d2d2d))
                .a11y_hidden(),
        );
    if count == 0 {
        let message = if state.address_draft().is_some() {
            "按 Enter 将地址填入新连接"
        } else if !state.session_search.text.trim().is_empty() {
            "没有匹配的连接"
        } else {
            match state.browse_scope {
                BrowseScope::Favorites => "暂无收藏连接",
                BrowseScope::Recent => "暂无最近连接",
                BrowseScope::Frequent => "近十天暂无重复使用的连接",
                BrowseScope::Group(_) => "当前分组暂无连接",
                _ => state.protocol_page.empty_title(),
            }
        };
        frame = frame.child(
            col()
                .key("connection-table-empty")
                .pin(Some(0.), Some(HEADER), Some(0.), Some(0.))
                .center()
                .gap(12.)
                .child(icon(&icons::SERVER, 36.).color(kit.c.text_faint))
                .child(text(message).font(kit.ty.ui).color(kit.c.text_muted))
                .children((state.protocol_page != ProtocolPage::Forward).then(|| {
                    action(state.protocol_page.new_label())
                        .on_press(State::new_from_search)
                        .build(kit)
                })),
        );
    }
    frame.child(
        el().pin(Some(0.), Some(0.), Some(0.), Some(-1.))
            .corners([6., 6., 0., 0.])
            .border(HAIRLINE, line())
            .a11y_hidden(),
    )
}

fn kit_for_table(kit: &Kit) -> Kit {
    let mut k = kit.clone();
    k.c.bg_base = Color::srgb(0x080808);
    k
}
