//! One session can occur in the saved folder and three virtual folders.
//! Exercise actual pointer input, inspect the full paths and rendered fills.
use super::interactions::{click, click_at, frames};
use super::*;

pub(super) fn duplicates() -> State {
    let mut s = fixture();
    {
        let mut store = s.store.borrow_mut();
        let day = chrono::Utc::now().timestamp().div_euclid(86400);
        store.cache.groups = vec!["Lab".into(), "Other".into()];
        store.cache.sessions[0].group = "Lab".into();
        store.cache.sessions[1].group = "Lab".into();
        store.cache.sessions[2].group = "Other".into();
        store.cache.session_recent = vec!["demo-0".into(), "demo-1".into()];
        store.cache.session_favorites = vec!["demo-0".into()];
        store
            .cache
            .connection_counts
            .insert("demo-0".into(), vec![(day, 2)]);
    }
    s.refresh();
    s.set_scope(BrowseScope::Group("Lab".into()));
    s
}

fn path_click(rt: &mut Runtime<State>, branch: &str, suffix: &str) {
    let [x, y, w, h] = rt
        .elements()
        .into_iter()
        .find(|e| e.path.contains(branch) && e.path.ends_with(suffix) && !e.exiting)
        .unwrap_or_else(|| panic!("missing {branch} {suffix}"))
        .rect;
    click_at(rt, x + w / 2., y + h / 2.);
}

pub(super) fn preview(rt: &mut Runtime<State>, name: &str) {
    pick(rt, "group-Lab", "demo-0");
    match name {
        "tree-selected-recent" => {
            pick(rt, "recent", "demo-0");
            assert_only(rt, "/branch-recent/", "tree-item-demo-0");
        }
        "tree-selected-row" => {
            path_click(rt, "/rows/demo-1/", "/name");
            assert_only(rt, "/branch-group-Lab/", "tree-item-demo-1");
        }
        "tree-selected-folded" => {
            click(rt, "tree-folder-group-Lab");
            assert_only(rt, "", "tree-folder-group-Lab");
        }
        "tree-selected-batch" => {
            click(rt, "table-check-all");
            assert_only(rt, "", "tree-folder-group-Lab");
        }
        _ => assert_only(rt, "/branch-group-Lab/", "tree-item-demo-0"),
    }
}

pub(super) fn assert_marker_pixels(rt: &Runtime<State>, rgba: &[u8], w: usize, scale: f32) {
    // Count wide strips of the actual highlight colour. Icons, letters and
    // the green Connect buttons should never count as a focused tree row.
    let [_, _, sidebar, _] = bounds(rt, "manager-sidebar");
    let mut strips = 0;
    let mut previous = false;
    for line in rgba.chunks_exact(w * 4) {
        let pixels = line
            .chunks_exact(4)
            .take((sidebar * scale) as usize)
            .filter(|px| {
                px[0].abs_diff(32) <= 1 && px[1].abs_diff(71) <= 1 && px[2].abs_diff(48) <= 1
            })
            .count();
        let lit = pixels as f32 >= 28. * scale;
        if lit && !previous {
            strips += 1;
        }
        previous = lit;
    }
    assert_eq!(
        strips, 1,
        "the tree must contain exactly one green navigation band"
    );
    let [x, y, width, height] = bounds(rt, "connection-table-frame");
    let mut table_green = 0;
    for line in rgba
        .chunks_exact(w * 4)
        .skip((y * scale) as usize)
        .take((height * scale) as usize)
    {
        let count = line
            .chunks_exact(4)
            .skip((x * scale) as usize)
            .take((width * scale) as usize)
            .filter(|px| px[..3] == [32, 71, 48])
            .count();
        table_green = table_green.max(count);
    }
    assert!(
        table_green < 100,
        "table selection competes with the active tree path"
    );
}

