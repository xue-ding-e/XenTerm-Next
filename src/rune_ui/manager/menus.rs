//! Menus are mounted above the scrollable table, not inside a clipped cell.
use super::concurrent;
use super::*;
use crate::i18n::{is_en, t};
use rune_kit::{Menu, MenuItem};

#[cfg(all(test, any(unix, windows)))]
mod export_tests;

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
    Tree,
    List,
    Columns,
    Batch,
    Session(String),
}

impl Popup {
    fn label(&self) -> &'static str {
        match self {
            Self::Terminals => t("控制台", "Console"),
            Self::NewTab => t("新建标签页", "New tab"),
            Self::Tabs => t("标签页", "Tabs"),
            Self::Commands => t("快捷命令", "Quick commands"),
            Self::Automation => t("自动化", "Automation"),
            Self::Tools | Self::ToolsRail => t("工具", "Tools"),
            Self::Profile => t("个人资料", "Profile"),
            Self::Settings => t("设置", "Settings"),
            Self::Tree => t("分组操作", "Group actions"),
            Self::List => t("连接筛选", "Filter connections"),
            Self::Columns => t("显示列", "Visible columns"),
            Self::Batch => t("批量操作", "Batch actions"),
            Self::Session(_) => t("会话操作", "Session actions"),
        }
    }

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
        .label(popup.label())
        .open(open)
        .trigger(button.on_press(move |s: &mut State| {
            s.manager.menu_position = None;
            s.manager.popup = (!open).then(|| popup.clone());
        }))
        .build_trigger(kit)
}

impl State {
    pub(in crate::rune_ui) fn open_updates(&mut self) {
        self.manager.updates = true;
    }
}

fn entry(label: impl Into<String>, f: impl Fn(&mut State) + 'static) -> MenuItem {
    MenuItem::new(label).on_select(move |s: &mut State| {
        s.manager.popup = None;
        f(s);
    })
}

