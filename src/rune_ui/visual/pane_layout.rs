//! Layout and lifecycle checks that never start a real network worker.
use super::interactions::{click, frames};
use super::*;
use crate::session::protocol::SessionCommand;
use panes::Axis;

const ROOT: &str = "demo-0";
const RIGHT: &str = "display-right";
const DOWN: &str = "display-down";

pub(in crate::rune_ui) fn example() -> State {
    let mut state = tree_selection::duplicates();
    demo_terminal(&mut state);
    state.open_tabs.truncate(1);
    for (parent, id, axis, text) in [
        (
            ROOT,
            RIGHT,
            Axis::Right,
            "demo@lab:~$ ls\r\n\x1b[1;36msrc\x1b[0m   Cargo.toml\r\ndemo@lab:~$ pwd",
        ),
        (
            RIGHT,
            DOWN,
            Axis::Down,
            "demo@lab:~$ echo 中文\r\n中文\r\ndemo@lab:~$ ",
        ),
    ] {
        assert!(state.panes.split(parent, id.into(), axis));
        state.open_tabs.push(id.into());
        let mut buffer = terminal_grid::new_buffer(&state.store.borrow(), 32, 90);
        buffer.ingest(text.as_bytes());
        state
            .terminal_screens
            .insert(id.to_owned(), buffer.render());
        state
            .term_buffers
            .insert(id.to_owned(), Arc::new(Mutex::new(buffer)));
        state.terminal_sizes.insert(id.into(), (90, 32));
        state.session_aux.insert(
            id.into(),
            SessionAuxState {
                generation: uuid::Uuid::new_v4(),
                connected: true,
                system: Some("Linux".into()),
                ..Default::default()
            },
        );
        state.sftp_views.insert(
            id.into(),
            SftpTabState {
                path: format!("/home/demo/{id}"),
                ..Default::default()
            },
        );
    }
    state.select(DOWN.into());
    state
}

#[test]
fn active_pane_tab_is_visible_after_shrinking_and_focus_change() {
    let mut rt = layout(example(), (1600., 860.), 1.25);
    rt.set_viewport((700., 500.), 1.25);
    frames(&mut rt);
    let visible = |rt: &Runtime<State>, id: &str| {
        let [l, _, w, _] = bounds(rt, "session-tabs-scroll");
        let [x, _, tw, _] = bounds(rt, &format!("t-{id}"));
        assert!(
            x >= l - 1. && x + tw <= l + w + 1.,
            "tab {id} clipped {x}+{tw}, scroll {l}+{w}"
        );
    };
    visible(&rt, DOWN);
    click(&mut rt, &format!("inactive-{ROOT}"));
    visible(&rt, ROOT);
    click(&mut rt, &format!("inactive-{DOWN}"));
    visible(&rt, DOWN);
}

#[test]
fn three_panes_keep_distinct_grids_and_close_only_the_chosen_pty() {
    for (width, height, scale) in [(700., 500., 1.25), (1340., 940., 1.), (1512., 860., 1.5)] {
        let mut rt = layout(example(), (width, height), scale);
        let rects = [ROOT, RIGHT, DOWN].map(|id| bounds(&rt, &format!("pane-{id}")));
        for [x, y, w, h] in rects {
            assert!(
                w > 108.
                    && h > 70.
                    && x >= 0.
                    && y >= 0.
                    && x + w <= width + 0.5
                    && y + h <= height + 0.5,
                "invalid pane {x} {y} {w} {h}"
            );
        }
        assert!(rects[0][0] + rects[0][2] <= rects[1][0] + 0.2);
        assert!(rects[1][1] + rects[1][3] <= rects[2][1] + 0.2);
        assert_eq!(
            rt.elements()
                .iter()
                .filter(|e| !e.exiting && e.key.as_deref() == Some("terminal-caret"))
                .count(),
            1
        );
        assert_eq!(rt.state.grid_cache.borrow().len(), 3);
        let before = rt.state.terminal_sizes[DOWN];
        if width == 700. {
            assert!(before.0 >= 36);
            assert!(rt.find("left-dock").is_none());
            click(&mut rt, "dock-connections");
            assert!(rt.find("left-dock").is_some());
            click(&mut rt, "dock-connections");
            assert!(rt.find("left-dock").is_none());
        }
        click(&mut rt, "toggle-pane-size");
        assert!(
            rt.state.terminal_sizes[DOWN].0 > before.0
                && rt.state.terminal_sizes[DOWN].1 > before.1
        );
        click(&mut rt, "toggle-pane-size");
        assert_eq!(rt.state.terminal_sizes[DOWN], before);
        click(&mut rt, &format!("inactive-{RIGHT}"));
        assert_eq!(rt.state.profile_tab(ROOT), RIGHT);
        assert!(rt.state.active_sftp_view().unwrap().path.ends_with(RIGHT));
        click(&mut rt, &format!("close-pane-{ROOT}"));
        assert!(rt.state.profile_is_open(ROOT));
        assert_eq!(rt.state.profile_tab(ROOT), RIGHT);
        assert!(!rt.state.grid_cache.borrow().contains_key(ROOT));
        click(&mut rt, "close-current-terminal");
        assert_eq!(rt.state.selected.as_deref(), Some(DOWN));
        assert_eq!(rt.state.selected_session().unwrap().id, ROOT);
        assert!(rt.state.panes.layout(DOWN).is_none());
        assert!(rt.state.active_sftp_view().unwrap().path.ends_with(DOWN));
        click(&mut rt, "dock-connections");
        tree_selection::assert_only(&mut rt, "/branch-group-Lab/", "tree-item-demo-0");
    }
}

