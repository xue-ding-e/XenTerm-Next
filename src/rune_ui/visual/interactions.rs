//! Input tests use the Rune runtime's own hit testing and callbacks. These are
//! not native desktop events and they never access a user profile.
use super::*;

pub(super) struct Language(bool);
impl Language {
    pub(super) fn set(code: &str) -> Self {
        let saved = Self(crate::i18n::is_en());
        crate::i18n::set_language(code);
        saved
    }
}
impl Drop for Language {
    fn drop(&mut self) {
        crate::i18n::set_language(if self.0 { "en" } else { "zh" });
    }
}

pub(super) fn frames(rt: &mut Runtime<State>) {
    for _ in 0..4 {
        rt.frame(1. / 60.);
        rt.settle_all();
    }
}

pub(super) fn click(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt
        .find(key)
        .unwrap_or_else(|| panic!("button {key} missing"));
    click_at(rt, x, y);
}

pub(super) fn click_at(rt: &mut Runtime<State>, x: f32, y: f32) {
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frames(rt);
}

pub(super) fn click_label(rt: &mut Runtime<State>, scope: &str, label: &str) {
    let e = rt
        .elements()
        .into_iter()
        .find(|e| {
            e.path.contains(scope)
                && (e.label.as_deref() == Some(label) || e.text.as_deref() == Some(label))
        })
        .unwrap_or_else(|| panic!("{label} missing in {scope}"));
    let [x, y, w, h] = e.rect;
    click_at(rt, x + w / 2., y + h / 2.);
}

fn isolated_fixture(path: &std::path::Path) -> State {
    let s = fixture();
    {
        let mut store = s.store.borrow_mut();
        store.path = path.join("sessions.db");
        store.saved_state = Mutex::new(SavedState::default()).into();
        store.save().expect("save synthetic test profile");
    }
    s
}

#[test]
fn protocol_buttons_and_editor_cancel_use_the_real_view() {
    let mut rt = layout(fixture(), (1300., 840.), 1.25);
    assert!(rt
        .elements()
        .iter()
        .all(|e| !matches!(e.text.as_deref(), Some("连" | "终" | "设"))));
    click(&mut rt, "protocol-VNC");
    assert_eq!(rt.state.protocol_page, ProtocolPage::Vnc);
    click(&mut rt, "new-connection");
    assert!(rt.state.editor.open);
    rt.key(KeyEvent::from(Key::Escape));
    frames(&mut rt);
    assert!(!rt.state.editor.open);
    click(&mut rt, "protocol-SSH");
    assert_eq!(rt.state.protocol_page, ProtocolPage::Ssh);
    click(&mut rt, "menu-terminals-trigger");
    assert!(matches!(
        rt.state.manager.popup,
        Some(manager::Popup::Terminals)
    ));
    rt.key(KeyEvent::from(Key::Escape));
    frames(&mut rt);
    assert!(rt.state.manager.popup.is_none());
}

#[test]
#[ignore = "process-wide locale and temporary profile, run with --test-threads=1"]
fn settings_switch_language_and_keep_control_identity() {
    let _lang = Language::set("zh");
    let path = tempfile::tempdir().unwrap();
    let mut rt = layout(isolated_fixture(path.path()), (1480., 860.), 1.25);
    for (code, label, nav) in [("en", "English", "Console"), ("zh", "简体中文", "控制台")] {
        click(&mut rt, "menu-settings-trigger");
        click_label(&mut rt, "menu-settings", label);
        assert_eq!(rt.state.store.borrow().language(), code);
        assert_eq!(crate::i18n::is_en(), code == "en");
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.path.contains("menu-terminals-trigger")
                    && e.label.as_deref() == Some(nav)),
            "console's accessible name must be {nav}"
        );
        assert!(rt.find("protocol-隧道").is_some());
        for width in [1692., 1280., 992., 810., 600., 480., 360.] {
            rt.set_viewport((width, 800.), 1.25);
            frames(&mut rt);
            for key in [
                "show-manager",
                "menu-terminals-trigger",
                "menu-settings-trigger",
                "protocol-SSH",
                "manage-protocols",
                "connect-demo-0",
                "new-connection",
            ] {
                let [x, y, w, h] = bounds(&rt, key);
                assert!(
                    x >= 0. && y >= 0. && x + w <= width + 0.3 && y + h <= 800.,
                    "{code} {key} outside {width}: {x}+{w}"
                );
            }
            let [x, _, w, _] = bounds(&rt, "manager-search");
            let [button, _, _, _] = bounds(&rt, "new-connection");
            assert!(x + w <= button + 0.2, "search overlaps add at {width}");
        }
        rt.set_viewport((1480., 860.), 1.25);
        frames(&mut rt);
    }
}

