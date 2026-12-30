use super::*;
use rune::ScrollSpec;
use rune_kit::{Dialog, ListRow, ScrollBar, SegmentedControl};
use std::borrow::Cow;

const ROW_H: f32 = 46.;
const FILTERS: [Filter; 5] = [
    Filter::All,
    Filter::Connections,
    Filter::Groups,
    Filter::Commands,
    Filter::Settings,
];

fn search_hint(en: bool, width: f32, panel_width: f32) -> &'static str {
    match (en, width, panel_width) {
        (true, _, w) if w < 510. => "Search…",
        (true, _, _) => "Search connections, groups, commands and settings",
        (false, w, _) if w < 430. => "搜索…",
        _ => "搜索连接、分组、快捷命令和设置",
    }
}

fn reset_cursor(s: &mut State, tx: &mut Tx) {
    s.manager.search.index = 0;
    tx.scroll_to_y("global-results", 0.);
}

fn change_category(s: &mut State, tx: &mut Tx, i: usize) {
    if let Some(category) = FILTERS.get(i) {
        s.manager.search.filter = *category;
    }
    reset_cursor(s, tx);
    tx.focus_in("global-query", "input", false);
}

fn hit(kit: &Kit, rows: Rc<Vec<ResultRow>>, index: usize, selected_index: usize) -> El {
    let item = &rows[index];
    let row_key = format!("search-hit-{index}");
    let active = selected_index == index;
    let title = item.title.clone();
    let detail = item.detail.clone();
    let title_font = kit.ty.ui_medium;
    let detail_font = ui(11., 400.).lh(16.);
    let tint = if active {
        Color::srgb(0x65d795)
    } else if item.category == Filter::Commands {
        Color::srgb(0xe1b565)
    } else {
        Color::srgb(0xbcbcbc)
    };
    ListRow::new(&item.title)
        .key(row_key)
        .selected(active)
        .leading(
            el().size(26., 26.)
                .center()
                .radius(5.)
                .fill(Color::WHITE.alpha(0.06))
                .child(icon(item.glyph, 15.).color(tint)),
        )
        .title_with(move |_, _| {
            col()
                .min_w(0.)
                .w_full()
                .gap(1.)
                .child(
                    text(title)
                        .font(title_font)
                        .color(ink())
                        .w_full()
                        .truncate(),
                )
                .child(
                    text(detail)
                        .font(detail_font)
                        .color(quiet())
                        .w_full()
                        .truncate(),
                )
        })
        .trailing_accessory(text(item.label).font(kit.ty.ui).color(tint))
        .on_press(move |s: &mut State, tx: &mut Tx| s.choose_search(&rows[index].choice, tx))
        .build(kit)
        .h(ROW_H)
        .py(4.)
        .radius(5.)
}