#[test]
fn aliases_do_not_revive_on_a_different_protocol_or_another_session() {
    let mut rt = layout(duplicates(), (1650., 1050.), 1.25);
    pick(&mut rt, "recent", "demo-0");
    click(&mut rt, "protocol-VNC");
    assert_only(&mut rt, "", "tree-all");
    click(&mut rt, "protocol-SSH");
    assert_only(&mut rt, "/branch-recent/", "tree-item-demo-0");
    path_click(&mut rt, "/rows/demo-1/", "/name");
    assert_only(&mut rt, "/branch-group-Lab/", "tree-item-demo-1");
    click(&mut rt, "tree-all");
    path_click(&mut rt, "/rows/demo-0/", "/name");
    assert_only(&mut rt, "/branch-group-Lab/", "tree-item-demo-0");
}

#[test]
fn hidden_leaf_moves_to_its_visible_ancestor_and_returns_after_expanding() {
    let state = duplicates();
    state.store.borrow_mut().cache.group_display.insert(
        "Lab".into(),
        crate::config::GroupDisplay {
            parent: "Other".into(),
            color: None,
        },
    );
    let mut rt = layout(state, (1650., 1050.), 1.25);
    pick(&mut rt, "group-Lab", "demo-0");
    click(&mut rt, "toggle-group-Lab");
    click(&mut rt, "toggle-group-Other");
    assert_only(&mut rt, "", "tree-folder-group-Other");
    click(&mut rt, "toggle-group-Other");
    assert_only(&mut rt, "", "tree-folder-group-Lab");
    click(&mut rt, "toggle-group-Lab");
    assert!(rt.find("tree-item-demo-0").is_some());
    assert_only(&mut rt, "", "tree-folder-group-Lab");
    assert_eq!(rt.state.connection_table.cursor(), None);
}

#[test]
fn removed_favorite_has_no_ghost_selection() {
    let dir = tempfile::tempdir().unwrap();
    let s = duplicates();
    {
        let mut store = s.store.borrow_mut();
        store.path = dir.path().join("sessions.db");
        store.saved_state = Mutex::new(SavedState::default()).into();
        store.save().unwrap();
    }
    let mut rt = layout(s, (1650., 1050.), 1.25);
    click(&mut rt, "tree-folder-favorites");
    pick(&mut rt, "favorites", "demo-0");
    path_click(&mut rt, "/rows/demo-0/", "/favorite");
    assert!(rt.find("connect-demo-0").is_none());
    assert_only(&mut rt, "", "tree-folder-favorites");
    assert_eq!(rt.state.connection_table.cursor(), None);
    assert_eq!(rt.state.connection_table.selected_len(), 0);
    assert_eq!(rt.state.connection_table.anchor(), None);
    rt.key(KeyEvent::from(Key::Enter));
    frames(&mut rt);
    assert!(rt.state.open_tabs.is_empty());
}

#[test]
fn returning_to_a_protocol_does_not_restore_rows_without_the_batch_controls() {
    use rune::{Mods, PhysicalInput};
    let mut rt = layout(duplicates(), (1650., 1050.), 1.25);
    path_click(&mut rt, "/rows/demo-0/", "/name");
    rt.physical_input(PhysicalInput::Modifiers(Mods {
        shift: true,
        ..Mods::default()
    }));
    path_click(&mut rt, "/rows/demo-1/", "/name");
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    frames(&mut rt);
    assert_eq!(rt.state.connection_table.selected_len(), 2);
    assert!(rt.find("batch-toolbar").is_some());
    click(&mut rt, "protocol-VNC");
    click(&mut rt, "protocol-SSH");
    assert!(rt.find("batch-toolbar").is_none());
    assert_eq!(rt.state.connection_table.selected_len(), 0);
    assert_eq!(rt.state.connection_table.cursor(), None);
    assert_eq!(rt.state.connection_table.anchor(), None);
    assert_only(&mut rt, "", "tree-folder-group-Lab");
}

