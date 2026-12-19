//! Exercise the actual shell CloseTab key binding with synthetic session channels.
//! No terminal process, network connection, credentials, or user file is opened.

use super::*;
use gpui_kit::gpui::{TestAppContext, VisualTestContext};
use std::sync::{Arc, Mutex};

fn fixture(cx: &mut TestAppContext) -> (Entity<Shell>, &mut VisualTestContext) {
    let (shell, cx) = fixture_without_forced_focus(cx);
    // The nav rail has real keyboard focus targets under the Shell key context.
    // Focus one without invoking a click that could open another dialog.
    cx.update(|window, cx| window.focus_next(cx));
    draw(cx);
    (shell, cx)
}

/// The actual empty-window construction path, without a test-only focus assignment.
fn fixture_without_forced_focus(cx: &mut TestAppContext) -> (Entity<Shell>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::ui::actions::init(cx);
    });
    let store = crate::config::ConfigStore {
        path: std::env::temp_dir().join(format!("xenterm-close-focus-{}.db", uuid::Uuid::new_v4())),
        backup_dir: None,
        cache: crate::config::ConfigFile::default(),
        key: [7; 32],
        keyring_enabled: false,
        saved_state: Mutex::new(crate::config::SavedState::default()).into(),
    };
    let state = SessionState::new(
        Arc::new(tokio::runtime::Runtime::new().unwrap()),
        Arc::new(Mutex::new(std::collections::HashMap::new())),
        Rc::new(RefCell::new(store)),
    );
    let mut shell = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| {
            let window_width = Rc::new(Cell::new(1280.));
            let terminal = cx.new(|cx| {
                crate::ui::pages::TerminalPage::new(state.clone(), window_width.clone(), window, cx)
            });
            Shell {
                pages: Pages::new(terminal),
                window_width,
                webdav_task: None,
                persistence_poll: None,
                process_window: Detached::new(process_window_title),
                execution_log_window: crate::ui::ExecutionLogWindowHandle::new(),
                system_info_window: Detached::new(system_info_window_title),
                open_file: None,
                state,
                overlay: Overlay::None,
                persistence_warning: PersistenceWarning::default(),
                status: None,
                status_epoch: 0,
                status_expiry: None,
                quick_connect_pick: None,
                _quick_connect_subscription: None,
            }
        });
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    draw(cx);
    (shell.unwrap(), cx)
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.simulate_next_frame(cx);
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
}

#[gpui_kit::gpui::test]
fn close_split_keyboard_action_keeps_input_in_the_surviving_terminal(cx: &mut TestAppContext) {
    let (shell, cx) = fixture(cx);
    let mut inboxes = Vec::new();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    shell.update(cx, |shell, cx| {
        let mut profile = crate::config::Session::new_empty();
        profile.id = "blocked-close-fixture".into();
        profile.host = "127.0.0.1".into();
        profile.port = 0;
        // Invalid explicit jump resolution fails before starting a transport.
        profile.jump_session_ids = vec!["missing-fixture-hop".into()];
        shell.state.store.borrow_mut().upsert(profile);
        shell.state.store.borrow_mut().set_sidebar_collapsed(true);
        let state = shell.state.clone();
        shell.pages.terminal.update(cx, |page, cx| {
            for id in ["left-fixture", "right-fixture"] {
                page.open_session_tab(id, "blocked-close-fixture", cx);
                assert!(!state.handles.borrow().contains_key(id));
                let (commands, receiver) = tokio::sync::mpsc::unbounded_channel();
                state.handles.borrow_mut().insert(
                    id.into(),
                    crate::session::protocol::SessionHandle {
                        tab_id: id.into(),
                        commands,
                        join: runtime.spawn(std::future::pending::<()>()),
                    },
                );
                inboxes.push(receiver);
            }
            page.set_active_tab(Some("left-fixture".into()), cx);
        });
    });
    for _ in 0..3 {
        draw(cx);
    }
    let area = cx.debug_bounds("terminal-pane-area").unwrap();
    cx.simulate_click(area.center(), Default::default());
    draw(cx);
    cx.simulate_keystrokes("ctrl-shift-e");
    for _ in 0..3 {
        draw(cx);
    }
    let area = cx.debug_bounds("terminal-pane-area").unwrap();
    cx.simulate_click(
        gpui_kit::point(area.right() - area.size.width / 4., area.center().y),
        Default::default(),
    );
    draw(cx);
    cx.simulate_input("before-close");
    assert_eq!(raw_input(&mut inboxes[1]), b"before-close");
    cx.simulate_keystrokes("ctrl-shift-w");
    for _ in 0..3 {
        draw(cx);
    }
    shell.read_with(cx, |shell, cx| {
        assert_eq!(
            shell.pages.terminal.read(cx).active_tab_id().as_deref(),
            Some("left-fixture")
        );
        assert!(!shell.pages.terminal.read(cx).has_tab("right-fixture"));
    });
    // Deliberately no click, focus call, or selection after Ctrl+Shift+W.
    cx.simulate_input("echo shell-close-keeps-focus");
    cx.simulate_keystrokes("enter");
    let input = raw_input(&mut inboxes[0]);
    assert!(
        String::from_utf8_lossy(&input).contains("echo shell-close-keeps-focus"),
        "real Shell CloseTab action must preserve keyboard input; got {input:?}"
    );
    assert!(raw_input(&mut inboxes[1]).is_empty());
}

