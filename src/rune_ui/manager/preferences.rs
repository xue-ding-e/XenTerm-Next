//! Per-profile presentation settings. Unknown keys from a newer client are
//! ignored on screen. Hiding a protocol never changes the underlying sessions.
use super::*;
use crate::config::{ConnectionCenterDisplay, ConnectionTableDisplay};
use rune_kit::{Dialog, SortableItem, SortableList, SortableState, Switch};

pub(super) const ALL: [ProtocolPage; 5] = [
    ProtocolPage::Ssh,
    ProtocolPage::Rdp,
    ProtocolPage::Telnet,
    ProtocolPage::Forward,
    ProtocolPage::Vnc,
];

impl ProtocolPage {
    pub(in crate::rune_ui) fn id(self) -> &'static str {
        match self {
            Self::Ssh => "ssh",
            Self::Rdp => "rdp",
            Self::Telnet => "telnet",
            Self::Forward => "forward",
            Self::Vnc => "vnc",
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        ALL.into_iter().find(|p| p.id() == key)
    }

    fn description(self) -> &'static str {
        match self {
            Self::Ssh => t(
                "安全终端、本地终端和串口",
                "SSH, local and serial terminals",
            ),
            Self::Rdp => t("Windows 远程桌面", "Windows Remote Desktop"),
            Self::Telnet => t("网络终端", "Network terminal"),
            Self::Forward => t("SSH 端口转发和动态代理", "SSH forwarding and dynamic proxy"),
            Self::Vnc => t("远程桌面控制", "Remote desktop control"),
        }
    }
}

#[derive(Clone)]
pub(super) struct Protocols {
    order: Vec<ProtocolPage>,
    hidden: HashSet<ProtocolPage>,
}

impl Default for Protocols {
    fn default() -> Self {
        Self {
            order: ALL.to_vec(),
            hidden: HashSet::new(),
        }
    }
}

impl Protocols {
    fn read(pref: &ConnectionCenterDisplay) -> Self {
        let mut seen = HashSet::new();
        let order = pref
            .order
            .iter()
            .filter_map(|s| ProtocolPage::from_key(s))
            .chain(ALL)
            .filter(|p| seen.insert(*p))
            .collect::<Vec<_>>();
        let mut hidden = pref
            .hidden
            .iter()
            .filter_map(|s| ProtocolPage::from_key(s))
            .collect::<HashSet<_>>();
        if hidden.len() == ALL.len() {
            hidden.remove(&order[0]);
        }
        Self { order, hidden }
    }

    fn visible(&self) -> impl Iterator<Item = ProtocolPage> + '_ {
        self.order
            .iter()
            .copied()
            .filter(|p| !self.hidden.contains(p))
    }

    fn toggle(&mut self, page: ProtocolPage) {
        if !self.hidden.remove(&page) && self.hidden.len() + 1 < self.order.len() {
            self.hidden.insert(page);
        }
    }

    fn reorder(&mut self, from: usize, to: usize) {
        if from < self.order.len() && to < self.order.len() && from != to {
            let moved = self.order.remove(from);
            self.order.insert(to, moved);
        }
    }
}