#[test]
fn drop_into_the_current_group_exits_batch_mode_and_reveals_the_moved_row() {
    let dir = tempfile::tempdir().unwrap();
    let state = duplicates();
    {
        let mut store = state.store.borrow_mut();
        store.path = dir.path().join("sessions.db");
        store.saved_state = Mutex::new(SavedState::default()).into();
        store.save().unwrap();
    }
    let mut rt = layout(state, (1650., 1050.), 1.25);
    click(&mut rt, "table-check-all");
    assert!(rt.find("batch-toolbar").is_some());
    let (x, y) = rt.find("tree-item-demo-2").unwrap();
    let (dx, dy) = rt.find("tree-folder-group-Lab").unwrap();
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    for _ in 0..32 {
        rt.frame(1. / 60.);
    }
    rt.pointer_move(x + 12., y);
    rt.pointer_move(dx, dy);
    frames(&mut rt);
    assert!(rt.is_app_dragging());
    rt.pointer_up(dx, dy);
    frames(&mut rt);
    assert_eq!(rt.state.store.borrow().get("demo-2").unwrap().group, "Lab");
    assert!(rt.find("batch-toolbar").is_none());
    assert_eq!(rt.state.connection_table.cursor(), Some("demo-2"));
    assert_only(&mut rt, "/branch-group-Lab/", "tree-item-demo-2");
}

pub(super) fn pick(rt: &mut Runtime<State>, branch: &str, id: &str) {
    path_click(
        rt,
        &format!("/branch-{branch}/"),
        &format!("/tree-item-{id}"),
    );
}

pub(super) fn assert_only(rt: &mut Runtime<State>, expected_parent: &str, expected_key: &str) {
    rt.pointer_move(1., 1.);
    frames(rt);
    let highlighted: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| {
            e.path.contains("/connection-tree/") && !e.exiting && e.fill == theme::selected()
        })
        .filter(|e| {
            e.key.as_deref().is_some_and(|k| {
                k == "tree-all" || k.starts_with("tree-folder-") || k.starts_with("tree-item-")
            })
        })
        .map(|e| e.path)
        .collect();
    assert_eq!(
        highlighted.len(),
        1,
        "expected one navigation highlight for {expected_parent} {expected_key}, got {highlighted:?}"
    );
    let path = &highlighted[0];
    assert!(
        path.contains(expected_parent) && path.ends_with(expected_key),
        "expected {expected_parent} ... {expected_key}, got {path}"
    );
}

#[test]
fn a_connection_is_highlighted_only_where_it_was_clicked() {
    let mut rt = layout(duplicates(), (1650., 1050.), 1.25);
    assert_only(&mut rt, "", "tree-folder-group-Lab");
    for branch in ["group-Lab", "recent", "favorites", "frequent", "group-Lab"] {
        pick(&mut rt, branch, "demo-0");
        assert_only(&mut rt, &format!("branch-{branch}/"), "tree-item-demo-0");
        assert_eq!(rt.state.connection_table.cursor(), Some("demo-0"));
        assert!(rt.state.open_tabs.is_empty());
    }
    click(&mut rt, "tree-folder-group-Other");
    assert_only(&mut rt, "", "tree-folder-group-Other");
    assert!(rt.find("connect-demo-2").is_some());
}

#[test]
fn right_hand_selection_and_batch_checks_do_not_light_every_alias() {
    let mut rt = layout(duplicates(), (1650., 1050.), 1.);
    path_click(&mut rt, "/rows/demo-0/", "/name");
    assert_only(&mut rt, "/branch-group-Lab/", "tree-item-demo-0");
    click(&mut rt, "toggle-group-Lab");
    assert_only(&mut rt, "", "tree-folder-group-Lab");
    assert_eq!(rt.state.connection_table.cursor(), None);
    assert_eq!(rt.state.connection_table.selected_len(), 0);
    click(&mut rt, "toggle-group-Lab");
    assert_only(&mut rt, "", "tree-folder-group-Lab");
    click(&mut rt, "table-check-all");
    assert!(rt.find("batch-toolbar").is_some());
    click(&mut rt, "toggle-group-Lab");
    assert!(rt.find("batch-toolbar").is_none());
    assert_eq!(rt.state.connection_table.selected_len(), 0);
    assert_only(&mut rt, "", "tree-folder-group-Lab");
    click(&mut rt, "toggle-group-Lab");
    assert_only(&mut rt, "", "tree-folder-group-Lab");
    pick(&mut rt, "group-Lab", "demo-1");
    assert!(rt.find("batch-toolbar").is_none());
    assert_only(&mut rt, "/branch-group-Lab/", "tree-item-demo-1");
    click(&mut rt, "tree-all");
    assert_only(&mut rt, "", "tree-all");
}

