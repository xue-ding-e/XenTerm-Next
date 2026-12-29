//! Menus are mounted above the scrollable table, not inside a clipped cell.
use super::*;
use rune_kit::{Menu, MenuItem};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::rune_ui) enum Popup {
    Terminals,
    NewTab,
    ToolsRail,
    Commands,
    Tools,
    Tabs,
    Automation,
    Profile,
    Settings,
    Protocol,
    Tree,
    List,
    Columns,
    Session(String),
}

impl Popup {
    fn key(&self) -> String {
        match self {
            Self::Session(id) => format!("session-actions-{id}"),
            other => format!("menu-{other:?}").to_lowercase(),
        }
    }
}

pub(in crate::rune_ui) fn trigger(state: &State, kit: &Kit, popup: Popup, button: El) -> El {
    let open = state.manager.popup.as_ref() == Some(&popup);
    Menu::new(popup.key())
        .open(open)
        .trigger(button.on_press(move |s: &mut State| {
            s.manager.popup = (!open).then(|| popup.clone());
        }))
        .build_trigger(kit)
}

fn entry(label: impl Into<String>, f: impl Fn(&mut State) + 'static) -> MenuItem {
    MenuItem::new(label).on_select(move |s: &mut State| {
        s.manager.popup = None;
        f(s);
    })
}