impl State {
    pub(in crate::rune_ui) fn visible_protocols(&self) -> impl Iterator<Item = ProtocolPage> + '_ {
        self.manager.protocols.visible()
    }

    pub(in crate::rune_ui) fn load_manager_display(&mut self) {
        let pref = self
            .store
            .borrow()
            .cache
            .connection_center
            .clone()
            .unwrap_or_default();
        self.manager.protocols = Protocols::read(&pref);
        self.manager.hide_addresses = pref.hide_addresses;
        self.manager.expanded_details = pref.expanded_details;
        self.manager.sidebar_width = pref
            .sidebar_width
            .filter(|n| n.is_finite())
            .map(|n| n.clamp(MIN_TREE, MAX_TREE));
        self.protocol_page = self
            .manager
            .protocols
            .visible()
            .next()
            .unwrap_or(ProtocolPage::Ssh);
        self.connection_table = self.restored_table(self.protocol_page);
    }

    pub(super) fn restored_table(&self, page: ProtocolPage) -> TableState {
        let store = self.store.borrow();
        let saved = store
            .cache
            .connection_center
            .as_ref()
            .and_then(|v| v.tables.get(page.id()));
        table_state(page, saved)
    }

    pub(in crate::rune_ui) fn save_display(
        &mut self,
        change: impl FnOnce(&mut ConnectionCenterDisplay),
    ) -> bool {
        let mut store = self.store.borrow_mut();
        let before = store.cache.connection_center.clone();
        change(
            store
                .cache
                .connection_center
                .get_or_insert_with(Default::default),
        );
        if before == store.cache.connection_center || store.save().is_ok() {
            return true;
        }
        store.cache.connection_center = before;
        false
    }

    pub(in crate::rune_ui) fn open_protocols(&mut self) {
        self.manager.popup = None;
        self.manager.protocol_draft = Some(self.manager.protocols.clone());
        self.manager.protocol_sort = SortableState::new();
        self.manager.protocol_error = false;
    }

    fn close_protocols(&mut self) {
        self.manager.protocol_draft = None;
        self.manager.protocol_sort = SortableState::new();
    }

    fn save_protocols(&mut self) {
        let Some(draft) = self.manager.protocol_draft.clone() else {
            return;
        };
        let Some(first) = draft.visible().next() else {
            return;
        };
        let ok = self.save_display(|pref| {
            pref.order = draft.order.iter().map(|p| p.id().to_owned()).collect();
            pref.hidden = draft
                .order
                .iter()
                .filter(|p| draft.hidden.contains(p))
                .map(|p| p.id().to_owned())
                .collect();
        });
        if !ok {
            self.manager.protocol_error = true;
            return;
        }
        self.close_protocols();
        self.manager.protocols = draft;
        if self.manager.protocols.hidden.contains(&self.protocol_page) {
            self.set_protocol(first);
        }
    }

    pub(super) fn persist_view(&mut self) {
        let hide = self.manager.hide_addresses;
        let details = self.manager.expanded_details;
        let width = self.manager.sidebar_width;
        if !self.save_display(|v| {
            v.hide_addresses = hide;
            v.expanded_details = details;
            v.sidebar_width = width;
        }) {
            self.manager.show_notice(t(
                "连接列表显示设置只在本次运行中生效。配置文件未能写入。",
                "Could not save the view. Changes last until exit.",
            ));
        }
    }

    pub(super) fn toggle_addresses(&mut self) {
        self.manager.hide_addresses = !self.manager.hide_addresses;
        self.persist_view();
    }
    pub(super) fn toggle_details(&mut self) {
        self.manager.expanded_details = !self.manager.expanded_details;
        self.persist_view();
    }

    pub(super) fn persist_columns(&mut self) {
        let page = self.protocol_page;
        let schema = columns(page);
        let mut display = ConnectionTableDisplay::default();
        for &key in schema {
            if !required(key) && self.connection_table.is_column_hidden(key) {
                display.hidden.push(key.into());
            }
            if let Some(w) = self
                .connection_table
                .column_width(key)
                .filter(|w| w.is_finite())
            {
                if flexible(key) {
                    display.widths.insert(key.into(), w.clamp(40., 1500.));
                }
            }
        }
        let order = self.connection_table.column_order();
        if !order.is_empty() {
            display.order = canonical_order(schema, order);
            self.connection_table
                .set_column_order(display.order.clone());
        }
        if !self.save_display(|v| {
            if display == ConnectionTableDisplay::default() {
                v.tables.remove(page.id());
            } else {
                v.tables.insert(page.id().into(), display);
            }
        }) {
            self.manager.show_notice(t(
                "未能保存列表列宽和显示设置。本次运行中仍可使用。",
                "Could not save columns. Changes last until exit.",
            ));
        }
    }

    pub(super) fn reset_columns(&mut self) {
        self.connection_table = table_state(self.protocol_page, None);
        self.manager.checked.clear();
        self.persist_columns();
    }
}