#[test]
fn empty_space_preserves_horizontal_wheel_and_scrollbar_input() {
    let mut rt = layout(duplicates(), (700., 500.), 1.25);
    pick(&mut rt, "recent", "demo-0");
    let [x, y, width, height] = bounds(&rt, "unselect-table-background");
    let point = (x + width / 2., y + height / 2.);
    rt.pointer_move(point.0, point.1);
    rt.wheel_xy(point.0, point.1, -70., 0.);
    frames(&mut rt);
    let after_wheel = rt.scroll_offset_f64("viewport").unwrap().0;
    assert!(after_wheel > 0., "horizontal wheel was intercepted");
    minimum::scroll_data_columns(&mut rt);
    assert!(rt.scroll_offset_f64("viewport").unwrap().0 > after_wheel);
    assert_only(&mut rt, "/branch-recent/", "tree-item-demo-0");
    click_at(&mut rt, point.0, point.1);
    assert_only(&mut rt, "", "tree-folder-group-Lab");
}

#[test]
fn escape_and_empty_table_space_clear_only_the_row_selection() {
    let mut rt = layout(duplicates(), (1650., 1050.), 1.25);
    let [x, y, w, h] = bounds(&rt, "connection-table-frame");
    for via_keyboard in [true, false] {
        pick(&mut rt, "recent", "demo-1");
        assert_eq!(
            rt.state.workspace,
            Workspace::Manager,
            "click after clearing selection opened a tab"
        );
        assert!(rt.state.open_tabs.is_empty());
        assert_only(&mut rt, "/branch-recent/", "tree-item-demo-1");
        if via_keyboard {
            rt.key(KeyEvent::from(Key::Escape));
            frames(&mut rt);
        } else {
            click_at(&mut rt, x + w / 2., y + h * 0.75);
        }
        assert!(
            rt.state.connection_table.cursor().is_none(),
            "selection retained, keyboard={via_keyboard}"
        );
        assert_eq!(rt.state.workspace, Workspace::Manager);
        assert_only(&mut rt, "", "tree-folder-group-Lab");
        assert!(rt.find("connect-demo-1").is_some());
        assert!(!rt.state.editor.open);
    }
    click(&mut rt, "table-check-all");
    assert!(rt.find("batch-toolbar").is_some());
    rt.key(KeyEvent::from(Key::Escape));
    frames(&mut rt);
    assert!(rt.find("batch-toolbar").is_none());
    assert_only(&mut rt, "", "tree-folder-group-Lab");
}

#[cfg(feature = "remote-desktop")]
fn login_fixture() -> Runtime<State> {
    let mut state = duplicates();
    // An RDP session without credentials stops at the login dialog. This
    // verifies the open action without attempting any socket connection.
    {
        let mut store = state.store.borrow_mut();
        let session = &mut store.cache.sessions[0];
        session.kind = SessionKind::Rdp;
        session.port = 3389;
    }
    state.refresh();
    state.set_protocol(ProtocolPage::Rdp);
    layout(state, (1650., 1050.), 1.25)
}