#[test]
fn clicking_the_selected_folder_toggles_its_children_without_changing_the_list() {
    for (size, scale) in [((1350., 850.), 1.25), ((700., 500.), 1.)] {
        let mut s = fixture();
        single_connection_group(&mut s);
        let mut rt = layout(s, size, scale);
        let row = "tree-folder-group-Lab";
        let leaf = "tree-item-demo-0";
        let group = BrowseScope::Group("Lab".into());

        // The arrow controls visibility alone. Clicking the folder for the
        // first time selects it and reveals its one saved connection.
        click(&mut rt, "toggle-group-Lab");
        assert_eq!(rt.state.browse_scope, BrowseScope::All);
        assert!(rt.find(leaf).is_none());
        click(&mut rt, row);
        assert_eq!(rt.state.browse_scope, group);
        assert!(rt.find(leaf).is_some());
        click(&mut rt, leaf);
        assert_eq!(rt.state.connection_table.cursor(), Some("demo-0"));
        let [x, y, width, height] = bounds(&rt, row);
        for (offset, visible) in [(35., false), (13., true), (width - 6., false), (35., true)] {
            // Exercise the text, folder icon and trailing blank space, not
            // just the disclosure caret or the centre of the layout box.
            click_at(&mut rt, x + offset, y + height / 2.);
            assert_eq!(rt.find(leaf).is_some(), visible, "folder at {size:?}");
            assert_eq!(rt.state.browse_scope, group);
            assert_eq!(
                rt.state.connection_table.cursor(),
                None,
                "folder navigation must clear the stale table cursor"
            );
            assert_eq!(rt.state.connection_table.selected_len(), 0);
            assert!(rt.find("connect-demo-0").is_some());
            assert!(rt.find("connect-demo-1").is_none());
            assert!(rt.state.open_tabs.is_empty());
        }
    }
}

#[test]
fn folder_clicks_keep_child_folds_and_protocol_views_independent() {
    let mut s = fixture();
    s.preview_drop(false);
    s.drag_over_group = None;
    let mut rt = layout(s, (1350., 850.), 1.25);
    let parent = "tree-folder-group-示例项目";
    let child = "tree-folder-group-开发";
    let has_leaf = |rt: &Runtime<State>| {
        rt.elements().iter().any(|e| {
            e.path.contains("branch-group-开发/") && e.key.as_deref() == Some("tree-item-demo-1")
        })
    };
    click(&mut rt, child);
    assert!(has_leaf(&rt));
    click(&mut rt, child);
    assert!(!has_leaf(&rt));
    click(&mut rt, parent);
    assert!(rt.find(child).is_some());
    click(&mut rt, parent);
    assert!(rt.find(child).is_none());
    click(&mut rt, "protocol-VNC");
    click(&mut rt, "protocol-SSH");
    assert!(rt.find(child).is_none());
    click(&mut rt, parent);
    assert!(rt.find(child).is_some());
    assert!(!has_leaf(&rt));
    click(&mut rt, "toggle-group-开发");
    assert!(has_leaf(&rt));
    assert_eq!(rt.state.browse_scope, BrowseScope::Group("示例项目".into()));
    click(&mut rt, "tree-folder-recent");
    let recent_height = bounds(&rt, "branch-recent")[3];
    click(&mut rt, "tree-folder-recent");
    assert!(bounds(&rt, "branch-recent")[3] < recent_height);
    assert_eq!(rt.state.browse_scope, BrowseScope::Recent);
    click(&mut rt, "tree-folder-recent");
    assert_eq!(bounds(&rt, "branch-recent")[3], recent_height);
}