pub(super) fn columns(page: ProtocolPage) -> &'static [&'static str] {
    match page {
        ProtocolPage::Ssh => &[
            "check",
            "favorite",
            "system",
            "latency",
            "name",
            "address",
            "info",
            "note",
            "operation",
        ],
        ProtocolPage::Vnc => &[
            "check",
            "favorite",
            "name",
            "address",
            "login",
            "display",
            "note",
            "operation",
        ],
        ProtocolPage::Rdp => &[
            "check",
            "favorite",
            "latency",
            "name",
            "address",
            "login",
            "note",
            "operation",
        ],
        ProtocolPage::Telnet => &[
            "check",
            "favorite",
            "latency",
            "name",
            "address",
            "note",
            "operation",
        ],
        ProtocolPage::Forward => &["type", "name", "server", "mapping", "status", "actions"],
    }
}

pub(super) fn column_title(id: &str) -> &'static str {
    match id {
        "check" => t("多选", "Multi-select"),
        "favorite" => t("收藏", "Favorite"),
        "system" => t("系统", "System"),
        "latency" => t("延迟", "Latency"),
        "name" => t("名称", "Name"),
        "address" => t("地址", "Address"),
        "info" => t("信息", "Info"),
        "note" => t("备注", "Notes"),
        "operation" | "actions" => t("操作", "Actions"),
        "login" => t("用户名", "User"),
        "display" => t("显示模式", "Display"),
        "type" => t("类型", "Type"),
        "server" => t("服务器", "Server"),
        "mapping" => t("转发映射", "Forwarding"),
        "status" => t("状态", "Status"),
        _ => "",
    }
}

pub(super) fn column_menu(state: &State, kit: &Kit, mut menu: rune_kit::Menu) -> rune_kit::Menu {
    use rune_kit::{MenuCheckPlacement, MenuItem, Placement};
    let page = state.protocol_page;
    menu = menu
        .group_label(t("列显示设置", "Visible columns"))
        .min_width(190.)
        .max_width(202.)
        .padding(4.)
        .separator_spacing(4., 4.)
        .placement(Placement::BottomEnd)
        .check_placement(MenuCheckPlacement::Leading)
        .check_color(accent())
        .surface_fill(Color::srgb(0x303030))
        .border_color(boundary());
    for &id in columns(page) {
        if required(id) {
            continue;
        }
        let visible = !state.connection_table.is_column_hidden(id);
        menu = menu.item(MenuItem::new(column_title(id)).checked(visible).on_select(
            move |s: &mut State| {
                if s.protocol_page == page {
                    s.set_column_visible(id, !visible);
                    s.persist_columns();
                }
            },
        ));
    }
    let mut bulk = row()
        .key("connection-columns-bulk")
        .w_full()
        .px(6.)
        .py(4.)
        .items_center()
        .gap(6.);
    for (label, on) in [
        (t("全选", "Show all"), true),
        (t("全不选", "Hide all"), false),
    ] {
        let done = columns(page)
            .iter()
            .filter(|id| !required(id))
            .all(|id| state.connection_table.is_column_hidden(id) != on);
        bulk = bulk.child(
            Button::new(label)
                .variant(ButtonVariant::Outline)
                .disabled(done)
                .on_press(move |s: &mut State| {
                    if s.protocol_page == page {
                        for &id in columns(page) {
                            if !required(id) {
                                s.set_column_visible(id, on);
                            }
                        }
                        s.persist_columns();
                    }
                })
                .build(kit)
                .size(78., 24.),
        );
    }
    menu.separator().custom(bulk).item(
        MenuItem::new(t("恢复默认列", "Reset columns"))
            .icon(&icons::REFRESH)
            .on_select(|s: &mut State| {
                s.manager.popup = None;
                s.reset_columns();
            }),
    )
}

