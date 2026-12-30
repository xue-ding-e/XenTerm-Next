//! Selection actions use only the rows currently shown in the manager. Dialogs
//! keep the exact display records that were chosen, never a live row index.
use super::*;
use rune_kit::{Menu, MenuItem};

mod dialog;
pub(super) use dialog::overlay;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    CopyAddresses,
    CopyDetails,
    Duplicate,
    Move,
    Remove,
    Connect,
    Concurrent,
}

impl Action {
    fn label(self) -> &'static str {
        match self {
            Self::CopyAddresses => t("复制地址", "Copy addresses"),
            Self::CopyDetails => t("复制连接信息", "Copy details"),
            Self::Duplicate => t("复制副本", "Duplicate"),
            Self::Move => t("移动到分组", "Move to group"),
            Self::Remove => t("删除连接", "Delete"),
            Self::Connect => t("打开会话", "Open sessions"),
            Self::Concurrent => t("并发会话", "Concurrent sessions"),
        }
    }
    fn icon(self) -> &'static rune::Icon {
        match self {
            Self::CopyAddresses => &icons::LINK,
            Self::CopyDetails => &icons::CONTACTS,
            Self::Duplicate => &glyphs::COPY,
            Self::Move => &glyphs::FOLDER,
            Self::Remove => &icons::TRASH,
            Self::Connect => &icons::TERMINAL,
            Self::Concurrent => &icons::SPLIT,
        }
    }
    fn supports(self, items: &[SessionItem]) -> bool {
        !items.is_empty()
            && items.iter().all(|item| match self {
                Self::Concurrent => concurrent::eligible(item),
                Self::Connect => {
                    !item.id.starts_with("system:")
                        && !matches!(item.kind, SessionKind::Rdp | SessionKind::Vnc)
                }
                _ => !item.id.starts_with("system:"),
            })
    }

    fn blocked(self, state: &State, items: &[SessionItem]) -> bool {
        !self.supports(items)
            || match self {
                Self::CopyAddresses | Self::CopyDetails => state.manager.hide_addresses,
                Self::Remove => items.iter().any(|i| state.open_tabs.contains(&i.id)),
                _ => false,
            }
    }

    pub(super) fn checked_enabled(self, state: &State) -> bool {
        state.protocol_page != ProtocolPage::Forward
            && !self.blocked(state, &selected_rows(state, &scope_items(state)))
    }
}

const ACTIONS: [Action; 7] = [
    Action::CopyAddresses,
    Action::CopyDetails,
    Action::Duplicate,
    Action::Move,
    Action::Remove,
    Action::Connect,
    Action::Concurrent,
];

pub(super) struct Draft {
    action: Action,
    items: Vec<SessionItem>,
    target: String,
    picker: bool,
    error: Option<String>,
}

fn selected_rows(state: &State, rows: &[SessionItem]) -> Vec<SessionItem> {
    rows.iter()
        .filter(|r| state.manager.checked.contains(&r.id) && !r.id.starts_with("system:"))
        .cloned()
        .collect()
}

fn copy_name(names: &mut HashSet<String>, item: &SessionItem) -> String {
    let base = format!("{} - 副本", item.name);
    let mut next = base.clone();
    let mut n = 2;
    while !names.insert(next.clone()) {
        next = format!("{base} {n}");
        n += 1;
    }
    next
}

impl State {
    fn clear_checks(&mut self) {
        self.manager.checked.clear();
        self.connection_table.reset_selection();
        self.manager.popup = None;
    }

    pub(super) fn sync_selection(&mut self) {
        if self.connection_table.selected_len() > 1 {
            self.manager.checked = self
                .connection_table
                .selected()
                .map(str::to_owned)
                .collect();
        } else {
            self.manager.checked.clear();
        }
    }

    pub(super) fn run_checked(&mut self, action: Action, tx: &mut Tx) {
        if self.protocol_page == ProtocolPage::Forward {
            return;
        }
        let items = selected_rows(self, &scope_items(self));
        self.prepare_batch(action, items, tx);
    }

    pub(super) fn single_action(&mut self, action: Action, id: &str, tx: &mut Tx) {
        let items = self
            .groups
            .iter()
            .flat_map(|g| &g.sessions)
            .filter(|s| s.id == id && !s.id.starts_with("system:"))
            .cloned()
            .collect();
        self.prepare_batch(action, items, tx);
    }