#[test]
fn long_press_drags_a_real_tree_item_into_another_group() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = isolated_fixture(dir.path());
    s.preview_drop(false);
    s.drag_over_group = None;
    let mut rt = layout(s, (1350., 850.), 1.25);
    click(&mut rt, "toggle-group-开发");
    let [x, y, w, h] = rt
        .elements()
        .into_iter()
        .find(|e| {
            e.path.contains("branch-group-示例项目") && e.key.as_deref() == Some("tree-item-demo-0")
        })
        .expect("source item in group")
        .rect;
    let (x, y) = (x + w * 0.5, y + h * 0.5);
    let (dx, dy) = rt.find("tree-folder-group-开发").unwrap();
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    for _ in 0..32 {
        rt.frame(1. / 60.);
    }
    rt.pointer_move(x + 12., y);
    assert!(rt.is_app_dragging());
    rt.pointer_move(dx, dy);
    frames(&mut rt);
    assert_eq!(rt.state.drag_over_group.as_deref(), Some("开发"));
    assert_ne!(
        rt.elements().into_iter().find(|e| e.key.as_deref() == Some("tree-folder-group-开发")).unwrap().fill,
        theme::selected(),
        "a drop cue cannot look like a second navigation selection",
    );
    rt.pointer_up(dx, dy);
    frames(&mut rt);
    assert!(!rt.is_app_dragging());
    assert_eq!(rt.state.store.borrow().get("demo-0").unwrap().group, "开发");
    assert_eq!(rt.state.browse_scope, BrowseScope::Group("开发".into()));
    assert_eq!(rt.state.connection_table.cursor(), Some("demo-0"));
    assert!(rt.state.drag_over_group.is_none());
    let moved_visible = |rt: &Runtime<State>| {
        rt.elements().iter().any(|e| {
            e.path.contains("branch-group-开发/") && e.key.as_deref() == Some("tree-item-demo-0")
        })
    };
    assert!(moved_visible(&rt));
    click(&mut rt, "tree-folder-group-开发");
    assert!(!moved_visible(&rt));
    assert!(rt.find("connect-demo-0").is_some());
}

#[test]
fn editing_the_group_reveals_the_connection_even_behind_a_collapsed_parent() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = isolated_fixture(dir.path());
    {
        let mut store = s.store.borrow_mut();
        store.cache.groups = vec!["Lab".into(), "Other".into(), "Child".into()];
        store.cache.sessions[0].group = "Lab".into();
        store.cache.group_display.insert(
            "Child".into(),
            crate::config::GroupDisplay {
                parent: "Other".into(),
                color: None,
            },
        );
        store.cache.session_recent.clear();
        store.save().unwrap();
    }
    s.refresh();
    let mut rt = layout(s, (1360., 860.), 1.25);
    click(&mut rt, "tree-folder-group-Lab");
    click(&mut rt, "toggle-group-Other");
    click(&mut rt, "edit-demo-0");
    click(&mut rt, "choose-group-trigger");
    click_label(&mut rt, "choose-group", "Child");
    click(&mut rt, "editor-save");
    assert!(!rt.state.editor.open);
    assert_eq!(
        rt.state.store.borrow().get("demo-0").unwrap().group,
        "Child"
    );
    assert!(rt.find("connect-demo-0").is_some());
    assert_eq!(rt.state.connection_table.cursor(), Some("demo-0"));
    super::tree_selection::assert_only(&mut rt, "/branch-group-Child/", "tree-item-demo-0");
}

#[test]
fn explicit_ssh_proxy_cannot_be_cleared_by_toggling_direct() {
    let dir = tempfile::tempdir().unwrap();
    let state = isolated_fixture(dir.path());
    let address = "socks5://local-test.invalid:9050";
    state.store.borrow_mut().cache.sessions[0].proxy = address.into();
    let mut rt = layout(state, (700., 500.), 1.25);
    click(&mut rt, "edit-demo-0");
    click(&mut rt, "editor-代理设置");
    let [x, y, w, h] = bounds(&rt, "ssh-disable-proxy");
    click_at(&mut rt, x + w / 2., y + h / 2.);
    click(&mut rt, "editor-save");
    assert!(!rt.state.editor.open);
    let store = rt.state.store.borrow();
    let saved = store.get("demo-0").unwrap();
    assert!(!saved.ssh_options.disable_proxy);
    assert_eq!(saved.proxy, address);
}