fn raw_input(
    receiver: &mut tokio::sync::mpsc::UnboundedReceiver<crate::session::protocol::SessionCommand>,
) -> Vec<u8> {
    let mut input = Vec::new();
    while let Ok(command) = receiver.try_recv() {
        if let crate::session::protocol::SessionCommand::RawInput(bytes) = command {
            input.extend(bytes);
        }
    }
    input
}

// These fixtures use the same Root, Shell, keymap and tab buttons as the app.
// Invalid jump resolution stops before transport creation; only a synthetic
// command receiver observes what the focused TerminalView actually sends.
fn add_entry_profile(shell: &Entity<Shell>, id: &str, cx: &mut VisualTestContext) {
    shell.update(cx, |shell, _| {
        let mut profile = crate::config::Session::new_empty();
        profile.id = id.into();
        profile.name = id.into();
        profile.host = "127.0.0.1".into();
        profile.port = 0;
        profile.jump_session_ids = vec!["missing-fixture-hop".into()];
        shell.state.store.borrow_mut().upsert(profile);
        shell.state.store.borrow_mut().set_sidebar_collapsed(true);
    });
}

fn entry_inbox(
    shell: &Entity<Shell>,
    id: &str,
    runtime: &tokio::runtime::Runtime,
    cx: &mut VisualTestContext,
) -> tokio::sync::mpsc::UnboundedReceiver<SessionCommand> {
    let (commands, receiver) = tokio::sync::mpsc::unbounded_channel();
    shell.update(cx, |shell, _| {
        assert!(!shell.state.handles.borrow().contains_key(id));
        shell.state.handles.borrow_mut().insert(
            id.into(),
            crate::session::protocol::SessionHandle {
                tab_id: id.into(),
                commands,
                join: runtime.spawn(std::future::pending::<()>()),
            },
        );
    });
    receiver
}

fn open_entry_tab(shell: &Entity<Shell>, id: &str, cx: &mut VisualTestContext) {
    add_entry_profile(shell, id, cx);
    shell.update(cx, |shell, cx| {
        shell
            .pages
            .terminal
            .update(cx, |page, cx| page.open_session_tab(id, id, cx));
    });
    draw(cx);
}

fn click_entry_element(id: &str, cx: &mut VisualTestContext) {
    use gpui_kit::test::TestWindowExt as _;
    let bounds = cx.update(|window, _| window.find(SharedString::from(id.to_owned())).bounds());
    cx.simulate_click(bounds.center(), Default::default());
    draw(cx);
}