impl State {
    fn set_column_visible(&mut self, id: &str, on: bool) {
        self.connection_table.set_column_hidden(id, !on);
        if !on && id == "check" {
            self.manager.checked.clear();
        }
        if !on
            && self
                .connection_table
                .sort()
                .is_some_and(|(key, _)| key == id)
        {
            self.connection_table.clear_sort();
        }
    }
    pub(in crate::rune_ui) fn table_menu(&mut self, popup: Popup, x: f32, y: f32) {
        self.manager.menu_position = Some((x, y));
        self.manager.popup = Some(popup);
    }
}

pub(super) fn required(id: &str) -> bool {
    matches!(id, "name" | "operation" | "actions")
}
fn flexible(id: &str) -> bool {
    !matches!(
        id,
        "check" | "favorite" | "system" | "latency" | "operation" | "actions"
    )
}

fn canonical_order(schema: &[&str], preferred: &[String]) -> Vec<String> {
    let mut result = vec![];
    for key in std::iter::once("check")
        .chain(preferred.iter().map(String::as_str))
        .chain(schema.iter().copied())
    {
        if schema.contains(&key)
            && !matches!(key, "operation" | "actions")
            && !result.iter().any(|s| s == key)
        {
            result.push(key.to_owned());
        }
    }
    result.push((*schema.last().unwrap()).to_owned());
    result
}

fn table_state(page: ProtocolPage, saved: Option<&ConnectionTableDisplay>) -> TableState {
    let mut table = TableState::new().key("connection-table").multi_select(true);
    if let Some(saved) = saved {
        let schema = columns(page);
        if !saved.order.is_empty() {
            table.set_column_order(canonical_order(schema, &saved.order));
        }
        for &key in schema {
            if !required(key) && saved.hidden.iter().any(|k| k == key) {
                table.set_column_hidden(key, true);
            }
            if let Some(w) = saved.widths.get(key).filter(|w| w.is_finite()) {
                if flexible(key) {
                    table.set_column_width(key, w.clamp(40., 1500.));
                }
            }
        }
    }
    table
}