#[test]
#[cfg(feature = "remote-desktop")]
fn only_a_real_double_click_can_open_the_login_after_escape() {
    let mut rt = login_fixture();
    pick(&mut rt, "recent", "demo-0");
    rt.key(KeyEvent::from(Key::Escape));
    frames(&mut rt);
    pick(&mut rt, "recent", "demo-0");
    assert!(
        rt.state.desktop_login.is_none(),
        "Escape must break the pair"
    );
    for _ in 0..65 {
        rt.frame(1. / 60.);
    }
    pick(&mut rt, "group-Lab", "demo-0");
    assert!(rt.state.desktop_login.is_none());
    pick(&mut rt, "group-Lab", "demo-0");
    assert!(
        rt.state.desktop_login.is_some(),
        "second click should open the login"
    );
    assert!(rt.state.desktop_handles.is_empty());
}

#[test]
#[cfg(feature = "remote-desktop")]
fn table_escape_also_breaks_the_double_click_pair() {
    let mut rt = login_fixture();
    path_click(&mut rt, "/rows/demo-0/", "/name");
    rt.key(KeyEvent::from(Key::Escape));
    frames(&mut rt);
    assert!(rt.state.connection_table.cursor().is_none());
    path_click(&mut rt, "/rows/demo-0/", "/name");
    assert!(
        rt.state.desktop_login.is_none(),
        "Escape did not break the table click pair"
    );
    assert_eq!(rt.state.connection_table.cursor(), Some("demo-0"));
    for _ in 0..65 {
        rt.frame(1. / 60.);
    }
    path_click(&mut rt, "/rows/demo-0/", "/name");
    path_click(&mut rt, "/rows/demo-0/", "/name");
    assert!(
        rt.state.desktop_login.is_some(),
        "table double click should open login"
    );
    assert!(rt.state.desktop_handles.is_empty());
}

#[cfg(feature = "remote-desktop")]
#[test]
fn enter_and_the_connect_button_do_not_require_a_double_click() {
    let mut rt = login_fixture();
    path_click(&mut rt, "/rows/demo-0/", "/name");
    assert!(rt.state.desktop_login.is_none());
    rt.key(KeyEvent::from(Key::Enter));
    frames(&mut rt);
    assert!(rt.state.desktop_login.is_some());
    assert!(rt.state.desktop_handles.is_empty());

    let mut rt = login_fixture();
    click(&mut rt, "connect-demo-0");
    assert!(rt.state.desktop_login.is_some());
    assert!(rt.state.desktop_handles.is_empty());
}

#[test]
fn clearing_cross_group_text_with_escape_cannot_leave_a_hidden_cursor() {
    let mut rt = layout(duplicates(), (1650., 1050.), 1.25);
    interactions::click_label(&mut rt, "group-search-scope", crate::i18n::t("全局", "All"));
    click(&mut rt, "manager-search");
    rt.key(KeyEvent::from(Key::Text("文档".into())));
    frames(&mut rt);
    path_click(&mut rt, "/rows/demo-2/", "/name");
    click(&mut rt, "manager-search");
    rt.key(KeyEvent::from(Key::Escape));
    frames(&mut rt);
    assert!(rt.state.session_search.text.is_empty());
    assert!(rt.find("connect-demo-2").is_none());
    assert_eq!(rt.state.connection_table.cursor(), None);
    assert_only(&mut rt, "", "tree-folder-group-Lab");
}

#[test]
fn search_result_for_the_same_group_clears_an_out_of_group_row() {
    for switch_page in [false, true] {
        let mut rt = layout(duplicates(), (1650., 1050.), 1.25);
        interactions::click_label(&mut rt, "group-search-scope", crate::i18n::t("全局", "All"));
        click(&mut rt, "manager-search");
        rt.key(KeyEvent::from(Key::Text("文档".into())));
        frames(&mut rt);
        path_click(&mut rt, "/rows/demo-2/", "/name");
        assert_only(&mut rt, "/branch-group-Other/", "tree-item-demo-2");
        if switch_page {
            click(&mut rt, "protocol-VNC");
        }
        click(&mut rt, "global-search");
        click(&mut rt, "global-query");
        rt.key(KeyEvent::from(Key::Text("Lab".into())));
        frames(&mut rt);
        interactions::click_label(&mut rt, "global-results", "Lab");
        assert_eq!(rt.state.protocol_page, ProtocolPage::Ssh);
        assert_eq!(rt.state.browse_scope, BrowseScope::Group("Lab".into()));
        assert!(rt.state.session_search.text.is_empty());
        assert!(rt.find("connect-demo-2").is_none());
        assert!(rt.find("connect-demo-0").is_some());
        assert_eq!(rt.state.connection_table.cursor(), None);
        assert_eq!(rt.state.connection_table.anchor(), None);
        assert_eq!(rt.state.connection_table.selected_len(), 0);
        assert_only(&mut rt, "", "tree-folder-group-Lab");
    }
}