fn assert_entry_input(
    inbox: &mut tokio::sync::mpsc::UnboundedReceiver<SessionCommand>,
    cx: &mut VisualTestContext,
) {
    // No focus assignment or terminal-body click after the navigation action.
    cx.simulate_input("echo entry-focus");
    assert_eq!(raw_input(inbox), b"echo entry-focus");
}

#[gpui_kit::gpui::test]
fn entry_quick_connect_return_focuses_new_terminal_without_mouse(cx: &mut TestAppContext) {
    let (shell, cx) = fixture(cx);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    add_entry_profile(&shell, "entry-new-terminal", cx);
    cx.simulate_keystrokes("ctrl-k");
    draw(cx);
    cx.simulate_input("entry-new-terminal");
    draw(cx);
    cx.simulate_keystrokes("enter");
    draw(cx);
    shell.read_with(cx, |shell, cx| {
        assert_eq!(shell.overlay, Overlay::None);
        assert_eq!(shell.pages.active, PageId::Terminal);
        assert_eq!(
            shell.pages.terminal.read(cx).active_tab_id().as_deref(),
            Some("entry-new-terminal")
        );
    });
    assert!(!cx.update(|window, cx| window.has_active_dialog(cx)));
    let mut inbox = entry_inbox(&shell, "entry-new-terminal", &runtime, cx);
    draw(cx);
    assert_entry_input(&mut inbox, cx);
}

#[gpui_kit::gpui::test]
fn entry_quick_connect_return_reuses_and_focuses_existing_terminal(cx: &mut TestAppContext) {
    let (shell, cx) = fixture(cx);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    open_entry_tab(&shell, "entry-existing-terminal", cx);
    let mut inbox = entry_inbox(&shell, "entry-existing-terminal", &runtime, cx);
    cx.update(|window, cx| window.focus_next(cx));
    cx.simulate_keystrokes("ctrl-k");
    draw(cx);
    cx.simulate_input("entry-existing-terminal");
    draw(cx);
    cx.simulate_keystrokes("enter");
    draw(cx);
    shell.read_with(cx, |shell, cx| {
        assert_eq!(shell.pages.terminal.read(cx).tabs.len(), 1);
        assert!(!shell.state.handles.borrow()["entry-existing-terminal"]
            .join
            .is_finished());
    });
    assert_entry_input(&mut inbox, cx);
}

#[gpui_kit::gpui::test]
fn entry_tab_chip_click_focuses_selected_terminal_without_body_click(cx: &mut TestAppContext) {
    let (shell, cx) = fixture(cx);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    open_entry_tab(&shell, "entry-left", cx);
    let mut left = entry_inbox(&shell, "entry-left", &runtime, cx);
    open_entry_tab(&shell, "entry-right", cx);
    let mut right = entry_inbox(&shell, "entry-right", &runtime, cx);
    // Plain divs are not recorded by the toolkit observer. The observed X
    // button anchors a point in this same chip's title, outside the button.
    use gpui_kit::test::TestWindowExt as _;
    let close = cx.update(|window, _| window.find("close-entry-left").bounds());
    cx.simulate_click(
        gpui_kit::point(close.left() - px(20.), close.center().y),
        Default::default(),
    );
    draw(cx);
    assert_entry_input(&mut left, cx);
    assert!(raw_input(&mut right).is_empty());
}

#[gpui_kit::gpui::test]
fn entry_tab_x_does_not_reactivate_closed_tab_and_focuses_survivor(cx: &mut TestAppContext) {
    let (shell, cx) = fixture(cx);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    open_entry_tab(&shell, "entry-left", cx);
    let mut left = entry_inbox(&shell, "entry-left", &runtime, cx);
    open_entry_tab(&shell, "entry-right", cx);
    let mut right = entry_inbox(&shell, "entry-right", &runtime, cx);
    click_entry_element("close-entry-right", cx);
    shell.read_with(cx, |shell, cx| {
        let page = shell.pages.terminal.read(cx);
        assert!(!page.has_tab("entry-right"));
        assert_eq!(page.active_tab_id().as_deref(), Some("entry-left"));
        assert!(!shell.state.handles.borrow().contains_key("entry-right"));
    });
    assert_entry_input(&mut left, cx);
    assert!(raw_input(&mut right).is_empty());
}