#[test]
fn pane_input_and_ime_never_follow_a_stale_focus() {
    let mut state = example();
    let mut receivers = HashMap::new();
    for id in [ROOT, RIGHT, DOWN] {
        let (commands, rx) = tokio::sync::mpsc::unbounded_channel();
        receivers.insert(id, rx);
        state.handles.insert(
            id.to_owned(),
            SessionHandle {
                tab_id: id.into(),
                commands,
                join: state.runtime.spawn(async {}),
            },
        );
    }
    let mut rt = layout(state, (1350., 840.), 1.25);
    click(&mut rt, "terminal-surface");
    assert!(rt
        .state
        .handle_ime(&Ime::Preedit("zhong".into(), None, vec![])));
    frames(&mut rt);
    assert!(rt.find("ime-preview").is_some());
    let mut next = KeyEvent::from(Key::Tab);
    next.mods.ctrl = true;
    rt.key(next);
    frames(&mut rt);
    assert_eq!(rt.state.selected.as_deref(), Some(ROOT));
    assert!(rt.state.ime_preedit.is_empty());
    assert!(rt.find("ime-preview").is_none());
    rt.key(KeyEvent::from(Key::Text("q".into())));
    frames(&mut rt);
    click(&mut rt, &format!("inactive-{RIGHT}"));
    rt.key(KeyEvent::from(Key::Text("r".into())));
    frames(&mut rt);
    for (id, expected) in [(ROOT, "q"), (RIGHT, "r"), (DOWN, "")] {
        let mut bytes = Vec::new();
        while let Ok(cmd) = receivers.get_mut(id).unwrap().try_recv() {
            if let SessionCommand::RawInput(raw) = cmd {
                bytes.extend(raw);
            }
        }
        assert_eq!(bytes, expected.as_bytes(), "{id}");
    }
}

#[test]
fn right_click_opens_actions_for_exactly_the_target_pane() {
    let mut rt = layout(example(), (1390., 880.), 1.25);
    let (x, y) = rt.find(&format!("inactive-{RIGHT}")).unwrap();
    rt.pointer_move(x, y);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    frames(&mut rt);
    assert_eq!(rt.state.selected.as_deref(), Some(RIGHT));
    assert!(rt.find("pane-split-right").is_some());
    click(&mut rt, "pane-zoom");
    assert_eq!(rt.state.maximized_pane.as_deref(), Some(RIGHT));
    assert!(rt.find("split-divider-1").is_none());
}

#[test]
fn duplicates_keep_routes_but_cannot_replay_triggers_or_start_saved_listeners() {
    let mut primary = Session::new_empty();
    primary.host = "node.invalid".to_owned();
    primary.proxy = "socks5h://proxy.invalid:1080".into();
    primary.jump_session_ids = vec!["hop".into()];
    primary.forwards.push(crate::config::PortForward {
        kind: "dynamic".into(),
        name: "example".into(),
        bind_addr: "127.0.0.1".into(),
        bind_port: 1080,
        host: String::new(),
        host_port: 0,
    });
    primary.triggers.push(crate::config::SessionTrigger {
        expect: "shell".into(),
        ..Default::default()
    });
    let mut secondary = primary.clone();
    let mut hop = primary.clone();
    hop.id = "hop".into();
    hop.host = "hop.invalid".into();
    hop.jump_session_ids.clear();
    let mut route = vec![hop];
    let before = split::Endpoint::of(&secondary, &route);
    split::prepare_extra(&mut secondary, &mut route);
    assert!(before == split::Endpoint::of(&secondary, &route));
    assert_eq!(primary.proxy, secondary.proxy);
    assert_eq!(primary.jump_session_ids, secondary.jump_session_ids);
    assert_eq!(primary.id, secondary.id);
    assert_eq!(primary.triggers.len(), 1);
    assert_eq!(primary.forwards.len(), 1);
    assert!(route
        .iter()
        .chain([&secondary])
        .all(|s| s.forwards.is_empty() && s.triggers.is_empty()));
    route[0].host = "moved.invalid".into();
    assert!(before != split::Endpoint::of(&secondary, &route));
    for kind in [SessionKind::Serial, SessionKind::Rdp, SessionKind::Vnc] {
        assert!(!split::supports(kind));
    }
}