fn forwarding_fixture(dir: &std::path::Path, count: u16) -> Runtime<State> {
    let mut state = duplicates();
    {
        let mut store = state.store.borrow_mut();
        store.path = dir.join("sessions.db");
        store.saved_state = Mutex::new(SavedState::default()).into();
        for port in 1080..1080 + count {
            store.cache.sessions[0]
                .forwards
                .push(crate::config::PortForward {
                    name: format!("SOCKS {port}"),
                    kind: "dynamic".into(),
                    bind_addr: "127.0.0.1".into(),
                    bind_port: port,
                    host: String::new(),
                    host_port: 0,
                });
        }
        store.save().unwrap();
    }
    state.refresh();
    state.set_protocol(ProtocolPage::Forward);
    layout(state, (1650., 1050.), 1.25)
}

fn remove_first_rule(rt: &mut Runtime<State>) {
    click(rt, "editor-高级设置");
    interactions::click_label(
        rt,
        "tunnel-0",
        crate::i18n::t("移除转发", "Remove forwarding rule"),
    );
    click(rt, "editor-save");
    assert!(!rt.state.editor.open);
}

#[test]
fn a_tree_click_keeps_a_tunnel_search_matching_a_non_first_rule() {
    let dir = tempfile::tempdir().unwrap();
    let mut rt = forwarding_fixture(dir.path(), 3);
    click(&mut rt, "manager-search");
    rt.key(KeyEvent::from(Key::Text("1082".into())));
    frames(&mut rt);
    pick(&mut rt, "group-Lab", "demo-0");
    assert_eq!(rt.state.session_search.text, "1082");
    assert_eq!(rt.state.connection_table.cursor(), Some("demo-0:forward:2"));
    assert_only(&mut rt, "/branch-group-Lab/", "tree-item-demo-0");
}

#[test]
fn reindexed_tunnel_keeps_the_same_rule_when_returning_from_ssh() {
    let dir = tempfile::tempdir().unwrap();
    let mut rt = forwarding_fixture(dir.path(), 3);
    path_click(&mut rt, "/rows/demo-0:forward:1/", "/name");
    assert_eq!(rt.state.connection_table.cursor(), Some("demo-0:forward:1"));
    click(&mut rt, "protocol-SSH");
    click(&mut rt, "edit-demo-0");
    remove_first_rule(&mut rt);
    click(&mut rt, "protocol-隧道");
    assert_eq!(
        rt.state.store.borrow().get("demo-0").unwrap().forwards[0].bind_port,
        1081
    );
    assert_eq!(rt.state.connection_table.cursor(), Some("demo-0:forward:0"));
    assert!(!rt.state.connection_table.is_selected("demo-0:forward:1"));
    assert_only(&mut rt, "/branch-group-Lab/", "tree-item-demo-0");
    path_click(&mut rt, "/rows/demo-0:forward:0/", "/name");
    path_click(&mut rt, "/rows/demo-0:forward:0/", "/name");
    assert!(rt.find("tunnel-editor").is_some());
    assert!(rt
        .elements()
        .iter()
        .any(|e| e.path.contains("tunnel-editor") && e.text.as_deref() == Some("SOCKS 1081")));
}

