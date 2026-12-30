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

fn click_label(rt: &mut Runtime<State>, scope: &str, label: &str) {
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
fn long_press_drags_a_real_tree_item_into_another_group() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = isolated_fixture(dir.path());
    s.preview_drop(false);
    s.drag_over_group = None;
    let mut rt = layout(s, (1350., 850.), 1.25);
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
    rt.pointer_up(dx, dy);
    frames(&mut rt);
    assert!(!rt.is_app_dragging());
    assert_eq!(rt.state.store.borrow().get("demo-0").unwrap().group, "开发");
    assert_eq!(rt.state.browse_scope, BrowseScope::Group("开发".into()));
    assert_eq!(rt.state.connection_table.cursor(), Some("demo-0"));
    assert!(rt.state.drag_over_group.is_none());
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