#[test]
fn ssh_editor_saves_transport_fields_and_keeps_the_original_on_cancel() {
    let dir = tempfile::tempdir().unwrap();
    let state = isolated_fixture(dir.path());
    let mut rt = layout(state, (700., 500.), 1.25);
    click(&mut rt, "edit-demo-0");
    click(&mut rt, "editor-连接设置");
    for (key, value) in [("ssh-connect-timeout", "6000"), ("ssh-keepalive", "4500")] {
        click(&mut rt, key);
        for digit in value.chars() {
            rt.key(KeyEvent::from(Key::Text(digit.to_string())));
        }
        frames(&mut rt);
    }
    click(&mut rt, "editor-代理设置");
    click(&mut rt, "ssh-disable-proxy");
    click(&mut rt, "editor-其他设置");
    click(&mut rt, "ssh-terminal-type-trigger");
    click_label(&mut rt, "ssh-terminal-type", "screen");
    click(&mut rt, "editor-save");
    assert!(!rt.state.editor.open);
    let read = |rt: &Runtime<State>| {
        rt.state.store.borrow().get("demo-0").unwrap().ssh_options.clone()
    };
    let saved = read(&rt);
    assert_eq!(saved.term, "screen");
    assert_eq!(saved.connect_timeout_ms, Some(6000));
    assert_eq!(saved.keepalive_ms, Some(4500));
    assert!(saved.disable_proxy);
    click(&mut rt, "edit-demo-0");
    click(&mut rt, "editor-代理设置");
    click(&mut rt, "ssh-disable-proxy");
    click(&mut rt, "editor-cancel");
    assert_eq!(read(&rt), saved);
}

#[test]
fn automation_dialog_copies_only_launch_arguments_and_commits_on_save() {
    let directory = tempfile::tempdir().unwrap();
    let s = isolated_fixture(directory.path());
    {
        let mut store = s.store.borrow_mut();
        store.set_mcp_enabled(false);
        store.set_mcp_access_mode(crate::config::McpAccessMode::Restricted);
        store.set_mcp_allow_commands(false);
        store.save().unwrap();
    }
    let mut rt = layout(s, (1280., 840.), 1.25);
    click(&mut rt, "menu-settings-trigger");
    click(&mut rt, "settings-integration");
    click(&mut rt, "copy-cli");
    let cli = rt.take_copy_request().expect("CLI command");
    assert!(cli.contains("--data-dir") && cli.ends_with(" cli help"));
    assert!(rt.complete_copy(cli.id().unwrap(), Ok(())));
    frames(&mut rt);
    click(&mut rt, "copy-mcp");
    let config = rt.take_copy_request().expect("MCP configuration");
    let value: serde_json::Value = serde_json::from_str(config.content().text()).unwrap();
    assert_eq!(value.as_object().unwrap().len(), 1);
    let server = &value["mcpServers"]["xenterm"];
    assert_eq!(server.as_object().unwrap().len(), 2);
    let executable = std::path::Path::new(server["command"].as_str().unwrap());
    assert_eq!(
        executable.canonicalize().unwrap(),
        std::env::current_exe().unwrap().canonicalize().unwrap()
    );
    let args = server["args"].as_array().unwrap();
    assert_eq!(args.len(), 4);
    assert_eq!(args[0], "--data-dir");
    assert_eq!(
        std::path::Path::new(args[1].as_str().unwrap())
            .canonicalize()
            .unwrap(),
        directory.path().canonicalize().unwrap()
    );
    assert_eq!(args[2], "mcp");
    assert_eq!(args[3], "serve");
    assert!(rt.complete_copy(config.id().unwrap(), Ok(())));
    frames(&mut rt);
    click(&mut rt, "ai-enabled");
    click(&mut rt, "ai-commands");
    assert!(!rt.state.store.borrow().mcp_enabled());
    click(&mut rt, "ai-cancel");
    assert!(!rt.state.store.borrow().mcp_enabled());
    click(&mut rt, "menu-automation-trigger");
    click(&mut rt, "automation-settings");
    click(&mut rt, "ai-enabled");
    click(&mut rt, "ai-files");
    click(&mut rt, "ai-save");
    assert!(rt.find("integration-dialog").is_none());
    assert!(rt.state.store.borrow().mcp_enabled());
    assert!(!rt.state.store.borrow().mcp_allow_commands());
    assert_eq!(
        rt.state.store.borrow().mcp_access_mode(),
        crate::config::McpAccessMode::Restricted
    );
    // A rejected write must restore the active policy without widening it.
    let blocked = directory.path().join("not-a-file");
    std::fs::create_dir(&blocked).unwrap();
    rt.state.store.borrow_mut().path = blocked;
    click(&mut rt, "menu-automation-trigger");
    click(&mut rt, "automation-settings");
    click(&mut rt, "ai-full");
    click(&mut rt, "ai-save");
    assert!(rt.find("integration-dialog").is_some());
    assert!(!rt.state.store.borrow().mcp_allow_commands());
    assert_eq!(
        rt.state.store.borrow().mcp_access_mode(),
        crate::config::McpAccessMode::Restricted
    );
}