#[test]
fn deleting_the_cached_tunnel_never_selects_its_successor() {
    let dir = tempfile::tempdir().unwrap();
    let mut rt = forwarding_fixture(dir.path(), 3);
    path_click(&mut rt, "/rows/demo-0:forward:0/", "/name");
    click(&mut rt, "protocol-SSH");
    click(&mut rt, "edit-demo-0");
    remove_first_rule(&mut rt);
    click(&mut rt, "protocol-隧道");
    assert_eq!(
        rt.state
            .store
            .borrow()
            .get("demo-0")
            .unwrap()
            .forwards
            .len(),
        2
    );
    assert_eq!(rt.state.connection_table.cursor(), None);
    assert_eq!(rt.state.connection_table.selected_len(), 0);
    assert_eq!(rt.state.connection_table.anchor(), None);
    assert_only(&mut rt, "", "tree-all");
}

#[test]
fn editing_a_tunnel_owner_from_the_tree_never_selects_a_bare_session_key() {
    for remove in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut rt = forwarding_fixture(dir.path(), 1);
        path_click(&mut rt, "/rows/demo-0:forward:0/", "/name");
        let (x, y) = rt.find("tree-item-demo-0").unwrap();
        rt.pointer_move(x, y);
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        frames(&mut rt);
        interactions::click_label(
            &mut rt,
            "connection-tree-context",
            crate::i18n::t("编辑", "Edit"),
        );
        if remove {
            remove_first_rule(&mut rt);
        } else {
            click(&mut rt, "editor-save");
        }
        assert_eq!(rt.state.protocol_page, ProtocolPage::Forward);
        assert!(!rt.state.connection_table.is_selected("demo-0"));
        let expected = (!remove).then_some("demo-0:forward:0");
        assert_eq!(rt.state.connection_table.cursor(), expected);
        assert_eq!(rt.state.connection_table.anchor(), expected);
        assert_eq!(
            rt.state.connection_table.selected_len(),
            usize::from(!remove)
        );
    }
}

#[test]
fn a_tunnel_rule_resolves_to_one_owner_and_an_interrupted_double_click_stays_closed() {
    let dir = tempfile::tempdir().unwrap();
    let mut rt = forwarding_fixture(dir.path(), 2);
    pick(&mut rt, "recent", "demo-0");
    assert_only(&mut rt, "/branch-recent/", "tree-item-demo-0");
    path_click(&mut rt, "/rows/demo-0:forward:1/", "/name");
    assert_only(&mut rt, "/branch-group-Lab/", "tree-item-demo-0");
    rt.key(KeyEvent::from(Key::Escape));
    frames(&mut rt);
    assert_only(&mut rt, "", "tree-all");
    path_click(&mut rt, "/rows/demo-0:forward:1/", "/name");
    assert!(rt.find("tunnel-editor").is_none());
    assert_eq!(rt.state.connection_table.cursor(), Some("demo-0:forward:1"));
    let [x, y, w, h] = bounds(&rt, "tunnels-table-frame");
    click_at(&mut rt, x + w * 0.6, y + h * 0.75);
    assert_only(&mut rt, "", "tree-all");
    path_click(&mut rt, "/rows/demo-0:forward:0/", "/name");
    path_click(&mut rt, "/rows/demo-0:forward:0/", "/name");
    assert!(rt.find("tunnel-editor").is_some());
    assert!(rt.state.open_tabs.is_empty());
}

#[test]
fn selecting_the_filter_after_an_alias_returns_to_the_folder() {
    let mut rt = layout(duplicates(), (1650., 1050.), 1.25);
    pick(&mut rt, "favorites", "demo-0");
    assert_only(&mut rt, "/branch-favorites/", "tree-item-demo-0");
    click(&mut rt, "tree-folder-group-Lab");
    assert_only(&mut rt, "", "tree-folder-group-Lab");
    assert!(rt
        .elements()
        .iter()
        .any(|e| e.path.contains("/branch-group-Lab/")
            && e.key.as_deref() == Some("tree-item-demo-0")));
}