pub(super) fn overlay(
    state: &State,
    kit: &Kit,
    (width, height): (f32, f32),
    layers: &mut Vec<El>,
) -> bool {
    let Some(draft) = &state.manager.protocol_draft else {
        return false;
    };
    let mut modal_kit = kit.clone();
    let compact = height < 462.;
    let pad = if height < 350. {
        8.
    } else if compact {
        12.
    } else {
        16.
    };
    let mut metrics = kit
        .metrics
        .dialog
        .unwrap_or_else(|| rune_kit::DialogMetrics::kit(kit));
    metrics.padding = pad;
    modal_kit.metrics.dialog = Some(metrics);
    let row_height = if compact {
        // Keep every switch reachable in small windows without stealing space
        // from the caption or the action band.
        ((height - TITLEBAR * 2. - 56. - 5. * pad) / 5.)
            .floor()
            .clamp(26., 42.)
    } else {
        42.
    };
    let items = draft.order.iter().copied().map(|page| {
        let visible = !draft.hidden.contains(&page);
        let locked = visible && draft.hidden.len() == ALL.len() - 1;
        let switch = Switch::new(visible)
            .label(format!("{}{}", t("显示", "Show "), page.label()))
            .hide_label()
            .flat()
            .track_on_color(green())
            .on_toggle(move |s: &mut State| {
                if let Some(d) = s.manager.protocol_draft.as_mut() {
                    d.toggle(page);
                }
            })
            .build(kit)
            .disabled(locked)
            .key(format!("show-{}", page.id()));
        let name = text(page.label())
            .font(kit.ty.ui_medium)
            .color(if visible { ink() } else { quiet() })
            .w(if is_en() { 68. } else { 48. })
            .truncate();
        let detail = text(page.description())
            .font(kit.ty.ui)
            .color(quiet())
            .min_w(0.)
            .shrink()
            .truncate();
        SortableItem::with_handle(page.id(), page.label(), move |handle| {
            row()
                .key(format!("protocol-item-{}", page.id()))
                .w_full()
                .h(row_height)
                .items_center()
                .gap(8.)
                .hover_fill(Color::WHITE.alpha(0.10))
                .radius(5.)
                .pr(8.)
                .child(rule().fill(boundary()))
                .child(
                    handle.bind(
                        el().size(28., row_height.min(32.))
                            .center()
                            .help(t("拖动调整顺序", "Drag to reorder"))
                            .child(icon(&icons::GRIP, 15.).color(quiet())),
                    ),
                )
                .child(name)
                .children((width > 420.).then_some(detail))
                .child(el().grow(1.))
                .child(switch)
        })
    });
    let list = SortableList::new("protocol-order")
        .label(t("协议顺序", "Protocol order"))
        .gap(0.)
        .items(items)
        .state(&state.manager.protocol_sort, |s: &mut State| {
            &mut s.manager.protocol_sort
        })
        .on_move(|s, mv| {
            if let Some(d) = s.manager.protocol_draft.as_mut() {
                d.reorder(mv.from_index, mv.to_index);
            }
        })
        .build(kit);
    let body = col()
        .w_full()
        .gap(8.)
        .children((!compact && !state.manager.protocol_error).then(|| {
            text(t(
                "拖动左侧手柄调整顺序，至少保留一个协议。",
                "Drag to reorder. Keep at least one protocol visible.",
            ))
            .w_full()
            .font(kit.ty.ui)
            .color(quiet())
            .wrap()
        }))
        .child(list)
        .children(state.manager.protocol_error.then(|| {
            text(t(
                "无法保存，请检查配置目录后重试。",
                "Save failed. Check the config folder and retry.",
            ))
            .font(kit.ty.ui)
            .color(kit.c.danger.fg)
            .wrap()
        }));
    let footer = row()
        .key("protocol-actions")
        .w_full()
        .items_center()
        .gap(6.)
        .child(
            Button::new(t("恢复默认", "Reset"))
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State| s.manager.protocol_draft = Some(Protocols::default()))
                .build(kit)
                .h(32.),
        )
        .child(el().grow(1.))
        .child(
            Button::new(t("取消", "Cancel"))
                .variant(ButtonVariant::Outline)
                .on_press(State::close_protocols)
                .build(kit)
                .px(5.)
                .size(60., 32.),
        )
        .child(
            action(t("保存", "Save"))
                .on_press(State::save_protocols)
                .build(kit)
                .px(5.)
                .size(60., 32.)
                .key("save-protocols"),
        );
    Dialog::new("manage-protocols", t("管理协议", "Manage protocols"))
        .content_key("protocol-dialog")
        .width(432.)
        .open(true)
        .fit()
        .body_padded(true)
        .body_scrollable(true)
        .layer_margin(if height < 475. { TITLEBAR } else { 16. })
        .child(body)
        .footer(footer)
        .on_close(State::close_protocols)
        .build(&modal_kit, layers);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_order_uses_only_protocol_keys() {
        for page in ALL {
            let schema = columns(page);
            let preferred = ["address", "address", "unknown", "name"].map(String::from);
            let order = canonical_order(schema, &preferred);
            assert_eq!(order.len(), schema.len());
            assert_eq!(order.last().map(String::as_str), schema.last().copied());
            for &id in schema {
                assert_eq!(order.iter().filter(|s| s.as_str() == id).count(), 1);
                assert!(!column_title(id).is_empty());
            }
            if page != ProtocolPage::Forward {
                assert_eq!(&order[..3], ["check", "address", "name"]);
            }
        }
    }
}