pub(in crate::rune_ui::manager) fn overlay(
    state: &State,
    kit: &Kit,
    (width, height): (f32, f32),
    layers: &mut Vec<El>,
) -> bool {
    let search = &state.manager.search;
    if !search.open {
        return false;
    }
    let rows = Rc::new(results(state));
    let keys = Rc::clone(&rows);
    let len = rows.len();
    let current = search.index.min(len.saturating_sub(1));
    let category = FILTERS
        .iter()
        .position(|c| *c == search.filter)
        .unwrap_or(0);
    let small = height < 467. || width < 510.;
    let margin = if height < 600. { TITLEBAR } else { 18. };
    let panel_width = (width - 2. * margin).min(592.);
    let visible = ((height - 2. * margin - if small { 106. } else { 142. }) / ROW_H)
        .floor()
        .clamp(1., 8.) as usize;
    let field = TextInput::new(&search.query)
        .label(t("全局搜索", "Global search"))
        .plain()
        .height(38.)
        .width(None)
        .leading_icon(&glyphs::SEARCH)
        .leading_icon_size(17.)
        .text_style(kit.ty.body)
        .placeholder(search_hint(is_en(), width, panel_width))
        .clear_button()
        .on_edit(|s: &mut State| &mut s.manager.search.query)
        .on_change(reset_cursor)
        .on_key_preview(move |s: &mut State, e, tx| {
            let picked = match e.key {
                Key::Enter => {
                    if let Some(row) = keys.get(current) {
                        s.choose_search(&row.choice, tx);
                    }
                    return true;
                }
                Key::Escape => {
                    s.close_search();
                    return true;
                }
                Key::Tab => {
                    let shift = if e.mods.shift { FILTERS.len() - 1 } else { 1 };
                    change_category(s, tx, (category + shift) % FILTERS.len());
                    return true;
                }
                Key::Up if len != 0 => (current + len - 1) % len,
                Key::Down if len != 0 => (current + 1) % len,
                Key::PageUp => current.saturating_sub(visible),
                Key::PageDown => (current + visible).min(len.saturating_sub(1)),
                _ => return false,
            };
            s.manager.search.index = picked;
            tx.scroll_to_y(
                "global-results",
                picked.saturating_sub(visible / 2) as f32 * ROW_H,
            );
            true
        })
        .build(kit)
        .key("global-query");
    let labels = [
        t("全部", "All"),
        t("连接", "Connections"),
        t("分组", "Groups"),
        t(
            if width < 425. {
                "命令"
            } else {
                "快捷命令"
            },
            "Commands",
        ),
        t("设置", "Settings"),
    ];
    // Measure with a fixed width first. Fill mode cannot know the available space.
    let mut tabs = SegmentedControl::new(&labels, Some(category))
        .flat()
        .width(Some((panel_width - 24.).max(1.)));
    if is_en() && !tabs.labels_fit(kit) {
        tabs = tabs
            .icons(&[
                Some(&glyphs::SEARCH),
                Some(&icons::SERVER),
                Some(&glyphs::FOLDER),
                Some(&icons::BOOK),
                Some(&icons::SETTINGS),
            ])
            .icon_only(true);
    }
    let tabs = tabs
        .key("search-categories")
        .label(t("结果类型", "Result type"))
        .width(None)
        .segment_active_tint(category, selected(), ink())
        .on_pick(|s: &mut State, i, tx| change_category(s, tx, i))
        .build(kit)
        .h(28.);
    let mut row_kit = kit.clone();
    row_kit.c.pressed = selected();
    let results = if len == 0 {
        col()
            .key("no-search-results")
            .w_full()
            .h(ROW_H * visible.min(3) as f32)
            .center()
            .gap(6.)
            .child(icon(&glyphs::SEARCH, 22.).color(quiet()))
            .child(
                text(t("没有匹配的结果", "No results found"))
                    .font(kit.ty.ui)
                    .color(quiet()),
            )
    } else {
        col()
            .key("global-results")
            .w_full()
            .h(ROW_H * visible.min(len) as f32)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(col().key("global-rows").pr(6.).w_full().virtual_rows(
                len,
                ROW_H,
                |_: &State, i| Cow::Owned(format!("hit-{i}")),
                move |_: &State, i| hit(&row_kit, Rc::clone(&rows), i, current),
            ))
            .scroll_bar_styled(scroll_style(kit))
    };
    let summary = row()
        .w_full()
        .gap(10.)
        .h(28.)
        .px(6.)
        .items_center()
        .child(
            text(if is_en() {
                format!("{len} {}", if len == 1 { "result" } else { "results" })
            } else {
                format!("{len} 项")
            })
            .font(kit.ty.ui)
            .color(quiet()),
        )
        .child(el().grow(1.))
        .child(
            text(t(
                "↑ ↓ 选择     Tab 分类     Enter 打开",
                "↑ ↓ Select    Tab Filter    Enter Open",
            ))
            .font(kit.ty.ui)
            .color(quiet()),
        );
    let body = col()
        .w_full()
        .gap(8.)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(6.)
                .child(el().grow(1.).min_w(0.).child(field))
                .child(
                    Button::new("Esc")
                        .variant(ButtonVariant::Outline)
                        .on_press(State::close_search)
                        .build(kit)
                        .size(38., 22.),
                ),
        )
        .child(tabs)
        .child(results)
        .children((!small).then_some(summary));
    let mut style = kit.clone();
    let mut metric = kit
        .metrics
        .dialog
        .unwrap_or_else(|| rune_kit::DialogMetrics::kit(kit));
    metric.padding = 10.;
    style.metrics.dialog = Some(metric);
    Dialog::new("global-search-dialog", t("全局搜索", "Global search"))
        .content_key("global-search-panel")
        .open(true)
        .width(592.)
        .fit()
        .layer_margin(margin)
        .header(false)
        .body_padded(true)
        .body_scrollable(false)
        .on_close(State::close_search)
        .child(body)
        .build(&style, layers);
    true
}

#[cfg(test)]
mod tests {
    use super::search_hint;

    #[test]
    fn hint_accounts_for_dialog_margins_in_english() {
        assert_eq!(search_hint(true, 510., 438.), "Search…");
        assert_eq!(
            search_hint(true, 800., 592.),
            "Search connections, groups, commands and settings"
        );
        assert_eq!(search_hint(false, 429., 393.), "搜索…");
        assert_eq!(
            search_hint(false, 430., 394.),
            "搜索连接、分组、快捷命令和设置"
        );
    }
}