#[gpui_kit::gpui::test]
fn entry_palette_close_tab_return_focuses_survivor(cx: &mut TestAppContext) {
    let (shell, cx) = fixture(cx);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    open_entry_tab(&shell, "entry-left", cx);
    let mut left = entry_inbox(&shell, "entry-left", &runtime, cx);
    open_entry_tab(&shell, "entry-right", cx);
    let mut right = entry_inbox(&shell, "entry-right", &runtime, cx);
    cx.update(|window, cx| window.focus_next(cx));
    cx.simulate_keystrokes("ctrl-shift-p");
    draw(cx);
    cx.simulate_input(crate::i18n::t("关闭标签", "Close tab"));
    cx.simulate_keystrokes("enter");
    draw(cx);
    shell.read_with(cx, |shell, cx| {
        assert_eq!(shell.overlay, Overlay::None);
        assert_eq!(
            shell.pages.terminal.read(cx).active_tab_id().as_deref(),
            Some("entry-left")
        );
    });
    assert_entry_input(&mut left, cx);
    assert!(raw_input(&mut right).is_empty());
}

#[gpui_kit::gpui::test]
fn entry_quick_connect_cancel_keeps_previous_page_and_focus(cx: &mut TestAppContext) {
    let (shell, cx) = fixture(cx);
    open_entry_tab(&shell, "entry-cancel", cx);
    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            shell.open_page(PageId::Settings, window, cx)
        });
    });
    draw(cx);
    cx.update(|window, cx| window.focus_next(cx));
    let before = cx.update(|window, cx| window.focused(cx).unwrap());
    cx.simulate_keystrokes("ctrl-k");
    draw(cx);
    assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
    cx.simulate_input("entry-cancel");
    draw(cx);
    cx.simulate_keystrokes("escape");
    draw(cx);
    // Escape uses the toolkit's animated focus restoration.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while !cx.update(|window, _| before.is_focused(window)) {
        assert!(
            std::time::Instant::now() < deadline,
            "cancel did not restore previous focus"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
        draw(cx);
    }
    shell.read_with(cx, |shell, _| {
        assert_eq!(shell.pages.active, PageId::Settings);
        assert_eq!(shell.overlay, Overlay::None);
    });
}

#[gpui_kit::gpui::test]
fn entry_pending_connect_preserves_another_page_focus(cx: &mut TestAppContext) {
    let (shell, cx) = fixture(cx);
    add_entry_profile(&shell, "entry-background", cx);
    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            shell.open_page(PageId::Settings, window, cx)
        });
    });
    draw(cx);
    let before = cx.update(|window, cx| window.focused(cx).unwrap());
    shell.update(cx, |shell, cx| {
        shell.pages.terminal.update(cx, |page, cx| {
            page.request(
                TerminalAction::Connect {
                    tab_id: "entry-background".into(),
                    session_id: "entry-background".into(),
                },
                cx,
            );
        });
    });
    for _ in 0..3 {
        draw(cx);
    }
    assert!(cx.update(|window, _| before.is_focused(window)));
    shell.read_with(cx, |shell, cx| {
        assert_eq!(shell.pages.active, PageId::Settings);
        assert!(shell.pages.terminal.read(cx).has_tab("entry-background"));
    });
}

#[gpui_kit::gpui::test]
fn entry_pending_connect_does_not_take_modal_focus(cx: &mut TestAppContext) {
    let (shell, cx) = fixture(cx);
    add_entry_profile(&shell, "entry-under-dialog", cx);
    cx.update(|window, cx| {
        window.open_dialog(cx, |dialog, _, _| dialog.title("Keep this dialog focused"));
        shell.update(cx, |shell, cx| {
            shell.pages.terminal.update(cx, |page, cx| {
                page.request(
                    TerminalAction::Connect {
                        tab_id: "entry-under-dialog".into(),
                        session_id: "entry-under-dialog".into(),
                    },
                    cx,
                );
            });
        });
    });
    let before = cx.update(|window, cx| window.focused(cx).unwrap());
    for _ in 0..3 {
        draw(cx);
    }
    assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
    assert!(cx.update(|window, _| before.is_focused(window)));
}