#[test]
fn selection_can_move_from_a_grouped_record_to_an_ungrouped_alias() {
    let mut rt = layout(duplicates(), (1650., 1050.), 1.25);
    pick(&mut rt, "recent", "demo-1");
    click(&mut rt, "tree-item-demo-3");
    assert_only(&mut rt, "connection-tree/leaf-demo-3", "tree-item-demo-3");
    assert_eq!(rt.state.browse_scope, BrowseScope::All);
    assert_eq!(rt.state.connection_table.cursor(), Some("demo-3"));
}

#[test]
fn terminal_folders_toggle_without_stealing_the_manager_filter_or_row() {
    let mut state = duplicates();
    demo_terminal(&mut state);
    state.connection_table.select("demo-1");
    let mut rt = layout(state, (1440., 1040.), 1.25);
    click(&mut rt, "dock-connections");
    for open in [false, true, false] {
        click(&mut rt, "tree-folder-group-Other");
        assert_eq!(rt.find("tree-item-demo-2").is_some(), open);
        assert_only(&mut rt, "/branch-group-Lab/", "tree-item-demo-0");
        assert_eq!(rt.state.selected.as_deref(), Some("demo-0"));
        assert_eq!(rt.state.browse_scope, BrowseScope::Group("Lab".into()));
        assert_eq!(rt.state.connection_table.cursor(), Some("demo-1"));
    }
    click(&mut rt, "tree-folder-group-Lab");
    assert_only(&mut rt, "", "tree-folder-group-Lab");
    click(&mut rt, "tree-all");
    assert_only(&mut rt, "/branch-group-Lab/", "tree-item-demo-0");
    assert!(rt.find("tree-item-demo-2").is_some());
    click(&mut rt, "menu-tree-trigger");
    interactions::click_label(
        &mut rt,
        "menu-tree",
        crate::i18n::t("折叠全部", "Collapse all"),
    );
    assert_only(&mut rt, "", "tree-folder-group-Lab");
    assert!(rt.find("tree-item-demo-2").is_none());
    click(&mut rt, "show-manager");
    assert!(rt.find("tree-item-demo-2").is_some());
    assert_only(&mut rt, "/branch-group-Lab/", "tree-item-demo-1");
}

#[test]
fn an_ssh_dock_keeps_its_connections_when_the_manager_browses_vnc() {
    let mut state = duplicates();
    demo_terminal(&mut state);
    state.set_protocol(ProtocolPage::Vnc);
    state.show_terminal();
    let mut rt = layout(state, (1440., 1040.), 1.25);
    click(&mut rt, "dock-connections");
    assert_only(&mut rt, "/branch-group-Lab/", "tree-item-demo-0");
    pick(&mut rt, "recent", "demo-1");
    assert_only(&mut rt, "/branch-recent/", "tree-item-demo-1");
    click(&mut rt, "tree-new");
    assert!(rt.find("editor-连接设置").is_some(), "expected SSH form");
    click(&mut rt, "editor-cancel");
    click(&mut rt, "show-manager");
    assert_eq!(rt.state.protocol_page, ProtocolPage::Vnc);
    assert!(rt.find("connect-demo-0").is_none());
}

#[test]
fn terminal_dock_does_not_highlight_recent_and_real_folder_at_once() {
    let mut state = duplicates();
    demo_terminal(&mut state);
    let mut rt = layout(state, (1440., 1040.), 1.25);
    click(&mut rt, "dock-connections");
    assert_only(&mut rt, "/branch-group-Lab/", "tree-item-demo-0");
    pick(&mut rt, "recent", "demo-1");
    assert_eq!(rt.state.selected.as_deref(), Some("demo-1"));
    assert_only(&mut rt, "/branch-recent/", "tree-item-demo-1");
    pick(&mut rt, "group-Lab", "demo-1");
    assert_only(&mut rt, "/branch-group-Lab/", "tree-item-demo-1");
}