#[test]
fn native_command_shortcuts_target_the_active_panel_and_resize_one_tab() {
    fn key(rt: &mut Runtime<State>, ch: char, shift: bool) {
        let mut event = KeyEvent::from(Key::Command(ch));
        event.mods.ctrl = true;
        event.mods.cmd = true;
        event.mods.shift = shift;
        rt.key(event);
        frames(rt);
    }
    let mut rt = layout(fixture(), (1480., 860.), 1.25);
    key(&mut rt, 'k', false);
    assert!(rt.find("global-query").is_some());
    rt.key(KeyEvent::from(Key::Escape));
    frames(&mut rt);
    click(&mut rt, "new-connection");
    key(&mut rt, 'k', false);
    assert!(rt.state.editor.open && !rt.state.search_open());
    let mut s = fixture();
    demo_terminal(&mut s);
    let mut rt = layout(s, (1480., 860.), 1.25);
    click(&mut rt, "terminal-surface");
    let initial = rt.state.terminal_sizes["demo-0"];
    let base = rt.state.terminal_font_size();
    key(&mut rt, '=', false);
    assert_eq!(rt.state.terminal_font_size(), base + 1);
    assert!(rt.state.terminal_sizes["demo-0"].0 < initial.0);
    assert!(rt.find("terminal-zoom-reset").is_some());
    click(&mut rt, "t-demo-1");
    assert_eq!(rt.state.terminal_font_size(), base);
    click(&mut rt, "t-demo-0");
    assert_eq!(rt.state.terminal_font_size(), base + 1);
    click(&mut rt, "terminal-zoom-reset");
    assert_eq!(rt.state.terminal_sizes["demo-0"], initial);
    assert!(rt.find("terminal-zoom-reset").is_none());
    key(&mut rt, 'f', false);
    assert!(rt.find("terminal-find").is_some());
    rt.key(KeyEvent::from(Key::Escape));
    frames(&mut rt);
    assert!(rt.find("terminal-find").is_none());
    key(&mut rt, 'f', true);
    assert!(rt.find("global-query").is_some());
}