#[gpui_kit::gpui::test]
fn entry_closing_inactive_x_preserves_active_terminal(cx: &mut TestAppContext) {
    let (shell, cx) = fixture(cx);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    open_entry_tab(&shell, "entry-left", cx);
    let mut left = entry_inbox(&shell, "entry-left", &runtime, cx);
    open_entry_tab(&shell, "entry-right", cx);
    let mut right = entry_inbox(&shell, "entry-right", &runtime, cx);
    let area = cx.debug_bounds("terminal-pane-area").unwrap();
    cx.simulate_click(area.center(), Default::default());
    draw(cx);
    click_entry_element("close-entry-left", cx);
    shell.read_with(cx, |shell, cx| {
        assert_eq!(
            shell.pages.terminal.read(cx).active_tab_id().as_deref(),
            Some("entry-right")
        );
    });
    assert_entry_input(&mut right, cx);
    assert!(raw_input(&mut left).is_empty());
}

/// Tab in the grid is the shell's completion key and must reach the session, not
/// the toolkit root's Tab binding that focuses the next field. A key binding runs
/// before the grid's own key handler, so without the grid claiming Tab in its own
/// context the press was consumed by the root: it moved the keyboard to the
/// command bar and the shell never completed anything. Chinese sessions hit this
/// first, where completion is the only way to type a path.
#[gpui_kit::gpui::test]
fn terminal_tab_reaches_the_session_instead_of_moving_focus(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt as _;

    let (shell, cx) = fixture(cx);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    open_entry_tab(&shell, "tab-completion", cx);
    let mut inbox = entry_inbox(&shell, "tab-completion", &runtime, cx);
    for _ in 0..3 {
        draw(cx);
    }
    // The same click the other focus tests use: it hands the keyboard to the grid.
    let area = cx.debug_bounds("terminal-pane-area").unwrap();
    cx.simulate_click(area.center(), Default::default());
    draw(cx);
    cx.simulate_input("ls");
    assert_eq!(
        raw_input(&mut inbox),
        b"ls",
        "the click must focus the grid"
    );

    // Tab is a keystroke, not text: it arrives as 0x09 ...
    cx.simulate_keystrokes("tab");
    assert_eq!(raw_input(&mut inbox), b"\t");

    // ... Shift+Tab as Backtab, not a second forward Tab ...
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(raw_input(&mut inbox), b"\x1b[Z");

    // ... and the keyboard stayed in the grid, so the next text still lands in
    // this session rather than in the command bar the root's Tab would have reached.
    cx.simulate_input("after");
    assert_eq!(raw_input(&mut inbox), b"after");

    // Repeated completion does not accumulate handlers or move focus.
    for _ in 0..3 {
        cx.simulate_keystrokes("tab");
        assert_eq!(raw_input(&mut inbox), b"\t");
        cx.simulate_keystrokes("shift-tab");
        assert_eq!(raw_input(&mut inbox), b"\x1b[Z");
    }

    // The find bar owns editing keys while open. Completion must not leak to
    // the session, and Escape must restore the same terminal's input routing.
    cx.simulate_keystrokes("ctrl-f");
    draw(cx);
    cx.simulate_keystrokes("tab");
    cx.simulate_keystrokes("shift-tab");
    assert!(raw_input(&mut inbox).is_empty());
    cx.simulate_keystrokes("escape");
    draw(cx);
    cx.simulate_keystrokes("tab");
    assert_eq!(raw_input(&mut inbox), b"\t");

    // Once the command field owns focus, completion must stay out of the PTY.
    let command = cx.update(|window, _| window.find("command-input").bounds());
    cx.simulate_click(command.center(), Default::default());
    draw(cx);
    cx.simulate_input("draft-command");
    assert!(raw_input(&mut inbox).is_empty());
    cx.simulate_keystrokes("tab");
    assert!(raw_input(&mut inbox).is_empty());
}

