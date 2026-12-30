//! Minimum-size desktop contract measured on the native client. Smaller
//! viewports in other tests cover transient or embedded surfaces only.
use super::interactions::{click, frames, Language};
use super::*;

#[test]
fn ssh_form_scrolls_without_replacing_fields_or_moving_its_actions() {
    for code in ["zh", "en"] {
        let _language = Language::set(code);
        for (w, h, dpi) in [(700., 500., 1.25), (700., 840., 1.), (1420., 920., 1.5)] {
            let mut state = fixture();
            state.open_connection_editor();
            let mut rt = layout(state, (w, h), dpi);
            let body = "editor-body-基本信息";
            let y = bounds(&rt, body)[1];
            let fixed = [
                "editor-title",
                "editor-test",
                "editor-cancel",
                "editor-save",
                "editor-navigation",
            ];
            let frame = fixed.map(|key| in_view(&rt, key, w, h));
            if w == 700. && h == 840. {
                for (key, expected) in [
                    ("connection-editor-overlay", [8., 91.5, 684., 657.]),
                    ("editor-test", [24., 700.5, 88., 32.]),
                    ("editor-cancel", [491., 700.5, 88., 32.]),
                    ("editor-save", [587., 700.5, 88., 32.]),
                    ("connection-name", [395., 166., 248., 32.]),
                    ("connection-host", [395., 287., 160., 32.]),
                    ("connection-port", [563., 287., 80., 32.]),
                    ("connection-user", [395., 447., 120., 32.]),
                    ("connection-secret", [523., 447., 120., 32.]),
                    ("connection-note", [395., 519., 248., 72.]),
                ] {
                    let actual = bounds(&rt, key);
                    for (a, b) in actual.into_iter().zip(expected) {
                        assert!(
                            (a - b).abs() <= 1.6,
                            "{code}: {key} {actual:?}, expected {expected:?}"
                        );
                    }
                }
            }
            click(&mut rt, "connection-name");
            rt.key(KeyEvent::from(Key::Text("Draft-A".into())));
            frames(&mut rt);
            for section in [
                "连接设置",
                "代理设置",
                "跳板机",
                "其他设置",
                "初始化",
                "高级设置",
                "基本信息",
            ] {
                click(&mut rt, &format!("editor-{section}"));
                let start = bounds(&rt, &format!("ssh-section-{section}"))[1];
                assert!(
                    (start - y).abs() < 1.1,
                    "{code} at {w} × {h}: {section} at {start}, wanted {y}"
                );
                assert_eq!(fixed.map(|key| bounds(&rt, key)), frame);
            }
            assert!(
                rt.elements()
                    .iter()
                    .any(|e| e.text.as_deref() == Some("Draft-A")),
                "draft lost at {w}"
            );
            let [x, top, wide, high] = bounds(&rt, body);
            rt.wheel(x + wide * 0.6, top + high * 0.6, -680.);
            frames(&mut rt);
            assert!(rt.scroll_offset_f64(body).unwrap().1 > 0.);
            assert_eq!(fixed.map(|key| bounds(&rt, key)), frame);
            click(&mut rt, "editor-cancel");
            assert!(!rt.state.editor.open);
        }
    }
}

fn in_view(rt: &Runtime<State>, key: &str, w: f32, h: f32) -> [f32; 4] {
    let rect @ [x, y, width, height] = bounds(rt, key);
    assert!(
        x >= -0.1
            && y >= -0.1
            && width > 0.
            && height > 0.
            && x + width <= w + 0.3
            && y + height <= h + 0.3,
        "{key} {rect:?} outside {w} × {h}"
    );
    rect
}