fn actions(state: &State, popup: &Popup) -> Menu {
    let mut menu = Menu::new(popup.key())
        .open(true)
        .min_width(154.)
        .padding(4.)
        .gutter(5.)
        .surface_fill(Color::srgb(0x1c1c1c))
        .border_color(Color::srgb(0x414141))
        .on_close(|s: &mut State| s.manager.popup = None);
    match popup {
        Popup::Terminals | Popup::NewTab | Popup::Tabs => {
            for id in &state.open_tabs {
                let Some(item) = state
                    .groups
                    .iter()
                    .flat_map(|g| &g.sessions)
                    .find(|r| r.id == *id)
                else {
                    continue;
                };
                let current = id.clone();
                menu = menu.item(
                    entry(item.name.clone(), move |s| {
                        s.select(current.clone());
                        s.show_terminal();
                    })
                    .checked(state.selected.as_ref() == Some(id)),
                );
            }
            if !state.open_tabs.is_empty() {
                menu = menu.separator();
            }
            for item in builtin_local_sessions() {
                menu = menu
                    .item(entry(item.name, move |s| s.open_saved(&item.id)).icon(&icons::TERMINAL));
            }
            menu.item(
                entry("新建连接", |s| {
                    s.show_manager();
                    s.open_connection_editor();
                })
                .icon(&glyphs::PLUS),
            )
        }
        Popup::Commands => {
            let store = state.store.borrow();
            let commands = store.quick_commands();
            if commands.is_empty() {
                return menu.group_label("暂无已保存的快捷命令").item(
                    entry("打开终端", State::show_terminal)
                        .aria_disabled(state.open_tabs.is_empty()),
                );
            }
            for (i, command) in commands.iter().enumerate() {
                menu = menu.item(
                    entry(command.name.clone(), move |s| {
                        let Some(command) = s.store.borrow().quick_commands().get(i).cloned()
                        else {
                            return;
                        };
                        s.layout.show_command = true;
                        s.command_edit.replace_text(command.command);
                        s.show_terminal();
                    })
                    .aria_disabled(state.open_tabs.is_empty()),
                );
            }
            menu
        }
        Popup::Automation => menu
            .group_label("自动化")
            .group_label(if state.store.borrow().mcp_enabled() {
                "MCP 已启用"
            } else {
                "MCP 已关闭"
            })
            .item(
                MenuItem::new("复制 CLI 帮助命令")
                    .icon(&glyphs::COPY)
                    .on_select_tx(|s: &mut State, tx| {
                        s.manager.popup = None;
                        tx.copy("xenterm cli help".to_owned());
                    }),
            ),
        Popup::List => menu
            .item(entry("全部", |s| s.set_scope(BrowseScope::All)))
            .item(entry("收藏", |s| s.set_scope(BrowseScope::Favorites)))
            .item(entry("最近连接", |s| s.set_scope(BrowseScope::Recent)))
            .item(entry("常用连接", |s| {
                s.set_scope(BrowseScope::Frequent)
            })),
        Popup::Tree => menu
            .item(entry("新建分组", State::open_group_editor))
            .item(entry("展开全部", |s| {
                s.manager.collapsed_groups.clear()
            }))
            .item(entry("折叠全部", |s| {
                s.manager.collapsed_groups = s
                    .groups
                    .iter()
                    .map(|g| BrowseScope::Group(g.name.clone()))
                    .chain([
                        BrowseScope::Recent,
                        BrowseScope::Favorites,
                        BrowseScope::Frequent,
                    ])
                    .collect();
            })),
        Popup::Tools | Popup::ToolsRail | Popup::Profile => menu
            .group_label("本地仓库")
            .item(entry("导入配置", State::import_connections).icon(&icons::IMPORT))
            .item(entry("导出连接配置", |s| s.manager.confirm_export = true).icon(&icons::EXPORT))
            .item(entry("云端仓库", |s| s.manager.remote_storage = true).icon(&icons::CLOUD)),
        Popup::Protocol | Popup::Columns => {
            for (id, title) in [
                ("check", "多选"),
                ("favorite", "收藏"),
                ("system", "系统"),
                ("latency", "延迟"),
                ("info", "信息"),
                ("note", "备注"),
                ("login", "用户名"),
            ] {
                if (matches!(id, "system" | "info") && state.protocol_page != ProtocolPage::Ssh)
                    || (id == "login"
                        && !matches!(state.protocol_page, ProtocolPage::Rdp | ProtocolPage::Vnc))
                {
                    continue;
                }
                let visible = !state.connection_table.is_column_hidden(id);
                menu = menu.item(
                    entry(title, move |s| {
                        s.connection_table.set_column_hidden(id, visible)
                    })
                    .checked(visible),
                );
            }
            menu.separator().item(entry("恢复默认列", |s| {
                s.connection_table = TableState::new().key("connection-table").multi_select(true);
                s.manager.checked.clear();
            }))
        }
        Popup::Settings => menu
            .group_label(format!("XenTerm  {}", crate::version::VERSION))
            .item(
                entry("隐藏地址", |s| {
                    s.manager.hide_addresses = !s.manager.hide_addresses
                })
                .checked(state.manager.hide_addresses),
            )
            .item(
                entry("显示详细信息", |s| {
                    s.manager.expanded_details = !s.manager.expanded_details
                })
                .checked(state.manager.expanded_details),
            )
            .separator()
            .item(entry("版本与更新", |s| s.manager.updates = true)),
        Popup::Session(id) => {
            let key = id.clone();
            let edit = id.clone();
            let copy = id.clone();
            menu = menu
                .item(
                    entry("编辑连接", move |s| s.edit_connection(edit.clone()))
                        .icon(&icons::EDIT)
                        .aria_disabled(id.starts_with("system:")),
                )
                .item(
                    entry(
                        if state.store.borrow().is_session_favorite(id) {
                            "取消收藏"
                        } else {
                            "添加收藏"
                        },
                        move |s| s.toggle_favorite(key.clone()),
                    )
                    .icon(&glyphs::STAR)
                    .aria_disabled(id.starts_with("system:")),
                )
                .item(
                    MenuItem::new("复制地址")
                        .icon(&glyphs::COPY)
                        .aria_disabled(state.manager.hide_addresses || id.starts_with("system:"))
                        .on_select_tx(move |s: &mut State, tx| {
                            s.manager.popup = None;
                            if let Some(session) = s.store.borrow().get(&copy) {
                                tx.copy(session.host.clone());
                            }
                        }),
                );
            if !id.starts_with("system:") {
                menu = menu.separator().group_label("移动到");
                for group in state.groups.iter().filter(|g| g.name != "system") {
                    let target = group.name.clone();
                    let drag = SessionDrag { id: id.clone() };
                    menu = menu.item(
                        entry(
                            if target == "default" {
                                "未分组"
                            } else {
                                group.name.as_str()
                            },
                            move |s| s.move_session_to_group(drag.clone(), target.clone()),
                        )
                        .checked(group.sessions.iter().any(|r| r.id == *id)),
                    );
                }
            }
            menu
        }
    }
}

impl State {
    pub(in crate::rune_ui) fn import_connections(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("连接配置", &["json"])
            .pick_file()
        else {
            return;
        };
        match self.store.borrow_mut().import_from_preview(&path, true) {
            Ok(preview) => {
                self.manager.import_preview = Some((path, preview.added, preview.skipped))
            }
            Err(error) => self.manager.notice = Some(format!("无法导入配置，{error}")),
        }
    }

    fn apply_import(&mut self) {
        let Some((path, _, _)) = self.manager.import_preview.take() else {
            return;
        };
        let result = self.store.borrow_mut().import_from_preview(&path, false);
        self.manager.notice = Some(match result {
            Ok(report) => {
                self.refresh();
                self.set_scope(BrowseScope::All);
                format!("已导入 {} 项，跳过 {} 项", report.added, report.skipped)
            }
            Err(error) => format!("导入失败，{error}"),
        });
    }