#[path = "startup_shortcut_tests.rs"]
mod startup_shortcut_tests;
#[path = "shell_tab_cycle_tests.rs"]
mod tab_cycle_tests;

#[path = "shell_pane_cycle_tests.rs"]
mod pane_cycle_tests;

fn monitor_profile(
    shell: &Entity<Shell>,
    dir: &tempfile::TempDir,
    cx: &mut VisualTestContext,
) -> crate::config::ConfigStore {
    let other = shell.update(cx, |shell, cx| {
        let mut store = shell.state.store.borrow_mut();
        store.path = dir.path().join("sessions.db");
        store.save().unwrap();
        let other = crate::config::ConfigStore {
            path: store.path.clone(),
            key: store.key,
            keyring_enabled: false,
            backup_dir: None,
            cache: store.cache.clone(),
            saved_state: Mutex::new(store.saved_state.lock().unwrap().clone()).into(),
        };
        drop(store);
        shell.start_persistence_poll(cx);
        other
    });
    cx.run_until_parked();
    other
}

#[gpui_kit::gpui::test]
fn native_dismissal_releases_the_editor_before_the_next_profile_refresh(cx: &mut TestAppContext) {
    let (shell, cx) = fixture_without_forced_focus(cx);
    cx.update(|window, cx| shell.update(cx, |shell, cx| shell.open_editor(None, window, cx)));
    draw(cx);
    let editor = shell.read_with(cx, |shell, _| match &shell.overlay {
        Overlay::Editor(editor) => editor.downgrade(),
        _ => panic!("missing editor"),
    });
    cx.simulate_keystrokes("escape");
    draw(cx);
    draw(cx);
    assert!(shell.read_with(cx, |shell, _| matches!(shell.overlay, Overlay::None)));
    assert!(editor.upgrade().is_none());
}