#[test]
fn smallest_desktop_preserves_tree_search_and_pinned_actions() {
    for code in ["zh", "en"] {
        let _language = Language::set(code);
        for scale in [1., 1.25, 1.5, 1.75, 2.] {
            let mut rt = layout(fixture(), (700., 500.), scale);
            for w in [700., 701., 810., 889., 890., 1024., 1536., 700.] {
                rt.set_viewport((w, 500.), scale);
                frames(&mut rt);
                let sidebar = in_view(&rt, "manager-sidebar", w, 500.)[2];
                assert!((sidebar - w * 0.2).abs() < 1.1, "{w}: {sidebar}");
                for keys in [
                    &["collapse-tree", "tree-refresh", "tree-new-group"][..],
                    &[
                        "current-scope",
                        "manager-search",
                        "manager-refresh",
                        "toggle-addresses",
                        "new-connection",
                        "local-repository",
                        "cloud-repository",
                    ][..],
                    &[
                        "table-check-all",
                        "connect-demo-0",
                        "edit-demo-0",
                        "session-actions-demo-0-trigger",
                    ][..],
                    &[
                        "protocol-SSH",
                        "protocol-RDP",
                        "protocol-Telnet",
                        "protocol-隧道",
                        "protocol-VNC",
                        "manage-protocols",
                        "import-connections",
                        "export-connections",
                    ][..],
                    &[
                        "show-manager",
                        "menu-terminals-trigger",
                        "menu-commands-trigger",
                        "menu-tools-trigger",
                        "menu-tabs-trigger",
                        "global-search",
                        "menu-automation-trigger",
                        "menu-profile-trigger",
                        "menu-settings-trigger",
                    ][..],
                ] {
                    let mut end = 0.;
                    for key in keys {
                        let [x, _, width, _] = in_view(&rt, key, w, 500.);
                        assert!(
                            x >= end - 0.2,
                            "{code}@{scale} {w} {key} starts at {x} before {end}"
                        );
                        end = x + width;
                    }
                    if keys[0] == "collapse-tree" {
                        assert!(
                            end <= sidebar,
                            "{code} group tools overflow at {w}: {end} / {sidebar}"
                        );
                    }
                }
                assert!(bounds(&rt, "manager-search")[2] >= 130.);
                let [x, y, cw, ch] = bounds(&rt, "connect-demo-0");
                assert!((ch - 32.).abs() <= 0.1 && (y - 194.).abs() <= 1.);
                assert!((cw - if code == "zh" { 49.6 } else { 68. }).abs() < 0.1);
                assert!(x >= w - 230.);
            }
        }
    }
}

pub(super) fn scroll_data_columns(rt: &mut Runtime<State>) {
    // The scroll bar is deliberately draggable, including with both ends frozen.
    let [x, y, w, h] = bounds(rt, "connection-table-frame");
    let y = y + h - 4.;
    let at = x + w * 0.25;
    rt.pointer_move(at, y);
    frames(rt);
    rt.pointer_down(at, y);
    rt.pointer_move(x + w * 0.87, y);
    rt.pointer_up(x + w * 0.87, y);
    frames(rt);
}

#[test]
fn data_columns_scroll_between_two_stationary_action_bands() {
    let _lang = Language::set("zh");
    let mut rt = layout(fixture(), (700., 500.), 1.25);
    let pinned = [
        "table-check-all",
        "connect-demo-0",
        "edit-demo-0",
        "session-actions-demo-0-trigger",
    ];
    let before = pinned.map(|key| bounds(&rt, key));
    let offset = |rt: &Runtime<State>| rt.scroll_offset_f64("viewport").expect("table viewport").0;
    assert_eq!(offset(&rt), 0.);
    let max = rt.scroll_max_f64("viewport").unwrap().0;
    assert!(max > 400., "all columns must stay mounted: {max}");
    scroll_data_columns(&mut rt);
    let moved = offset(&rt);
    assert!(moved > 300., "thumb failed to move: {moved} of {max}");
    assert_eq!(before, pinned.map(|key| bounds(&rt, key)));
    click(&mut rt, "collapse-tree");
    assert!(rt.find("manager-sidebar").is_none());
    assert!(offset(&rt) > 0.);
    click(&mut rt, "show-sidebar");
    assert_eq!(bounds(&rt, "manager-sidebar")[2], 140.);
    assert!(offset(&rt) > 0.);
    click(&mut rt, "edit-demo-0");
    assert!(rt.state.editor.open);
    click(&mut rt, "editor-close");
    click(&mut rt, "table-check-all");
    assert!(rt.find("batch-toolbar").is_some());
    click(&mut rt, "batch-clear");
    assert!(rt.find("batch-toolbar").is_none());
}