    fn export_connections(&mut self) {
        self.manager.confirm_export = false;
        let Some(path) = rfd::FileDialog::new()
            .add_filter("连接配置", &["json"])
            .set_file_name("connections.json")
            .save_file()
        else {
            return;
        };
        self.manager.notice = Some(match self.store.borrow().export_to_new(&path) {
            Ok(n) => format!("已导出 {n} 项连接，请妥善保管文件。"),
            Err(e) => format!("导出失败，{e}"),
        });
    }
}

fn dismiss(s: &mut State) {
    s.manager.import_preview = None;
    s.manager.confirm_export = false;
    s.manager.remote_storage = false;
    s.manager.updates = false;
    s.manager.notice = None;
}

fn sheet(kit: &Kit, title: &str, message: String, extra: Option<El>, actions: Vec<El>) -> El {
    el().pin(Some(0.), Some(TITLEBAR), Some(0.), Some(0.))
        .center()
        .fill(Color::BLACK.alpha(0.50))
        .child(
            col()
                .key("manager-sheet")
                .role("dialog")
                .label(title)
                .modal(true, dismiss)
                .w_full()
                .max_w(438.)
                .gap(16.)
                .padding(18.)
                .radius(8.)
                .border(1., kit.c.border_base)
                .fill(kit.c.layer_02)
                .child(text(title).font(kit.ty.body_medium).color(ink()))
                .child(
                    text(message)
                        .w_full()
                        .wrap()
                        .font(kit.ty.ui)
                        .color(kit.c.text_muted),
                )
                .children(extra)
                .child(
                    row()
                        .w_full()
                        .gap(8.)
                        .items_center()
                        .child(el().grow(1.))
                        .child(
                            Button::new(if actions.is_empty() {
                                "关闭"
                            } else {
                                "取消"
                            })
                            .variant(ButtonVariant::Ghost)
                            .on_press(dismiss)
                            .build(kit)
                            .h(ACTION_HEIGHT),
                        )
                        .children(actions),
                ),
        )
}

pub(in crate::rune_ui) fn overlays(
    state: &State,
    kit: &Kit,
    layers: &mut Vec<El>,
    size: (f32, f32),
) {
    if tunnels::overlays(state, kit, layers, size) {
        return;
    }
    if groups::overlays(state, kit, layers) {
        return;
    }
    let m = &state.manager;
    if let Some(message) = m.notice.as_ref() {
        layers.push(sheet(kit, "连接中心", message.clone(), None, vec![]));
    } else if let Some((_, count, skipped)) = m.import_preview.as_ref() {
        layers.push(sheet(
            kit,
            "导入配置",
            format!("将新增 {count} 项连接，跳过 {skipped} 项。已保存的连接会保留。"),
            None,
            vec![action("导入")
                .disabled(*count == 0)
                .on_press(State::apply_import)
                .build(kit)],
        ));
    } else if m.confirm_export {
        layers.push(sheet(
            kit,
            "导出连接配置",
            "导出文件中包含可还原的保存凭据。请选择安全的位置，并使用新的文件名。".into(),
            None,
            vec![action("选择保存位置")
                .on_press(State::export_connections)
                .build(kit)],
        ));
    } else if m.remote_storage {
        let msg = if state.store.borrow().webdav_enabled() {
            "本地配置已启用 WebDAV 同步。"
        } else {
            "当前使用本地仓库，尚未启用 WebDAV 同步。"
        };
        layers.push(sheet(kit, "云端仓库", msg.into(), None, vec![]));
    } else if m.updates {
        let mut actions = vec![action("检查更新").on_press(State::check_updates).build(kit)];
        if state.update_offer.is_some() {
            actions.push(
                action("下载更新")
                    .on_press(State::download_update)
                    .build(kit),
            );
        }
        if state.restart_ready {
            actions.push(
                action("立即重启")
                    .on_press(State::restart_after_update)
                    .build(kit),
            );
        }
        let progress = state.update_progress.map(|p| {
            Progress::new(Some(p))
                .show_value()
                .build(kit)
                .key("update-progress")
        });
        layers.push(sheet(
            kit,
            &format!("XenTerm  {}", crate::version::VERSION),
            state.update_status.clone(),
            progress,
            actions,
        ));
    } else if let Some(popup) = m.popup.as_ref() {
        actions(state, popup).build_overlay(kit, layers);
    }
}