#[gpui_kit::gpui::test]
fn live_profile_reload_preserves_click_and_silently_persists_on_new_snapshot(
    cx: &mut TestAppContext,
) {
    let (shell, cx) = fixture_without_forced_focus(cx);
    let dir = tempfile::tempdir().unwrap();
    let store = shell.read_with(cx, |shell, _| shell.state.store.clone());
    let mut session = crate::config::Session::new_empty();
    session.id = "fold-fixture".into();
    session.group = "ops".into();
    store.borrow_mut().upsert(session);
    let mut other = monitor_profile(&shell, &dir, cx);
    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            shell.open_page(PageId::Sessions, window, cx)
        })
    });
    draw(cx);
    let group = cx.debug_bounds("group-hdr-ops").unwrap();
    assert!(cx.debug_bounds("row-menu-fold-fixture").is_some());
    other.add_group("from-disk".into());
    other.set_download_dir("new directory".into());
    other.save().unwrap();
    cx.simulate_click(group.center(), Default::default());
    draw(cx);
    assert!(cx.debug_bounds("configuration-save-warning").is_none());
    assert!(cx.debug_bounds("row-menu-fold-fixture").is_none());
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    for _ in 0..3 {
        draw(cx);
        assert!(cx.debug_bounds("configuration-save-warning").is_none());
    }
    assert!(cx.debug_bounds("group-hdr-from-disk").is_some());
    assert_eq!(store.borrow().download_dir(), "new directory");
    assert_eq!(store.borrow().collapsed_session_groups().unwrap(), ["ops"]);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while store.borrow().has_pending_edits() {
        assert!(
            std::time::Instant::now() < until,
            "fold was never committed"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(store.borrow().persistence_error().is_none());
    let snapshot = other.prepare_reload(false)().unwrap();
    assert_eq!(other.apply_reload(snapshot), ReloadResult::Applied);
    assert_eq!(other.collapsed_session_groups().unwrap(), ["ops"]);
    assert_eq!(other.download_dir(), "new directory");
    // Subsequent clicks must still work, without dismissing a warning.
    let group = cx.debug_bounds("group-hdr-ops").unwrap();
    cx.simulate_click(group.center(), Default::default());
    draw(cx);
    assert!(cx.debug_bounds("row-menu-fold-fixture").is_some());
    assert!(store.borrow().persistence_error().is_none());
}

#[gpui_kit::gpui::test]
fn live_profile_reload_recovers_from_a_transient_invalid_snapshot(cx: &mut TestAppContext) {
    let (shell, cx) = fixture_without_forced_focus(cx);
    let dir = tempfile::tempdir().unwrap();
    let other = monitor_profile(&shell, &dir, cx);
    let db = rusqlite::Connection::open(&other.path).unwrap();
    let mut settings = serde_json::to_value(&other.cache).unwrap();
    settings["download_dir"] = "repaired".into();
    db.execute("UPDATE meta SET value='invalid' WHERE key='settings'", [])
        .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    draw(cx);
    draw(cx);
    shell.read_with(cx, |shell, _| {
        assert!(shell.persistence_warning.reload == ReloadState::Failed);
        assert_eq!(
            shell.state.store.borrow().download_dir(),
            other.download_dir()
        );
    });
    db.execute(
        "UPDATE meta SET value=?1 WHERE key='settings'",
        [settings.to_string()],
    )
    .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    draw(cx);
    draw(cx);
    shell.read_with(cx, |shell, _| {
        assert_eq!(shell.state.store.borrow().download_dir(), "repaired");
        assert!(shell.persistence_warning.reload == ReloadState::Idle);
    });
    assert!(cx.debug_bounds("configuration-save-warning").is_none());
}

#[gpui_kit::gpui::test]
fn live_profile_reload_does_not_delete_a_newer_revision_after_confirmation(
    cx: &mut TestAppContext,
) {
    let (shell, cx) = fixture_without_forced_focus(cx);
    let dir = tempfile::tempdir().unwrap();
    let mut session = crate::config::Session::new_empty();
    session.id = "protected".into();
    session.host = "original.invalid".into();
    shell.read_with(cx, |shell, _| {
        shell.state.store.borrow_mut().upsert(session.clone())
    });
    let mut other = monitor_profile(&shell, &dir, cx);
    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            shell.delete_session("protected", window, cx)
        })
    });
    session.host = "updated.invalid".into();
    other.upsert_and_save(session).unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    draw(cx);
    draw(cx);
    cx.simulate_prompt_answer(crate::i18n::t("删除", "Delete"));
    draw(cx);
    shell.read_with(cx, |shell, _| {
        assert_eq!(
            shell.state.store.borrow().get("protected").unwrap().host,
            "updated.invalid"
        );
    });
}

#[gpui_kit::gpui::test]
fn live_profile_reload_keeps_open_terminal_and_requires_consent_for_pending_changes(
    cx: &mut TestAppContext,
) {
    let (shell, cx) = fixture_without_forced_focus(cx);
    let dir = tempfile::tempdir().unwrap();
    open_entry_tab(&shell, "in-use", cx);
    let mut other = monitor_profile(&shell, &dir, cx);
    let mut external = crate::config::Session::new_empty();
    external.id = "external".into();
    other.upsert_and_save(external).unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    draw(cx);
    draw(cx);
    shell.read_with(cx, |shell, cx| {
        assert!(shell.state.store.borrow().get("external").is_some());
        assert_eq!(
            shell.pages.terminal.read(cx).active_tab_id().as_deref(),
            Some("in-use")
        );
    });

    other.set_download_dir("disk directory".into());
    other.save().unwrap();
    shell.update(cx, |shell, _| {
        let mut store = shell.state.store.borrow_mut();
        store.set_download_dir("pending directory".into());
        assert!(store.save().is_err());
    });
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    draw(cx);
    let reload = cx.debug_bounds("reload-configuration").unwrap();
    cx.simulate_click(reload.center(), Default::default());
    cx.simulate_prompt_answer(crate::i18n::t("保留修改", "Keep edits"));
    draw(cx);
    shell.read_with(cx, |shell, _| {
        assert_eq!(
            shell.state.store.borrow().download_dir(),
            "pending directory"
        )
    });
    cx.simulate_click(reload.center(), Default::default());
    cx.simulate_prompt_answer(crate::i18n::t("放弃修改并加载", "Discard and reload"));
    draw(cx);
    draw(cx);
    shell.read_with(cx, |shell, cx| {
        assert_eq!(shell.state.store.borrow().download_dir(), "disk directory");
        assert_eq!(
            shell.pages.terminal.read(cx).active_tab_id().as_deref(),
            Some("in-use")
        );
    });
    assert!(cx.debug_bounds("configuration-save-warning").is_none());
}