    fn prepare_batch(&mut self, action: Action, items: Vec<SessionItem>, tx: &mut Tx) {
        self.manager.popup = None;
        if action.blocked(self, &items) {
            return;
        }
        match action {
            Action::Concurrent => self.open_concurrent(items),
            Action::CopyAddresses => tx.copy(
                items
                    .iter()
                    .map(|i| i.address.as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            Action::CopyDetails => {
                let store = self.store.borrow();
                // Whitelist public connection metadata. In particular never serialize
                // the session, private keys, notes, proxy URL, or trigger responses.
                let values=items.iter().filter_map(|i|store.get(&i.id)).map(|s|serde_json::json!({
                    "name":s.name,"kind":s.kind.as_str(),"host":s.host,"port":s.port,"user":s.user,"group":s.group
                })).collect::<Vec<_>>();
                if values.len() == items.len() {
                    if let Ok(text) = serde_json::to_string_pretty(&values) {
                        tx.copy(text);
                    }
                }
            }
            _ => {
                let target = String::new();
                self.manager.batch = Some(Draft {
                    action,
                    items,
                    target,
                    picker: false,
                    error: None,
                });
            }
        }
    }

    fn confirm_batch(&mut self, tx: &mut Tx) {
        let Some(mut draft) = self.manager.batch.take() else {
            return;
        };
        if let Err(message) = self.apply_batch(&draft, tx) {
            draft.error = Some(message.into());
            self.manager.batch = Some(draft);
        }
    }

    fn apply_batch(&mut self, d: &Draft, tx: &mut Tx) -> Result<(), &'static str> {
        if !d.action.supports(&d.items) {
            return Err(t(
                "当前选择无法执行此操作。",
                "This action is unavailable for the selection.",
            ));
        }
        let records = grouped_sessions(&self.store.borrow());
        let index = records
            .iter()
            .flat_map(|g| &g.sessions)
            .map(|s| (s.id.as_str(), s))
            .collect::<HashMap<_, _>>();
        if d.items
            .iter()
            .any(|i| index.get(i.id.as_str()).copied() != Some(i) || i.id.starts_with("system:"))
        {
            return Err(t(
                "连接已变更，请刷新列表后重新选择。",
                "Connections changed. Refresh and select them again.",
            ));
        }
        if d.action == Action::Connect {
            self.clear_checks();
            for item in &d.items {
                self.open_saved(&item.id);
            }
            return Ok(());
        }
        let mut store = self.store.borrow_mut();
        let ids = d
            .items
            .iter()
            .map(|i| i.id.as_str())
            .collect::<HashSet<_>>();
        if d.action == Action::Remove {
            if self.open_tabs.iter().any(|id| ids.contains(id.as_str())) {
                return Err(t(
                    "选择中包含已打开的会话，请先关闭对应标签。",
                    "Close the selected session tabs first.",
                ));
            }
            if store.sessions().iter().any(|s| {
                !ids.contains(s.id.as_str())
                    && (ids.contains(s.jump_session_id.as_str())
                        || s.jump_session_ids
                            .iter()
                            .any(|id| ids.contains(id.as_str())))
            }) {
                return Err(t(
                    "其他连接仍将所选主机用作跳板，请先更新跳板配置。",
                    "Other connections use these hosts as jump hosts. Update their routes first.",
                ));
            }
        }
        if d.action == Action::Move
            && d.target != "default"
            && (crate::config::is_reserved_session_group(&d.target)
                || !store.session_group_exists(&d.target))
        {
            return Err(t(
                "目标分组已变化，请重新选择。",
                "The group changed. Select it again.",
            ));
        }
        let original = store.cache.clone();
        let mut first = None;
        match d.action {
            Action::Duplicate => {
                let mut names = store
                    .sessions()
                    .iter()
                    .map(|s| s.name.clone())
                    .collect::<HashSet<_>>();
                for item in &d.items {
                    let Some(mut session) = store.get(&item.id).cloned() else {
                        store.cache = original;
                        return Err(t(
                            "原连接已不存在。",
                            "The original connection no longer exists.",
                        ));
                    };
                    session.id = uuid::Uuid::new_v4().to_string();
                    session.name = copy_name(&mut names, item);
                    session.last_used = None;
                    first.get_or_insert_with(|| session.id.clone());
                    store.upsert(session);
                }
            }
            Action::Move => {
                let target = if d.target == "default" { "" } else { &d.target };
                for session in &mut store.cache.sessions {
                    if ids.contains(session.id.as_str()) {
                        session.group = target.to_owned();
                        first.get_or_insert_with(|| session.id.clone());
                    }
                }
            }
            Action::Remove => {
                for item in &d.items {
                    store.remove(&item.id);
                }
            }
            _ => return Err(t("操作不可用。", "Action unavailable.")),
        }
        if store.save().is_err() {
            store.cache = original;
            return Err(t(
                "本次操作未保存，请检查配置目录后重试。",
                "Could not save changes. Check the configuration folder and try again.",
            ));
        }
        drop(store);
        self.clear_checks();
        self.refresh();
        if let Some(id) = first {
            self.session_search.replace_text("");
            if d.action == Action::Move && d.target != "default" {
                self.reveal_group(&d.target);
                self.set_scope(BrowseScope::Group(d.target.clone()));
            } else {
                self.set_scope(BrowseScope::All);
            }
            self.connection_table.reveal(id, tx);
        }
        Ok(())
    }

    #[cfg(test)]
    pub(in crate::rune_ui) fn preview_batch(&mut self, scene: &str) {
        if scene == "batch-move" {
            self.store.borrow_mut().cache.groups.push("开发环境".into());
            self.refresh();
        }
        let items = scope_items(self).into_iter().take(3).collect::<Vec<_>>();
        self.manager.checked = items.iter().map(|s| s.id.clone()).collect();
        let action = match scene {
            "batch-move" => Some(Action::Move),
            "batch-delete" => Some(Action::Remove),
            "batch-copy" => Some(Action::Duplicate),
            "batch-open" => Some(Action::Connect),
            _ => None,
        };
        if let Some(action) = action {
            self.manager.batch = Some(Draft {
                action,
                items,
                target: "开发环境".into(),
                picker: false,
                error: None,
            });
        } else if scene == "batch-small" {
            self.manager.popup = Some(Popup::Batch);
        }
    }
}

pub(super) fn toolbar(
    state: &State,
    kit: &Kit,
    available: f32,
    rows: &[SessionItem],
) -> Option<El> {
    if state.protocol_page == ProtocolPage::Forward || state.manager.checked.is_empty() {
        return None;
    }
    let selected = selected_rows(state, rows);
    if selected.is_empty() {
        return None;
    }
    let tiny = available < 280.;
    let count = selected.len();
    let mut bar = row()
        .key("batch-toolbar")
        .w_full()
        .h(TOOLBAR)
        .px(if tiny { 4. } else { 12. })
        .pb(1.6)
        .gap(if tiny { 4. } else { 8. })
        .items_center()
        .child(
            text(if tiny {
                count.to_string()
            } else if is_en() {
                format!("{count} selected")
            } else {
                format!("已选 {count} 项")
            })
            .font(kit.ty.ui_medium)
            .color(accent()),
        );
    let expanded_width = if is_en() { 1100. } else { 920. };
    if available >= expanded_width {
        for action in ACTIONS {
            let mut control = tool(action.label(), action.icon())
                .disabled(action.blocked(state, &selected))
                .on_press(move |s: &mut State, tx: &mut Tx| s.run_checked(action, tx));
            if action == Action::Remove {
                control =
                    control.skin_with(|b| b.ink(Color::srgb(0xff8984)).icon(Color::srgb(0xff8984)));
            }
            if action == Action::CopyDetails {
                control = control.help(t(
                    "复制不含凭据、代理和备注的 JSON 信息",
                    "Copy JSON without credentials, proxies or notes",
                ));
            }
            bar = bar.child(control.build(kit));
        }
    } else {
        bar = bar.child(trigger(
            state,
            kit,
            Popup::Batch,
            tool(
                if tiny {
                    t("操作", "Actions")
                } else {
                    t("批量操作", "Batch actions")
                },
                &icons::MORE,
            )
            .build(kit),
        ));
    }
    Some(
        bar.child(el().grow(1.)).child(
            Button::new(if tiny {
                t("取消", "Clear")
            } else {
                t("取消选择", "Clear")
            })
            .variant(ButtonVariant::Ghost)
            .on_press(State::clear_checks)
            .build(kit)
            .key("batch-clear"),
        ),
    )
}

pub(super) fn menu(state: &State, mut menu: Menu) -> Menu {
    let items = selected_rows(state, &scope_items(state));
    if is_en() {
        menu = menu.min_width(204.);
    }
    for action in ACTIONS {
        menu = menu.item(
            MenuItem::new(action.label())
                .icon(action.icon())
                .aria_disabled(action.blocked(state, &items))
                .on_select_tx(move |s: &mut State, tx| s.run_checked(action, tx)),
        );
    }
    menu
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(kind: SessionKind) -> SessionItem {
        SessionItem {
            id: kind.as_str().into(),
            kind,
            name: String::new(),
            detail: String::new(),
            address: String::new(),
            login: String::new(),
            note: String::new(),
            display_mode: "",
        }
    }

    #[test]
    fn open_and_concurrent_check_the_whole_selection() {
        use SessionKind::*;
        let mut items = vec![item(Ssh), item(Telnet)];
        assert!(Action::Concurrent.supports(&items));
        assert!(Action::Connect.supports(&items));
        for kind in [Serial, Local, Rdp, Vnc] {
            items.push(item(kind));
            assert!(!Action::Concurrent.supports(&items));
            assert_eq!(
                Action::Connect.supports(&items),
                matches!(kind, Serial | Local)
            );
            items.pop();
        }
        items[0].id = "system:test".into();
        for action in ACTIONS {
            assert!(!action.supports(&[]));
            assert!(!action.supports(&items));
        }
    }
}