#[test]
fn disconnect_clears_only_its_own_active_ime_composition() {
    let mut s = fixture();
    demo_terminal(&mut s);
    let start = |s: &mut State, id: &str| {
        let generation = uuid::Uuid::new_v4();
        s.session_aux.entry(id.into()).or_default().generation = generation;
        s.handles.insert(
            id.into(),
            SessionHandle {
                tab_id: id.into(),
                commands: tokio::sync::mpsc::unbounded_channel().0,
                join: s.runtime.spawn(async {}),
            },
        );
        generation
    };
    let current = start(&mut s, "demo-0");
    let other = start(&mut s, "demo-1");
    let mut rt = layout(s, (1480., 860.), 1.25);
    click(&mut rt, "t-demo-1");
    click(&mut rt, "t-demo-0");
    let close = |rt: &mut Runtime<State>, id: &str, generation| {
        rt.state
            .apply_session_event(id, generation, SessionEvent::Closed("offline".into()));
        frames(rt);
    };
    assert!(rt.state.handle_ime(&Ime::Preedit("zhong".into(), None, vec![])));
    frames(&mut rt);
    assert!(rt.find("ime-preview").is_some());
    close(&mut rt, "demo-1", other);
    assert_eq!(rt.state.ime_preedit, "zhong");
    assert!(rt.find("ime-preview").is_some());
    close(&mut rt, "demo-0", current);
    assert!(rt.state.layout.disconnected.contains_key("demo-0"));
    assert!(rt.state.ime_preedit.is_empty());
    assert!(rt.find("ime-preview").is_none());
    rt.state.handle_ime(&Ime::Disabled);
    rt.state.layout.disconnected.remove("demo-0");
    start(&mut rt.state, "demo-0");
    click(&mut rt, "terminal-surface");
    assert!(rt.state.handle_ime(&Ime::Preedit("wen".into(), None, vec![])));
    close(&mut rt, "demo-0", current);
    assert_eq!(rt.state.ime_preedit, "wen");
    assert!(rt.find("ime-preview").is_some());
}

#[test]
fn session_tabs_keep_command_and_find_drafts_with_their_terminal() {
    let mut s = fixture();
    demo_terminal(&mut s);
    for key in ["demo-0", "demo-1"] {
        s.session_aux.entry(key.to_string()).or_default().generation = uuid::Uuid::new_v4();
    }
    let mut rt = layout(s, (1480., 860.), 1.25);
    let type_into = |rt: &mut Runtime<State>, id, input: &str| {
        click(rt, id);
        for c in input.chars() {
            rt.key(KeyEvent::from(Key::Text(c.to_string())));
        }
        frames(rt);
    };
    click(&mut rt, "command-toggle");
    type_into(&mut rt, "command-input", "echo alpha");
    click(&mut rt, "find-toggle");
    type_into(&mut rt, "terminal-find", "README");
    assert_eq!(
        rt.state.active_aux().unwrap().command_edit.text,
        "echo alpha"
    );
    assert_eq!(
        rt.state
            .active_aux()
            .unwrap()
            .find_edit
            .as_ref()
            .unwrap()
            .text,
        "README"
    );
    click(&mut rt, "t-demo-1");
    assert_eq!(rt.state.selected.as_deref(), Some("demo-1"));
    assert!(rt.find("command-input").is_none());
    assert!(rt.find("terminal-find").is_none());
    click(&mut rt, "command-toggle");
    type_into(&mut rt, "command-input", "echo beta");
    click(&mut rt, "t-demo-0");
    assert!(rt.find("terminal-find").is_some() && rt.find("command-input").is_some());
    assert_eq!(
        rt.state.active_aux().unwrap().command_edit.text,
        "echo alpha"
    );
    assert_eq!(
        rt.state
            .active_aux()
            .unwrap()
            .find_edit
            .as_ref()
            .unwrap()
            .text,
        "README"
    );
    click(&mut rt, "close-current-terminal");
    assert_eq!(
        rt.state.active_aux().unwrap().command_edit.text,
        "echo beta"
    );
    assert!(rt.find("terminal-find").is_none());
    assert!(!rt.state.session_aux.contains_key("demo-0"));
}

#[test]
fn quick_command_manager_shows_entries_and_returns_from_edit() {
    let mut s = fixture();
    demo_terminal(&mut s);
    s.layout.preview_shortcuts();
    quick::preview(&mut s, "quick-manage");
    let mut rt = layout(s, (1110., 700.), 1.25);
    let [_, top, _, height] = bounds(&rt, "quick-list");
    assert!(height > 100., "quick manager collapsed to {height}pt");
    let [_, fy, _, fh] = bounds(&rt, "quick-fill-0");
    assert!(
        fy >= top && fy + fh <= top + height,
        "first command must be visible"
    );
    click_label(&mut rt, "quick-list", "当前目录");
    assert!(rt.find("quick-name").is_some());
    rt.key(KeyEvent::from(Key::Escape));
    frames(&mut rt);
    assert!(rt.find("quick-list").is_some());
}