fn actions(state: &State, popup: &Popup, kit: &Kit) -> Menu {
    let mut menu = Menu::new(popup.key())
        .label(popup.label())
        .open(true)
        .min_width(if is_en() { 228. } else { 176. })
        .padding(4.)
        .gutter(5.)
        .surface_fill(Color::srgb(0x1c1c1c))
        .border_color(Color::srgb(0x414141))
        .on_close(|s: &mut State| s.manager.popup = None);
    if let Some((x, y)) = state.manager.menu_position {
        menu = menu.at(x, y);
    }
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
                    MenuItem::new(item.name.clone()).on_select_tx(move |s:&mut State,tx| {
                        s.manager.popup=None;
                        s.select(current.clone());
                        s.show_terminal();
                        tx.focus("terminal-surface",false);
                        tx.instant();
                    })
                    .checked(state.selected.as_ref() == Some(id)),
                );
            }
            if !state.open_tabs.is_empty() {
                menu = menu.separator();
            }
            if batch::Action::Concurrent.checked_enabled(state) {
                menu=menu.item(MenuItem::new(t("并发会话","Concurrent sessions"))
                    .icon(&icons::SPLIT)
                    .on_select_tx(|s:&mut State,tx|s.run_checked(batch::Action::Concurrent,tx)));
            }
            for item in builtin_local_sessions() {
                menu = menu.item(MenuItem::new(item.name)
                    .key(format!("open-{}",item.id))
                    .icon(&icons::TERMINAL)
                    .on_select_tx(move |s:&mut State, tx| {
                        s.manager.popup=None;
                        s.open_focused(&item.id,tx);
                    }));
            }
            menu.item(
                entry(t("新建连接", "New connection"), |s| {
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
                menu = menu
                    .group_label(t("暂无已保存的快捷命令", "No saved quick commands"))
                    .item(
                        entry(t("打开终端", "Open terminal"), State::show_terminal)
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
                        s.show_terminal();
                        if s.selected.as_ref().is_some_and(|id| s.handles.contains_key(id)) {
                            s.fill_command(command.command);
                        }
                    })
                    .aria_disabled(state.open_tabs.is_empty()),
                );
            }
            menu.separator().item(
                entry(
                    t("管理快捷命令", "Manage quick commands"),
                    State::manage_commands,
                )
                .key("manage-quick-commands")
                .icon(&icons::EDIT),
            )
        }
        Popup::Automation => menu
            .group_label(if state.store.borrow().mcp_enabled() {
                t("MCP 已启用", "MCP enabled")
            } else {
                t("MCP 已关闭", "MCP disabled")
            })
            .item(entry(t("CLI 与 MCP", "CLI and MCP"), State::open_integration)
                .key("automation-settings").icon(&icons::SETTINGS))
            .separator()
            .item(MenuItem::new(t("复制 CLI 帮助命令", "Copy CLI help command"))
                .icon(&glyphs::COPY).key("automation-cli")
                .on_select_tx(|s: &mut State, tx| s.copy_launch(integration::Launch::Cli, tx)))
            .item(MenuItem::new(t("复制 MCP 配置", "Copy MCP config"))
                .icon(&glyphs::COPY).key("automation-mcp")
                .on_select_tx(|s: &mut State, tx| s.copy_launch(integration::Launch::Mcp, tx))),
        Popup::List => menu
            .item(entry(t("全部", "All"), |s| s.set_scope(BrowseScope::All)))
            .item(entry(t("收藏", "Favorites"), |s| {
                s.set_scope(BrowseScope::Favorites)
            }))
            .item(entry(t("最近连接", "Recent connections"), |s| {
                s.set_scope(BrowseScope::Recent)
            }))
            .item(entry(t("常用连接", "Frequent connections"), |s| {
                s.set_scope(BrowseScope::Frequent)
            })),
        Popup::Tree => menu
            .item(entry(t("新建分组", "New group"), State::open_group_editor))
            .item(entry(t("展开全部", "Expand all"), |s| {
                s.manager.collapsed_groups.clear()
            }))
            .item(entry(t("折叠全部", "Collapse all"), |s| {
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
            .group_label(t("本地仓库", "Local storage"))
            .item(
                entry(t("导入配置", "Import settings"), State::import_connections)
                    .icon(&icons::IMPORT),
            )
            .item(
                entry(t("导出连接配置", "Export connections"), |s| {
                    s.manager.confirm_export = true
                })
                .icon(&icons::EXPORT),
            )
            .item(
                entry(t("云端仓库", "Cloud storage"), |s| {
                    s.manager.remote_storage = true
                })
                .icon(&icons::CLOUD),
            ),
        Popup::Columns => preferences::column_menu(state, kit, menu),
        Popup::Batch => batch::menu(state, menu),
        Popup::Settings => menu
            .group_label(format!("XenTerm  {}", crate::version::VERSION))
            .item(
                entry(t("CLI 与 MCP", "CLI and MCP"), State::open_integration)
                    .icon(&icons::TERMINAL)
                    .key("settings-integration"),
            )
            .item(
                entry(t("终端字体…", "Terminal font…"), State::open_font_settings)
                    .key("settings-font"),
            )
            .item(
                entry(t("隐藏地址", "Hide addresses"), State::toggle_addresses)
                    .checked(state.manager.hide_addresses),
            )
            .item(
                entry(t("显示详细信息", "Show details"), State::toggle_details)
                    .checked(state.manager.expanded_details),
            )
            .separator()
            .group_label(t("语言", "Language"))
            .item(
                entry("简体中文", |s| change_language(s, "zh"))
                    .key("settings-language-zh")
                    .checked(!is_en()),
            )
            .item(
                entry("English", |s| change_language(s, "en"))
                    .key("settings-language-en")
                    .checked(is_en()),
            )
            .separator()
            .item(
                entry(t("版本与更新", "Version and updates"), State::open_updates)
                    .key("settings-updates"),
            ),
        Popup::Session(id) => {
            let open = id.clone();
            let key = id.clone();
            let edit = id.clone();
            let copy = id.clone();
            menu = menu
                .item(
                    entry(
                        if state.session_open(id) {
                            t("打开会话", "Open session")
                        } else {
                            t("连接", "Connect")
                        },
                        move |s| s.open_saved(&open),
                    )
                    .icon(&icons::LINK),
                )
                .item(
                    entry(t("编辑连接", "Edit connection"), move |s| {
                        s.edit_connection(edit.clone())
                    })
                    .icon(&icons::EDIT)
                    .aria_disabled(id.starts_with("system:")),
                )
                .item(
                    entry(
                        if state.store.borrow().is_session_favorite(id) {
                            t("取消收藏", "Remove from favorites")
                        } else {
                            t("添加收藏", "Add to favorites")
                        },
                        move |s| s.toggle_favorite(key.clone()),
                    )
                    .icon(&glyphs::STAR)
                    .aria_disabled(id.starts_with("system:")),
                )
                .item(
                    MenuItem::new(t("复制地址", "Copy address"))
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
                if state
                    .groups
                    .iter()
                    .flat_map(|g| &g.sessions)
                    .any(|item| &item.id == id && concurrent::eligible(item))
                {
                    let id = id.clone();
                    menu = menu.item(
                        MenuItem::new(t("并发会话", "Concurrent sessions"))
                            .key("session-concurrent")
                            .icon(&icons::SPLIT)
                            .on_select_tx(move |s: &mut State, tx| {
                                s.single_action(batch::Action::Concurrent, &id, tx)
                            }),
                    );
                }
                let duplicate = id.clone();
                let move_to = id.clone();
                let delete = id.clone();
                menu = menu
                    .item(
                        MenuItem::new(t("复制副本", "Duplicate"))
                            .icon(&glyphs::COPY)
                            .on_select_tx(move |s: &mut State, tx| {
                                s.single_action(batch::Action::Duplicate, &duplicate, tx)
                            }),
                    )
                    .item(
                        MenuItem::new(t("移动到分组", "Move to group"))
                            .icon(&glyphs::FOLDER)
                            .on_select_tx(move |s: &mut State, tx| {
                                s.single_action(batch::Action::Move, &move_to, tx)
                            }),
                    )
                    .separator()
                    .item(
                        MenuItem::new(t("删除连接", "Delete connection"))
                            .icon(&icons::TRASH)
                            .on_select_tx(move |s: &mut State, tx| {
                                s.single_action(batch::Action::Remove, &delete, tx)
                            }),
                    );
            }
            menu
        }
    }
}

fn change_language(s: &mut State, code: &str) {
    {
        let mut store = s.store.borrow_mut();
        let previous = store.language().to_owned();
        store.set_language(code.to_owned());
        if let Err(error) = store.save() {
            store.set_language(previous);
            s.manager.notice = Some(format!(
                "{} {error}",
                t("无法保存语言设置。", "Could not save the language setting.")
            ));
            return;
        }
    }
    crate::i18n::set_language(code);
    s.refresh();
}

impl State {
    pub(in crate::rune_ui) fn import_connections(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter(t("连接配置", "Connection settings"), &["json"])
            .pick_file()
        else {
            return;
        };
        match self.store.borrow_mut().import_from_preview(&path, true) {
            Ok(preview) => {
                self.manager.import_preview = Some((path, preview.added, preview.skipped))
            }
            Err(error) => {
                self.manager.notice = Some(if is_en() {
                    format!("Could not import settings. {error}")
                } else {
                    format!("无法导入配置，{error}")
                })
            }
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
                if is_en() {
                    format!("Imported {}. Skipped {}.", report.added, report.skipped)
                } else {
                    format!("已导入 {} 项，跳过 {} 项", report.added, report.skipped)
                }
            }
            Err(error) => {
                if is_en() {
                    format!("Import failed. {error}")
                } else {
                    format!("导入失败，{error}")
                }
            }
        });
    }

    fn export_connections(&mut self) {
        self.manager.confirm_export = false;
        let Some(path) = rfd::FileDialog::new()
            .add_filter(t("连接配置", "Connection settings"), &["json"])
            .set_file_name("connections.json")
            .save_file()
        else {
            return;
        };
        self.export_connections_to(&path);
    }

    fn export_connections_to(&mut self, path: &std::path::Path) {
        self.manager.notice = Some(match self.store.borrow().export_to_new(path) {
            Ok(n) => {
                if is_en() {
                    format!("Exported {n} connections. Keep the file secure.")
                } else {
                    format!("已导出 {n} 项连接，请妥善保管文件。")
                }
            }
            Err(e)
                if e.downcast_ref::<std::io::Error>()
                    .is_some_and(|err| err.kind() == std::io::ErrorKind::AlreadyExists) =>
            {
                t(
                    "未导出：目标已存在。为保护已有文件，请换一个新文件名后重试。",
                    "Not exported: the destination already exists. Choose a new filename to protect the existing file.",
                )
                .to_string()
            }
            // Windows may return a native status. Explain the policy without
            // probing the path or guessing the cause from the error text.
            Err(e) => {
                if is_en() {
                    format!("Export failed. {e}. Choose a new filename to avoid overwriting an existing file.")
                } else {
                    format!("导出失败，{e}。导出不覆盖已有文件，请选择新文件名。")
                }
            }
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

fn stack_actions(width: f32, count: usize) -> bool {
    count > 1 && (width < 480. || count > 2)
}

fn sheet(
    kit: &Kit,
    width: f32,
    title: &str,
    message: String,
    extra: Option<El>,
    actions: Vec<El>,
) -> El {
    let controls = if stack_actions(width, actions.len()) {
        col()
    } else {
        row().items_center().child(el().grow(1.))
    };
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
                .max_w((width - 24.).clamp(0., 438.))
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
                    controls
                        .w_full()
                        .gap(8.)
                        .child(
                            Button::new(if actions.is_empty() {
                                t("关闭", "Close")
                            } else {
                                t("取消", "Cancel")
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
    if concurrent::overlay(state, kit, size, layers)
        || integration::overlay(state, kit, size, layers)
        || batch::overlay(state, kit, size, layers)
        || search::overlay(state, kit, size, layers)
        || preferences::overlay(state, kit, size, layers)
        || tunnels::overlays(state, kit, layers, size)
    {
        return;
    }
    if groups::overlays(state, kit, layers) {
        return;
    }
    let m = &state.manager;
    if let Some(message) = m.notice.as_ref() {
        layers.push(sheet(
            kit,
            size.0,
            t("连接中心", "Connection manager"),
            message.clone(),
            None,
            vec![],
        ));
    } else if let Some((_, count, skipped)) = m.import_preview.as_ref() {
        let message = if is_en() {
            format!(
                "Add {count} connections and skip {skipped}. Existing connections will be kept."
            )
        } else {
            format!("将新增 {count} 项连接，跳过 {skipped} 项。已保存的连接会保留。")
        };
        layers.push(sheet(
            kit,
            size.0,
            t("导入配置", "Import settings"),
            message,
            None,
            vec![action(t("导入", "Import"))
                .disabled(*count == 0)
                .on_press(State::apply_import)
                .build(kit)],
        ));
    } else if m.confirm_export {
        let warning = t(
            "导出文件中包含可还原的保存凭据。请选择安全的位置，并使用新的文件名。",
            "The export contains recoverable credentials. Choose a secure location and a new file name.",
        );
        layers.push(sheet(
            kit,
            size.0,
            t("导出连接配置", "Export connections"),
            warning.into(),
            None,
            vec![action(t("选择保存位置", "Choose location"))
                .on_press(State::export_connections)
                .build(kit)],
        ));
    } else if m.remote_storage {
        let msg = if state.store.borrow().webdav_enabled() {
            t(
                "本地配置已启用 WebDAV 同步。",
                "WebDAV sync is enabled for local settings.",
            )
        } else {
            t(
                "当前使用本地仓库，尚未启用 WebDAV 同步。",
                "Using local storage. WebDAV sync is off.",
            )
        };
        layers.push(sheet(
            kit,
            size.0,
            t("云端仓库", "Cloud storage"),
            msg.into(),
            None,
            vec![],
        ));
    } else if m.updates {
        let status = &state.update.status;
        let mut actions = Vec::new();
        if status.can_check() {
            actions.push(
                action(t("检查更新", "Check for updates"))
                    .on_press(State::check_updates)
                    .build(kit)
                    .key("update-check"),
            );
        }
        if status.offer().is_some() {
            actions.push(
                action(t("下载更新", "Download update"))
                    .on_press(State::download_update)
                    .build(kit)
                    .key("update-download"),
            );
        }
        if status.can_restart() {
            actions.push(
                action(t("立即重启", "Restart now"))
                    .on_press(State::restart_after_update)
                    .build(kit)
                    .key("update-restart"),
            );
        }
        let progress = status.progress().map(|p| {
            Progress::new(Some(p))
                .show_value()
                .build(kit)
                .key("update-progress")
        });
        layers.push(sheet(
            kit,
            size.0,
            &format!("XenTerm  {}", crate::version::VERSION),
            status.message(is_en()),
            progress,
            actions,
        ));
    } else if let Some(popup) = m.popup.as_ref() {
        let mut menu = actions(state, popup, kit);
        if !matches!(popup, Popup::Columns) {
            menu = menu.max_width((size.0 - 24.).clamp(0., 480.));
        }
        menu.build_overlay(kit, layers);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dialog_actions_fit_narrow_and_wide_windows() {
        for width in [360., 480., 640., 1280.] {
            assert!(!stack_actions(width, 1));
            assert_eq!(stack_actions(width, 2), width == 360.);
            assert!(stack_actions(width, 3));
        }
    }

    #[test]
    fn menu_keys_are_independent_of_translations() {
        assert_eq!(Popup::Settings.key(), "menu-settings");
        assert_eq!(Popup::Commands.key(), "menu-commands");
        assert_eq!(
            Popup::Session("示例-A".into()).key(),
            "session-actions-示例-A"
        );
    }
}