#[test]
fn a_long_folder_name_never_hides_the_session_count() {
    let group = "确认分组里的连接数量非常重要 · Very long folder name";
    for code in ["zh", "en"] {
        let _language = Language::set(code);
        let mut s = tree_selection::duplicates();
        {
            let mut store = s.store.borrow_mut();
            store.cache.groups.push(group.into());
            for session in &mut store.cache.sessions {
                session.group = group.into();
            }
        }
        s.refresh();
        let rt = layout(s, (700., 740.), 1.25);
        for kind in ["recent", "frequent", "favorites", &format!("group-{group}")] {
            let [x, y, w, h] = bounds(&rt, &format!("tree-folder-{kind}"));
            let [left, top, width, height] = bounds(&rt, &format!("tree-count-{kind}"));
            assert!(
                width >= 12. && left + width <= x + w + 0.2,
                "{code} {kind} count overhang: {left}+{width} vs {x}+{w}"
            );
            assert!(top >= y && top + height <= y + h);
        }
    }
}

#[test]
fn grouped_search_keeps_room_for_a_hint_and_the_repository_actions() {
    for code in ["zh", "en"] {
        let _language = Language::set(code);
        for saved_width in [None, Some(472.)] {
            let mut s = tree_selection::duplicates();
            if saved_width.is_some() {
                s.store.borrow_mut().cache.connection_center =
                    Some(crate::config::ConnectionCenterDisplay {
                        sidebar_width: saved_width,
                        ..Default::default()
                    });
                s.load_manager_display();
            }
            let mut rt = layout(s, (700., 500.), 1.25);
            for width in [700., 775., 784., 810., 826., 960., 1100.] {
                rt.set_viewport((width, 500.), 1.25);
                frames(&mut rt);
                let mut end = 0.;
                for key in [
                    "current-scope",
                    "manager-search",
                    "group-search-scope",
                    "manager-refresh",
                    "toggle-addresses",
                    "new-connection",
                    "local-repository",
                    "cloud-repository",
                ] {
                    let [x, _, w, _] = in_view(&rt, key, width, 500.);
                    assert!(x >= end - 0.2, "{code} {key} overlaps at {width}");
                    end = x + w;
                }
                let inner = rt
                    .elements()
                    .into_iter()
                    .find(|el| {
                        el.path.contains("manager-search/") && el.key.as_deref() == Some("input")
                    })
                    .expect("group search editor");
                assert!(inner.rect[2] >= 42., "{code} {width} {:?}", inner.rect);
            }
            click(&mut rt, "local-repository");
            assert_eq!(rt.state.browse_scope, BrowseScope::All);
        }
    }
}

#[test]
fn shrinking_clamps_an_explicit_tree_width_without_forgetting_it() {
    let mut state = fixture();
    state.store.borrow_mut().cache.connection_center =
        Some(crate::config::ConnectionCenterDisplay {
            sidebar_width: Some(472.),
            ..Default::default()
        });
    state.load_manager_display();
    let mut rt = layout(state, (1600., 800.), 1.5);
    for (w, expect) in [(1600., 472.), (700., 200.), (1600., 472.)] {
        rt.set_viewport((w, 500.), 1.5);
        frames(&mut rt);
        assert_eq!(bounds(&rt, "manager-sidebar")[2], expect);
        assert_eq!(
            rt.state
                .store
                .borrow()
                .cache
                .connection_center
                .as_ref()
                .unwrap()
                .sidebar_width,
            Some(472.)
        );
        for key in [
            "collapse-tree",
            "tree-new-group",
            "new-connection",
            "manager-search",
            "table-check-all",
            "connect-demo-0",
            "edit-demo-0",
            "session-actions-demo-0-trigger",
        ] {
            in_view(&rt, key, w, 500.);
        }
    }
}