#[gpui_kit::gpui::test]
fn idle_shell_observes_background_save_failure_and_recovery(cx: &mut TestAppContext) {
    let (shell, cx) = fixture_without_forced_focus(cx);
    let saved = shell.update(cx, |shell, cx| {
        shell.start_persistence_poll(cx);
        shell.state.store.borrow().saved_state.clone()
    });
    cx.run_until_parked();
    // Simulate the persistence worker, with no input or explicit shell notify.
    saved.lock().unwrap().error = Some(PersistenceError::Storage);
    cx.executor().advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(
        shell.read_with(cx, |shell, _| shell.persistence_warning.message),
        Some(PersistenceError::Storage)
    );
    draw(cx);
    assert!(cx.debug_bounds("configuration-save-warning").is_some());
    cx.executor().advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    assert!(shell.read_with(cx, |shell, _| shell.persistence_warning.message.is_some()));
    saved.lock().unwrap().error = None;
    cx.executor().advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    assert!(shell.read_with(cx, |shell, _| shell.persistence_warning.message.is_none()));
    draw(cx);
    assert!(cx.debug_bounds("configuration-save-warning").is_none());
}

#[gpui_kit::gpui::test]
fn application_navigation_gap_changes_only_the_navigation_rail(cx: &mut TestAppContext) {
    let (shell, cx) = fixture_without_forced_focus(cx);
    let top = cx.debug_bounds("nav-Terminal").unwrap();
    let sessions = cx.debug_bounds("nav-Sessions").unwrap();
    assert!((f32::from(sessions.top() - top.bottom()) - 8.0).abs() < 0.5);
    shell.update(cx, |shell, cx| {
        shell.state.store.borrow_mut().set_navigation_icon_gap(20.0);
        cx.notify();
    });
    draw(cx);
    let next_top = cx.debug_bounds("nav-Terminal").unwrap();
    let next_sessions = cx.debug_bounds("nav-Sessions").unwrap();
    assert!((f32::from(next_sessions.top() - next_top.bottom()) - 20.0).abs() < 0.5);
    assert_eq!(top.size, next_top.size);
    assert_eq!(top.origin, next_top.origin);
}

#[gpui_kit::gpui::test]
fn shared_profile_navigation_preferences_refresh_both_windows(cx: &mut TestAppContext) {
    let mut other_context = cx.clone();
    let (first, first_cx) = fixture_without_forced_focus(cx);
    let shared = first.read_with(first_cx, |shell, _| shell.state.store.clone());
    first.update(first_cx, |shell, cx| shell.start_persistence_poll(cx));
    let (second, second_cx) = fixture_without_forced_focus(&mut other_context);
    second.update(second_cx, |shell, cx| {
        shell.state.store = shared.clone();
        shell.start_persistence_poll(cx);
    });
    draw(first_cx);
    draw(second_cx);
    // No notify on either shell: this models a preference committed elsewhere
    // through the same application profile, while these windows are idle.
    shared.borrow_mut().set_navigation_icon_gap(17.0);
    first_cx.background_executor.advance_clock(std::time::Duration::from_secs(1));
    draw(first_cx);
    draw(second_cx);
    for visual in [first_cx, second_cx] {
        let top = visual.debug_bounds("nav-Terminal").unwrap();
        let sessions = visual.debug_bounds("nav-Sessions").unwrap();
        assert!((f32::from(sessions.top() - top.bottom()) - 17.0).abs() < 0.5);
    }
}
