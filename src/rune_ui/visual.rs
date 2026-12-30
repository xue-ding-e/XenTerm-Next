//! Render the production view offscreen. No user profile, sockets or desktop input.
use super::*;
use crate::config::{ConfigFile, SavedState};
use rune::{Env, Runtime};

mod caret;
mod interactions;
mod minimum;
pub(super) mod pane_layout;
mod tree_selection;

fn fixture() -> State {
    let mut cache = ConfigFile::default();
    for (index, name) in [
        "开发环境主机",
        "实验室构建节点 A",
        "文档预览服务",
        "测试笔记本",
        "build-agent",
        "集成环境服务器",
        "开发集群控制节点",
        "ubuntu 24",
        "测试环境数据库",
        "容器节点",
        "远程工作站",
        "每日构建任务",
        "files.example.org",
    ]
    .into_iter()
    .enumerate()
    {
        let mut session = Session::new_empty();
        session.id = format!("demo-{index}");
        session.kind = SessionKind::Ssh;
        session.name = name.into();
        session.host = format!("192.0.2.{}", index + 1);
        session.port = 22;
        session.user = "demo".into();
        cache.session_recent.push(session.id.clone());
        cache.sessions.push(session);
    }
    // No saved folders in the reference list. "常用" is a virtual group.
    let store = ConfigStore {
        path: std::path::PathBuf::new(),
        backup_dir: None,
        saved_state: Mutex::new(SavedState::of_cache(&cache)).into(),
        cache,
        key: [0; 32],
        keyring_enabled: false,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut state = State::new(Rc::new(RefCell::new(store)), Arc::new(runtime));
    state.browse_scope = BrowseScope::Recent;
    for i in [0, 2, 4, 6, 7, 8, 10, 11] {
        state.session_aux.insert(
            format!("demo-{i}"),
            SessionAuxState {
                system: Some(if i == 0 { "CentOS" } else { "Ubuntu" }.into()),
                cores: Some(if i == 0 { 20 } else { 4 }),
                round_trip_ms: Some(if i == 10 { 208 } else { 7 + i * 3 }),
                storage: Some(98 * 1024 * 1024 * 1024),
                resource_memory: Some((1024, 8 * 1024 * 1024)),
                ..Default::default()
            },
        );
    }
    state.session_aux.insert(
        "demo-3".into(),
        SessionAuxState {
            system: Some("Linux".into()),
            ..Default::default()
        },
    );
    state
}

fn layout(state: State, size: (f32, f32), scale: f32) -> Runtime<State> {
    let mut rt = Runtime::new(state, view, size, Env::new(true, scale));
    rt.headless_chrome(rune::Chrome::DEFAULT, Some(chrome::frame()), false);
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
        rt.settle_all();
    }
    rt
}

fn single_connection_group(state: &mut State) {
    {
        let mut store = state.store.borrow_mut();
        store.cache.session_recent.clear();
        store.cache.groups.push("Lab".into());
        store.cache.sessions[0].group = "Lab".into();
    }
    state.refresh();
    state.set_scope(BrowseScope::All);
}

fn demo_terminal(state: &mut State) {
    use crate::session::protocol::SystemDetails;
    let id = "demo-0".to_string();
    state.workspace = Workspace::Terminal;
    state.open_tabs = vec![id.clone(), "demo-1".into()];
    state.selected = Some(id.clone());
    let mut buffer = terminal_grid::new_buffer(&state.store.borrow(), 46, 100);
    let content = concat!(
        "Welcome to Ubuntu 24.04 LTS (GNU/Linux x86_64)\r\n\r\n",
        "  * Documentation: \x1b[36mhttps://help.ubuntu.com\x1b[0m\r\n",
        "  * Support:       \x1b[36mhttps://ubuntu.com/pro\x1b[0m\r\n\r\n",
        "System information\r\n\r\n",
        "  System load:    0.04          Processes:           98\r\n",
        "  Usage of /:     24%           Users logged in:      1\r\n",
        "  Memory usage:   32%           IPv4 for eth0: 192.0.2.1\r\n\r\n",
        "\x1b[32mdemo@example\x1b[0m:\x1b[34m~\x1b[0m$ ls -la\r\n",
        "drwxr-xr-x  5 demo demo 4096 Dec 01 10:30 \x1b[1;34mprojects\x1b[0m\r\n",
        "drwxr-xr-x  2 demo demo 4096 Dec 01 11:02 \x1b[1;34m文档\x1b[0m\r\n",
        "-rw-r--r--  1 demo demo 2048 Dec 01 10:40 README.md\r\n\r\n",
        "demo@example:~$ pwd\r\n",
        "/home/demo\r\n",
        "demo@example:~$ cd projects\r\n",
        "demo@example:~/projects$ git status\r\n",
        "On branch main\r\n",
        "nothing to commit, working tree clean\r\n\r\n",
        "demo@example:~/projects$ ",
    );
    buffer.ingest(content.as_bytes());
    state.terminal_screens.insert(id.clone(), buffer.render());
    state
        .term_buffers
        .insert(id.clone(), Arc::new(Mutex::new(buffer)));
    state.terminal_sizes.insert(id.clone(), (100, 46));
    let names = [
        ".cache",
        ".config",
        ".local",
        ".ssh",
        "bin",
        "projects",
        "public",
        "文档",
        "App.vue",
        "README.md",
        "config.toml",
        "notes.txt",
        "build.sh",
        "archive.tar.gz",
        "test-data.json",
        "server.log",
        ".bashrc",
        ".profile",
        "demo.sql",
        "data.csv",
        "package.json",
        "integration-test.rs",
        "compose.yaml",
    ];
    let entries = names
        .into_iter()
        .enumerate()
        .map(|(i, n)| RemoteEntry {
            name: n.into(),
            full_path: format!("/home/demo/{n}"),
            is_dir: i < 8,
            size: if i < 8 { 0 } else { 1024 * i as u64 },
            modified: 1732694800,
            mode: if i < 8 { 0o755 } else { 0o644 },
        })
        .collect::<Vec<_>>();
    let mut view = SftpTabState {
        browser: SftpBrowserState::new("/home/demo"),
        path: "/home/demo".into(),
        entries: entries.clone(),
        ..Default::default()
    };
    view.browser.set_entries("/home/demo", entries);
    state.sftp_views.insert(id.clone(), view);
    for i in 0..30 {
        state.apply_session_event(
            &id,
            state.session_aux[&id].generation,
            SessionEvent::ResourceStats {
                cpu_sampled: true,
                cpu_percent: (((i * 17 + 3) % 34) as f32 + 2.) / 100.,
                mem_used_kib: 2_680_000,
                mem_total_kib: 8_388_608,
                swap_used_kib: 0,
                swap_total_kib: 0,
                net: vec![("eth0".into(), (i * 12159) % 165000, (i * 3250) % 38500)],
                disks: vec![("/".into(), 72 << 30, 98 << 30)],
                local_storage: Some((72 << 30, 98 << 30)),
                current_user: "demo".into(),
                procs: vec![],
                sys: (i == 0).then(|| SystemDetails {
                    overview: vec![
                        ("Operating system".into(), "Ubuntu 24.04 LTS".into()),
                        ("Hostname".into(), "example".into()),
                    ],
                    cpu_info: vec![("Cores".into(), "4".into())],
                    ..Default::default()
                }),
            },
        );
    }
}

#[test]
fn command_highlighting_preserves_output_and_explicit_ansi() {
    let state = fixture();
    let mut b = terminal_grid::new_buffer(&state.store.borrow(), 10, 90);
    b.ingest(b"root@example:~# ls -la\r\nroot@example:~# pwd\r\nplain ls pwd\r\nroot@example:~# \x1b[31mls\x1b[0m\r\n");
    let screen = b.render();
    assert!(screen
        .spans
        .iter()
        .any(|s| s.row == 0 && s.col == 16 && s.text == "ls" && s.bold));
    assert!(screen
        .spans
        .iter()
        .any(|s| s.row == 1 && s.col == 16 && s.text == "pwd" && s.bold));
    assert!(!screen.spans.iter().any(|s| s.row == 2 && s.bold));
    let red = screen
        .spans
        .iter()
        .find(|s| s.row == 3 && s.text == "ls")
        .unwrap();
    assert!(!red.bold && red.fg.r > red.fg.g);
    assert_eq!(b.displayed_text[0], "root@example:~# ls -la");
    b.ingest(b"\x1b[?1049h\x1b[2J\x1b[Hroot@example:~# pwd");
    let screen = b.render();
    assert!(screen.is_alt && !screen.spans.iter().any(|s| s.bold));
}

fn bounds(rt: &Runtime<State>, key: &str) -> [f32; 4] {
    rt.elements()
        .iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing {key}"))
        .rect
}

fn check_rect(rt: &Runtime<State>, key: &str, expected: [f32; 4]) {
    let actual = bounds(rt, key).map(|p| p * 1.25);
    for (a, b) in actual.iter().zip(expected) {
        assert!(
            (a - b).abs() <= 1.01,
            "{key} at 125%: {actual:?} vs {expected:?}"
        );
    }
}

fn demo_prompt(s: &mut State, page: &str) {
    use tokio::sync::oneshot;
    let host = String::from("gateway.example.org");
    match page {
        "ask-key" | "ask-changed" => s.enqueue_login(
            "demo-0",
            SessionEvent::HostKeyPrompt {
                host,
                port: 22,
                key_type: "ssh-ed25519".into(),
                fingerprint: "SHA256:DemoFixtureOnlyDemoFixtureOnlyDemoFixtureOnly".into(),
                changed: page == "ask-changed",
                responder: HostKeyResponder::new(oneshot::channel().0),
            },
        ),
        "ask-code" => s.enqueue_login(
            "demo-0",
            SessionEvent::MfaPrompt {
                host,
                session_id: "demo-0".into(),
                prompt: "请输入身份验证器显示的 6 位数字。".into(),
                echo: false,
                responder: MfaResponder::new(oneshot::channel().0),
            },
        ),
        "ask-login" => s.enqueue_login(
            "demo-0",
            SessionEvent::CredentialPrompt {
                host,
                session_id: "demo-0".into(),
                user: String::new(),
                need_user: true,
                need_password: true,
                responder: CredentialResponder::new(oneshot::channel().0),
            },
        ),
        "ask-paste" | "ask-paste-short" => {
            s.enqueue_paste(
                "demo-0",
                "pwd\nls -la\nprintf 'ready\\n'\n".repeat(if page == "ask-paste" {
                    1
                } else {
                    150
                }),
            );
        }
        _ => unreachable!(),
    }
}

#[test]
fn connection_prompts_share_a_fixed_footer_and_keep_long_text_inside() {
    for size in [(1280., 740.), (640., 480.), (466., 354.), (360., 320.)] {
        for (page, key) in [
            ("ask-key", "host-key-overlay"),
            ("ask-changed", "host-key-overlay"),
            ("ask-code", "mfa-overlay"),
            ("ask-login", "credential-overlay"),
            ("ask-paste-short", "paste-overlay"),
        ] {
            let mut state = fixture();
            demo_prompt(&mut state, page);
            let rt = layout(state, size, 1.25);
            let [x, y, w, h] = bounds(&rt, key);
            let [fx, fy, fw, fh] = bounds(&rt, "prompt-actions");
            let [dx, dy, dw, dh] = bounds(&rt, "prompt-dismiss");
            let [ax, ay, aw, ah] = bounds(&rt, "prompt-accept");
            assert!(
                x >= 0. && y >= 43. && x + w <= size.0 + 0.1 && y + h <= size.1 + 0.1,
                "{page} in {size:?} is {:?}",
                [x, y, w, h]
            );
            assert!((x * 2. + w - size.0).abs() < 0.1);
            assert!((fh - 32.).abs() < 0.1 && dh == ah && ah == 32.);
            assert!(fx >= x && fy + fh <= y + h && fx + fw <= x + w + 0.1);
            assert!(
                dx >= fx && dy == ay && dx + dw < ax && ax + aw <= fx + fw + 0.1,
                "{page} at {size:?} footer {fx}..{} vs {dx}..{}",
                fx + fw,
                ax + aw
            );
            if page == "ask-changed" || page == "ask-key" {
                let [px, _, pw, _] = bounds(&rt, "host-fingerprint");
                assert!(px >= x && px + pw <= x + w);
                assert_eq!(
                    rt.elements()
                        .iter()
                        .any(|e| e.key.as_deref() == Some("trust-once")),
                    page == "ask-key"
                );
            }
        }
    }
}

#[test]
fn an_exiting_trust_dialog_cannot_answer_a_reopened_tabs_question() {
    let mut state = fixture();
    demo_prompt(&mut state, "ask-key");
    let mut rt = layout(state, (700., 500.), 1.25);
    let (x, y) = rt.find("prompt-dismiss").unwrap();
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.state.cancel_prompts_for("demo-0");
    assert!(rt.state.prompts.is_empty());
    // Before repaint the old geometry is still present, although its
    // responder is cancelled. Reuse the same tab immediately.
    assert!(rt.find("host-key-overlay").is_some());
    demo_prompt(&mut rt.state, "ask-key");
    rt.pointer_up(x, y);
    interactions::frames(&mut rt);
    assert_eq!(rt.state.prompts.len(), 1);
    assert!(rt.state.prompts[0].belongs_to("demo-0"));
    assert!(rt.find("host-key-overlay").is_some());
    interactions::click(&mut rt, "prompt-dismiss");
    assert!(rt.state.prompts.is_empty());
    assert!(rt.find("host-key-overlay").is_none());
}

#[test]
fn queued_prompts_only_render_for_their_original_tab_and_connection() {
    let mut state = fixture();
    let old = state.session_aux["demo-0"].generation;
    demo_prompt(&mut state, "ask-key");
    state.enqueue_paste("demo-2", "pwd\n".into());
    assert_eq!(state.prompts.len(), 2);
    state.close_tab("demo-0".into());
    state.session_aux.insert(
        "demo-0".into(),
        SessionAuxState {
            generation: uuid::Uuid::new_v4(),
            ..Default::default()
        },
    );
    state.apply_session_event(
        "demo-0",
        old,
        SessionEvent::HostKeyPrompt {
            host: "stale.example.org".into(),
            port: 22,
            key_type: "ssh-ed25519".into(),
            changed: false,
            fingerprint: "retired".into(),
            responder: HostKeyResponder::new(tokio::sync::oneshot::channel().0),
        },
    );
    assert_eq!(state.prompts.len(), 1);
    assert!(state.prompts.front().unwrap().belongs_to("demo-2"));
    let rt = layout(state, (640., 480.), 1.25);
    assert!(bounds(&rt, "paste-overlay")[2] > 0.);
    assert!(!rt
        .elements()
        .iter()
        .any(|e| e.key.as_deref() == Some("host-key-overlay")));
}

#[cfg(feature = "remote-desktop")]
#[test]
fn rdp_and_ssh_login_use_the_same_field_and_button_metrics() {
    for size in [(1100., 720.), (480., 420.), (364., 324.)] {
        let mut ssh = fixture();
        demo_prompt(&mut ssh, "ask-login");
        let mut rdp = fixture();
        viewer::preview_rdp(&mut rdp, true);
        let ssh = layout(ssh, size, 1.25);
        let rdp = layout(rdp, size, 1.25);
        for (a, b) in [
            ("credential-user", "rdp-user"),
            ("credential-secret", "rdp-secret"),
            ("prompt-accept", "prompt-accept"),
            ("prompt-dismiss", "prompt-dismiss"),
        ] {
            let left = bounds(&ssh, a);
            let right = bounds(&rdp, b);
            assert_eq!(&left[2..], &right[2..], "{a} vs {b} at {size:?}");
            assert_eq!(left[3], 32.);
        }
    }
}

#[test]
fn protocol_dialog_sort_handles_and_visibility_controls_fit_independently() {
    for (w, h) in [(1440., 900.), (880., 540.), (476., 374.), (360., 315.)] {
        let mut state = fixture();
        state.open_protocols();
        let rt = layout(state, (w, h), 1.25);
        let [x, y, width, height] = bounds(&rt, "protocol-dialog");
        let [sx, sy, sw, sh] = bounds(&rt, "save-protocols");
        assert!(x >= 0. && y >= 43. && x + width <= w + 0.1 && y + height <= h + 0.1);
        assert!(sx + sw <= x + width && sy + sh <= y + height && sw == 60. && sh == 32.);
        for id in ["ssh", "rdp", "telnet", "forward", "vnc"] {
            let [lx, ly, lw, lh] = bounds(&rt, &format!("protocol-item-{id}"));
            let [bx, by, bw, bh] = bounds(&rt, &format!("show-{id}"));
            assert!(bx > lx + 60. && bx + bw <= lx + lw && by >= ly && by + bh <= ly + lh);
            assert!((26.0..=42.0).contains(&lh));
            assert!(
                ly + lh <= sy + 0.1,
                "{size} {id}: {ly}+{lh} reaches save at {sy}",
                size = h
            );
        }
    }
}

fn saved_protocol_view(s: &mut State) {
    use crate::config::{ConnectionCenterDisplay, ConnectionTableDisplay, DisplayMode};
    let mut prefs = ConnectionCenterDisplay {
        order: vec![
            "vnc".into(),
            "unrecognised".into(),
            "rdp".into(),
            "vnc".into(),
        ],
        hidden: vec!["forward".into(), "telnet".into()],
        sidebar_width: Some(287.),
        ..Default::default()
    };
    prefs.tables.insert(
        "vnc".into(),
        ConnectionTableDisplay {
            order: vec![
                "display".into(),
                "name".into(),
                "address".into(),
                "operation".into(),
            ],
            hidden: vec!["check".into(), "note".into(), "operation".into()],
            widths: [("name".into(), 174.)].into_iter().collect(),
        },
    );
    {
        let mut store = s.store.borrow_mut();
        store.cache.connection_center = Some(prefs);
        for (i, session) in store.cache.sessions.iter_mut().take(3).enumerate() {
            session.kind = SessionKind::Vnc;
            session.port = 5900;
            session.remote_display.mode =
                [DisplayMode::Fit, DisplayMode::Original, DisplayMode::Crop][i];
        }
    }
    s.refresh();
    s.load_manager_display();
}

#[test]
fn saved_tabs_and_columns_are_local_to_the_protocol() {
    let mut s = fixture();
    saved_protocol_view(&mut s);
    assert_eq!(
        s.visible_protocols().collect::<Vec<_>>(),
        [ProtocolPage::Vnc, ProtocolPage::Rdp, ProtocolPage::Ssh]
    );
    assert_eq!(s.protocol_page, ProtocolPage::Vnc);
    assert!(s.connection_table.is_column_hidden("note"));
    assert!(!s.connection_table.is_column_hidden("operation"));
    assert_eq!(s.connection_table.column_width("name"), Some(174.));
    s.set_protocol(ProtocolPage::Ssh);
    assert!(!s.connection_table.is_column_hidden("note"));
    assert_eq!(s.connection_table.column_width("name"), None);
    s.set_protocol(ProtocolPage::Vnc);
    let rt = layout(s, (1312., 752.), 1.25);
    assert_eq!(bounds(&rt, "manager-sidebar")[2], 287.);
    assert!(bounds(&rt, "protocol-VNC")[0] < bounds(&rt, "protocol-RDP")[0]);
    assert!(rt.find("protocol-Telnet").is_none());
    assert!(rt.find("connect-demo-0").is_some());
    assert!(rt.find("table-check-all").is_none());
    assert!(rt
        .elements()
        .iter()
        .any(|e| e.text.as_deref() == Some("裁剪")));
}

#[test]
fn collapsed_tree_can_be_opened_on_even_the_narrowest_layout() {
    for width in [360., 480., 600.] {
        let mut s = fixture();
        s.manager.drawer = true;
        let rt = layout(s, (width, 480.), 1.25);
        let [x, _, w, _] = bounds(&rt, "manager-sidebar");
        assert!(w >= 248. && x + w <= width - 30.);
        let [sx, _, sw, _] = bounds(&rt, "tree-new");
        assert!(sx + sw <= x + w);
        assert!(rt.find("show-sidebar").is_some());
    }
}

#[test]
fn concurrent_command_review_has_a_fixed_footer_and_no_unreviewed_submit() {
    for (w, h) in [(1280., 780.), (720., 530.), (480., 390.)] {
        for review in [false, true] {
            let mut s = fixture();
            demo_terminal(&mut s);
            s.preview_concurrent(review);
            let rt = layout(s, (w, h), 1.25);
            let [x, y, ww, hh] = bounds(&rt, "concurrent-dialog");
            let [sx, sy, sw, sh] = bounds(&rt, "concurrent-confirm");
            assert!(x >= 0. && y >= 43. && x + ww <= w + 0.1 && y + hh <= h + 0.1);
            assert!(sx + sw <= x + ww && sy + sh <= y + hh && sh == 32.);
            assert!(rt.find("concurrent-command").is_some());
        }
    }
}

#[test]
fn batch_toolbar_and_confirmation_stay_inside_the_connection_panel() {
    for width in [360., 540., 760., 900., 1050., 1220., 1692.] {
        let mut s = fixture();
        s.preview_batch("batch");
        let rt = layout(s, (width, 580.), 1.25);
        let [bx, by, bw, bh] = bounds(&rt, "batch-toolbar");
        for e in rt
            .elements()
            .iter()
            .filter(|e| e.path.contains("/batch-toolbar/") && e.label.is_some())
        {
            let [x, y, w, h] = e.rect;
            assert!(
                x >= bx && x + w <= bx + bw + 0.1 && y >= by && y + h <= by + bh + 0.1,
                "at {width}: {:?} {:?}",
                e.label,
                e.rect
            );
        }
        let [x, _, w, h] = bounds(&rt, "batch-clear");
        assert!(x + w < width && h == 24.);
    }
    for page in ["batch-delete", "batch-copy", "batch-move", "batch-open"] {
        let mut s = fixture();
        s.preview_batch(page);
        let rt = layout(s, (420., 380.), 1.25);
        let [x, y, w, h] = bounds(&rt, "batch-dialog");
        let [sx, sy, sw, sh] = bounds(&rt, "batch-submit");
        assert!(x > 0. && y >= 43. && x + w <= 420. && y + h <= 380.);
        assert!(sh == 32. && sx + sw <= x + w && sy + sh <= y + h);
    }
}

#[test]
fn global_results_fit_whole_rows_and_omit_hidden_protocols() {
    for (w, h) in [(1440., 900.), (760., 540.), (480., 364.), (360., 320.)] {
        let mut s = fixture();
        s.preview_palette("");
        let rt = layout(s, (w, h), 1.25);
        let [x, y, width, height] = bounds(&rt, "global-search-panel");
        let [sx, sy, sw, sh] = bounds(&rt, "global-query");
        let [rx, ry, rw, rh] = bounds(&rt, "global-results");
        assert!(x >= 0. && y >= 43. && x + width <= w && y + height <= h);
        assert!(sx >= x && sy >= y && sx + sw <= x + width && sy + sh <= ry);
        assert!(rx >= x && rx + rw <= x + width && ry + rh <= y + height);
        assert_eq!(rh % 46., 0.);
        assert!(rt
            .elements()
            .iter()
            .any(|e| e.path.ends_with("/global-rows/hit-0") && e.rect[3] == 46.));
    }
    let mut s = fixture();
    saved_protocol_view(&mut s);
    s.preview_palette("Telnet");
    let rt = layout(s, (920., 710.), 1.25);
    assert!(rt.find("no-search-results").is_some());
    let mut s = fixture();
    s.preview_palette("ssh demo@example.org:2222");
    let rt = layout(s, (920., 710.), 1.25);
    assert!(rt
        .elements()
        .iter()
        .any(|e| e.text.as_deref() == Some("填写 SSH 连接")));
}

#[test]
fn manager_spacing_at_reference_scale() {
    // These numbers are physical bounds measured in the 2115 × 1426 reference.
    // Do not derive them from the theme. This catches simultaneous token changes.
    let rt = layout(fixture(), (1692., 1140.8), 1.25);
    check_rect(&rt, "window-toolbar", [0., 0., 2115., 54.]);
    check_rect(&rt, "protocol-bar", [0., 54., 2115., 60.]);
    check_rect(&rt, "active-underline", [13., 112., 38., 2.]);
    check_rect(&rt, "manager-sidebar", [0., 114., 424., 1312.]);
    check_rect(&rt, "tree-refresh", [215., 128., 30., 30.]);
    check_rect(&rt, "tree-new-group", [255., 128., 75., 30.]);
    check_rect(&rt, "tree-new", [340., 128., 69., 30.]);
    check_rect(&rt, "tree-folder-recent", [40., 260., 373., 30.]);
    check_rect(&rt, "manager-search", [519., 127., 310., 30.]);
    check_rect(&rt, "new-connection", [1822., 127., 30., 30.]);
    check_rect(&rt, "connection-table-frame", [428., 172., 1683., 1254.]);
    for i in 0..13 {
        check_rect(
            &rt,
            &format!("connect-demo-{i}"),
            [1903., 242. + 65. * i as f32, 62., 40.],
        );
    }
}

#[test]
fn manager_buttons_stay_in_bounds_across_dpi_and_widths() {
    for (width, scale) in [
        (1692., 1.25),
        (1600., 1.),
        (1280., 1.5),
        (1080., 1.25),
        (900., 1.),
        (810., 1.5),
        (640., 1.25),
        (480., 1.),
    ] {
        let rt = layout(fixture(), (width, 720.), scale);
        let [x, y, w, h] = bounds(&rt, "connect-demo-0");
        let [next_x, next_y, _, _] = bounds(&rt, "connect-demo-1");
        let [more, _, more_width, _] = bounds(&rt, "session-actions-demo-0-trigger");
        assert!((x - next_x).abs() < 0.1 && (next_y - y - 52.).abs() < 0.1);
        assert!((w - 49.6).abs() < 0.1 && (h - 32.).abs() < 0.1);
        assert!(
            x + w <= more && more + more_width <= width,
            "at {width}×{scale} connect {x}+{w}, more {more}+{more_width}"
        );
        let [sx, _, sw, _] = bounds(&rt, "manager-search");
        let [new, _, nw, _] = bounds(&rt, "new-connection");
        assert!(
            sx >= 0. && sx + sw <= new && new + nw <= width,
            "at {width}×{scale} search {sx}+{sw}, new {new}+{nw}"
        );
    }
}

#[test]
fn resource_tags_fit_after_resizing_the_window_or_the_column() {
    // A smaller window now scrolls a full-width information column. A
    // deliberately narrowed column still collapses tags to a count.
    for (width, scale, narrow) in [
        (1692., 1.25, false), (1280., 1., false), (1216., 1.5, false),
        (700., 1.25, false), (1280., 1., true), (1216., 1.5, true),
    ] {
        let mut state = fixture();
        if narrow {
            state.connection_table.set_column_width("info", 150.);
        }
        let rt = layout(state, (width, 700.), scale);
        let [x, _, w, _] = bounds(&rt, "system-tags-demo-0");
        let mut count = 0;
        let mut overflow = false;
        for item in rt
            .elements()
            .iter()
            .filter(|e| e.path.contains("/system-tags-demo-0/"))
        {
            let [left, _, width, _] = item.rect;
            assert!(
                left >= x - 0.1 && left + width <= x + w + 0.1,
                "{} crosses information column: {:?} vs {x}+{w}",
                item.path,
                item.rect
            );
            if let Some(text) = &item.text {
                count += 1;
                overflow |= text.starts_with('+');
            }
        }
        if !narrow {
            assert_eq!(count, 4);
            assert!(!overflow);
        } else {
            assert!(overflow && count >= 2, "at {width}: {count} tags");
        }
    }
}

#[test]
fn editor_bounds_and_footer_are_independent_of_content() {
    for (w, h) in [
        (1344., 864.),
        (700., 840.),
        (700., 500.),
        (940., 622.),
        (648., 472.),
        (472., 604.),
        (500., 355.),
    ] {
        for page in [
            "basic",
            "hops",
            "forwards",
            "proxy",
            "proxy-env",
            "init",
            "init-empty",
        ] {
            let mut state = fixture();
            if page == "basic" {
                state.open_connection_editor();
            } else {
                state.editor_preview(page);
            }
            let rt = layout(state, (w, h), 1.25);
            let [x, y, width, height] = bounds(&rt, "connection-editor-overlay");
            assert!(
                (x * 2. + width - w).abs() < 1.0 && (y * 2. + height - h).abs() < 1.0
                    && y >= 7.9 && y + height <= h,
                "{w}×{h}: {x} {y} {width} {height}"
            );
            let [fx, fy, fw, fh] = bounds(&rt, "editor-actions");
            assert!(fx >= x && fx + fw <= x + width + 0.1 && (fy + fh - y - height).abs() < 0.1);
            let [sx, sy, sw, sh] = bounds(&rt, "editor-save");
            assert!(
                (sw - 88.).abs() < 0.1
                    && (sh - 32.).abs() < 0.1
                    && sy >= fy
                    && sx + sw <= fx + fw + 0.1
            );
            for e in rt.elements().iter().filter(|e| {
                e.key
                    .as_deref()
                    .is_some_and(|k| k.starts_with("editor-body-") || k == "editor-navigation")
            }) {
                assert!(
                    e.rect[1] + e.rect[3] <= fy,
                    "content overlaps footer at {w}×{h}"
                );
            }
            if w == 1344. && page == "basic" {
                assert_eq!([width, height], [820., 657.]);
                let [_, host_y, _, _] = bounds(&rt, "connection-host");
                let [_, port_y, _, _] = bounds(&rt, "connection-port");
                assert_eq!(port_y, host_y);
                assert!((bounds(&rt, "connection-name")[1] + 121.5 - host_y).abs() <= 1.);
                let note = bounds(&rt, "connection-note");
                assert!(note[1] + note[3] < fy);
            }
        }
    }
}

#[test]
fn dock_and_terminal_spacing_match_the_reference_workspace() {
    let mut state = fixture();
    demo_terminal(&mut state);
    let rt = layout(state, (1440., 900.), 1.25);
    check_rect(&rt, "left-dock", [41., 54., 450., 1031.]);
    check_rect(&rt, "right-dock", [1389., 54., 370., 1031.]);
    check_rect(&rt, "terminal-surface", [503., 92., 875., 994.]);
    check_rect(&rt, "sftp-tools", [52., 105., 428., 55.]);
    check_rect(&rt, "terminal-status", [0., 1085., 1800., 40.]);
    assert!(rt.find("update-card").is_none());
    assert!(rt.find("manager-sidebar").is_none());
    let rows = rt
        .elements()
        .into_iter()
        .filter(|e| {
            e.key
                .as_deref()
                .is_some_and(|key| key.starts_with("sftp-entry-"))
        })
        .collect::<Vec<_>>();
    assert!(rows.len() > 2);
    assert!((rows[1].rect[1] - rows[0].rect[1] - 28.).abs() < 0.1);
}

#[test]
fn detailed_monitor_keeps_samples_scoped_and_respects_hidden_addresses() {
    for hidden in [false, true] {
        let mut state = fixture();
        demo_terminal(&mut state);
        demo_monitor(&mut state, hidden);
        let rt = layout(state, (1360., 1010.), 1.25);
        let [left, _, w, _] = bounds(&rt, "right-dock");
        for key in ["系统", "CPU", "内存", "网络", "磁盘"] {
            let [x, _, card_width, _] = bounds(&rt, key);
            assert!(x >= left && x + card_width <= left + w);
        }
        let items = rt.elements();
        let shown = items
            .iter()
            .filter(|e| e.path.contains("/ssh-monitor-"))
            .filter_map(|e| e.text.as_deref())
            .collect::<Vec<_>>();
        for value in [
            "eth-test1",
            "/srv/containers/shared-volume",
            "example",
            "192.0.2.1",
        ] {
            assert_eq!(
                shown.contains(&value),
                !hidden,
                "{value} in protected view {hidden}"
            );
        }
        assert_eq!(rt.find("copy-address").is_some(), !hidden);
    }
}

fn demo_monitor(state: &mut State, hidden: bool) {
    let id = "demo-0";
    state.manager.hide_addresses = hidden;
    state.apply_session_event(
        id,
        state.session_aux[id].generation,
        SessionEvent::ResourceStats {
            cpu_sampled: true,
            cpu_percent: 0.19,
            mem_used_kib: 3_400_000,
            mem_total_kib: 8_388_608,
            swap_used_kib: 350_912,
            swap_total_kib: 2_097_152,
            net: vec![
                ("eth0".into(), 34_850, 9_327),
                ("eth-test1".into(), 14_016, 15_999),
            ],
            disks: vec![
                ("/".into(), 72 << 30, 98 << 30),
                ("/boot".into(), 256 << 20, 512 << 20),
                ("/srv/containers/shared-volume".into(), 184 << 30, 240 << 30),
            ],
            local_storage: Some((256 << 30, 338 << 30)),
            current_user: "demo".into(),
            procs: vec![],
            sys: None,
        },
    );
    state
        .session_aux
        .get_mut(id)
        .unwrap()
        .monitor
        .preview_details();
}

#[test]
fn smaller_workspaces_keep_a_visible_terminal() {
    for (w, h) in [
        (1280., 750.),
        (960., 550.),
        (810., 440.),
        (660., 400.),
        (480., 340.),
    ] {
        let mut state = fixture();
        demo_terminal(&mut state);
        let rt = layout(state, (w, h), 1.25);
        let [x, y, tw, th] = bounds(&rt, "terminal-surface");
        assert!(
            x >= 0. && tw >= 150. && x + tw <= w && y + th <= h - 31. && th >= 180.,
            "terminal should fit at {w}x{h}: {x} {y} {tw} {th}"
        );
        let [close, _, cw, _] = bounds(&rt, "window-close");
        assert!((close + cw - w).abs() < 0.1);
    }
}

#[test]
fn sftp_tools_keep_their_hit_area_and_fit_in_the_dock() {
    for (width, scale) in [
        (1440., 1.25),
        (1024., 1.25),
        (1000., 1.25),
        (1200., 1.),
        (840., 1.5),
    ] {
        let mut state = fixture();
        demo_terminal(&mut state);
        let rt = layout(state, (width, 680.), scale);
        let [x, y, w, h] = bounds(&rt, "sftp-tools");
        let mut buttons = vec![];
        for e in rt
            .elements()
            .iter()
            .filter(|e| e.path.contains("/sftp-tools/"))
        {
            let [bx, by, bw, bh] = e.rect;
            assert!(
                bx >= x - 0.1 && bx + bw <= x + w + 0.1 && by >= y - 0.1 && by + bh <= y + h + 0.1,
                "tool at {:?} vs ({x} {y} {w} {h})",
                e.rect
            );
            if e.label.is_some() && bw == 24. && bh == 24. {
                buttons.push((e.label.clone().unwrap(), bx));
            }
        }
        assert!(
            buttons.iter().any(|(name, _)| name == "新建文件"),
            "file action missing: {buttons:?}"
        );
        for pair in buttons.windows(2) {
            let gap = pair[1].1 - pair[0].1 - 24.;
            assert!(
                (2.9..=6.1).contains(&gap),
                "unexpected gap {gap} at {width}"
            );
        }
        if w >= 295. {
            assert_eq!(buttons.len(), 11);
        } else {
            assert!(rt.find("sftp-overflow-demo-0-trigger").is_some());
        }
    }
}

#[test]
fn file_column_controls_and_editor_fit_their_windows() {
    let mut state = fixture();
    demo_terminal(&mut state);
    state
        .active_sftp_view_mut()
        .unwrap()
        .ui
        .preview("files-columns");
    let rt = layout(state, (1440., 900.), 1.25);
    let [x, _, w, _] = bounds(&rt, "left-dock");
    let [mx, _, mw, _] = bounds(&rt, "file-columns-demo-0-menu");
    assert!(
        mx >= x && mx + mw <= x + w,
        "column picker extends into the terminal"
    );
    for (w, h) in [(1024., 614.), (740., 420.), (550., 700.)] {
        let mut state = fixture();
        demo_terminal(&mut state);
        state
            .active_sftp_view_mut()
            .unwrap()
            .ui
            .preview("files-editor");
        let rt = layout(state, (w, h), 1.25);
        let [x, y, width, height] = bounds(&rt, "remote-file-dialog");
        assert!(x >= 0. && y >= 43. && x + width <= w + 0.5 && y + height <= h + 0.5);
        let [sx, sy, sw, sh] = bounds(&rt, "file-action-submit");
        assert!(sx >= x && sy >= y && sx + sw <= x + width && sy + sh <= y + height);
    }
}

#[test]
fn tunnel_fields_and_footer_fit_above_and_below_the_height_breakpoint() {
    for (width, height) in [
        (1200., 740.),
        (648., 562.),
        (539.2, 489.6),
        (510., 424.),
        (509., 424.),
        (464., 352.),
    ] {
        let mut s = fixture();
        s.set_protocol(ProtocolPage::Forward);
        s.open_forward_editor();
        let rt = layout(s, (width, height), 1.25);
        let [x, y, w, h] = bounds(&rt, "tunnel-editor");
        let [fx, fy, fw, fh] = bounds(&rt, "tunnel-actions");
        let [sx, sy, sw, sh] = bounds(&rt, "save-tunnel");
        assert!(y >= 43. && (x * 2. + w - width).abs() < 0.1 && y + h <= height);
        assert!(fx >= x && fx + fw <= x + w && (fy + fh - y - h).abs() < 0.1);
        assert!(sx + sw <= fx + fw + 0.1 && sy >= fy && sh == 32. && sw == 60.);
        let [bx, by, bw, bh] = bounds(&rt, "tunnel-bind");
        let [px, py, pw, ph] = bounds(&rt, "tunnel-port");
        assert!(
            bh == 32.
                && ph == 32.
                && bx >= x
                && px >= x
                && bx + bw <= x + w + 0.1
                && px + pw <= x + w + 0.1
        );
        if width < 510. {
            assert!(
                (py - by - bh - 8.).abs() < 0.1 && (px + pw - bx - bw).abs() < 0.1,
                "stacked address and port are misaligned at {width}"
            );
        } else {
            assert!(by == py && bx + bw < px, "address/port overlap at {width}");
        }
        if height >= 489. {
            let [_, last, _, button_h] = bounds(&rt, "tunnel-preset-9000");
            assert!(
                last + button_h <= fy,
                "{height}: last button at {} vs {fy}",
                last + button_h
            );
        }
    }
}

#[test]
fn nested_group_rows_keep_room_for_labels_and_a_visible_drop_target() {
    let mut s = fixture();
    {
        let mut store = s.store.borrow_mut();
        let mut parent = String::new();
        for i in 0..25 {
            let name = format!("文件夹{i}");
            store.cache.groups.push(name.clone());
            store.cache.group_display.insert(
                name.clone(),
                crate::config::GroupDisplay {
                    parent,
                    color: None,
                },
            );
            parent = name;
        }
        store.cache.sessions[0].group = parent;
    }
    s.refresh();
    let rt = layout(s, (1220., 1580.), 1.25);
    let [_, _, tree_w, _] = bounds(&rt, "manager-sidebar");
    let [x, _, w, _] = bounds(&rt, "tree-folder-group-文件夹24");
    assert!(x + w <= tree_w && w >= 120.);
    for width in [360., 590., 790., 900., 1112., 1320., 1692.] {
        let mut s = fixture();
        s.preview_drop(true);
        let rt = layout(s, (width, 760.), 1.25);
        let [left, _, sw, _] = bounds(&rt, "manager-search");
        let [scope, top, cw, ch] = bounds(&rt, "group-search-scope");
        for element in rt
            .elements()
            .iter()
            .filter(|e| e.path.contains("/group-search-scope/"))
        {
            let [_, y, ew, eh] = element.rect;
            assert!(
                y >= top - 0.1 && y + eh <= top + ch + 0.1,
                "switch overhang at {width}: {y}+{eh} vs {top}+{ch}"
            );
            if element.text.as_deref() == Some("当前组") {
                assert!(ew >= 36., "group label clipped in {ew} pt");
            }
        }
        let [x, _, w, _] = bounds(&rt, "new-connection");
        assert!(
            left + sw < scope && scope + cw <= x && x + w <= width && ch == 24.,
            "bad toolbar geometry at {width}: search {left}+{sw}, scope {scope}+{cw}, new {x}+{w}"
        );
        assert!(
            rt.find("connect-demo-8").is_some(),
            "global match at {width}"
        );
    }
}

#[test]
fn group_dialog_and_tree_have_independent_geometry() {
    let mut state = fixture();
    state.open_group_editor();
    let rt = layout(state, (1152., 720.), 1.25);
    let [x, y, w, h] = bounds(&rt, "group-editor-overlay");
    assert_eq!(w, 520.);
    assert!((h - 234.).abs() <= 1., "group dialog height {h}");
    assert!((x * 2. + w - 1152.).abs() < 0.5 && (y * 2. + h - 720.).abs() < 0.5);
    let mut state = fixture();
    state.preview_subgroups();
    let rt = layout(state, (1152., 720.), 1.25);
    let parent = bounds(&rt, "tree-folder-group-示例项目");
    let child = bounds(&rt, "tree-folder-group-开发");
    assert!((child[0] - parent[0] - 24.).abs() < 0.5);
    assert_eq!(parent[3], child[3]);
}

#[test]
#[ignore = "manual offscreen reference images, requires a GPU"]
fn render_connection_center() {
    use rune::render::{Gpu, Offscreen, Renderer, OFFSCREEN_FORMAT};
    let dir = std::path::PathBuf::from(
        std::env::var_os("XT_VISUAL_DIR").unwrap_or_else(|| "target/visual".into()),
    );
    std::fs::create_dir_all(&dir).unwrap();
    let gpu = Gpu::test_headless().expect("headless GPU");
    let mut scenes = Vec::new();
    for (w, h, scale, name) in [
        (2115u32, 1426u32, 1.25f32, "manager"),
        (700, 500, 1., "minimum"),
        (875, 625, 1.25, "minimum-scaled"),
        (875, 625, 1.25, "minimum-english"),
        (875, 625, 1.25, "minimum-scrolled"),
        (875, 625, 1.25, "minimum-collapsed"),
        (875, 625, 1.25, "minimum-editor"),
        (700, 840, 1., "editor-native"),
        (700, 840, 1., "editor-native-jumps"),
        (700, 840, 1., "editor-native-proxy"),
        (875, 625, 1.25, "editor-transport"),
        (875, 625, 1.25, "editor-direct"),
        (875, 625, 1.25, "editor-options-english"),
        (875, 625, 1.25, "minimum-workspace"),
        (2115, 1426, 1.25, "manager-console-hover"),
        (2010, 1160, 1.25, "manager-console-hover-english"),
        (2010, 1160, 1.25, "manager-english"),
        (872, 640, 1.25, "compact-english"),
        (2010, 1160, 1.25, "workspace-english"),
        (980, 740, 1.25, "editor-english"),
        (605, 690, 1.25, "editor-narrow-english"),
        (1350, 880, 1.25, "settings"),
        (1320, 860, 1.25, "settings-english"),
        (1320, 860, 1.25, "integration"),
        (1320, 860, 1.25, "integration-english"),
        (570, 620, 1.25, "integration-small-english"),
        (1280, 800, 1.25, "updates"),
        (1280, 800, 1.25, "updates-english"),
        (1280, 800, 1.25, "updates-progress"),
        (590, 756, 1.25, "updates-progress-small-english"),
        #[cfg(windows)]
        (1280, 800, 1.25, "updates-restart"),
        (1280, 800, 1.0, "compact"),
        (1024, 700, 1.25, "narrow"),
        (1600, 920, 1.25, "all"),
        (1400, 850, 1.25, "empty"),
        (1440, 960, 1.25, "protocols"),
        (494, 458, 1.25, "protocols-small"),
        (1640, 940, 1.25, "vnc-list"),
        (1620, 984, 1.25, "connection-columns"),
        (590, 756, 1.25, "drawer"),
        (1720, 900, 1.25, "batch"),
        (870, 692, 1.25, "batch-small"),
        (1320, 820, 1.25, "batch-delete"),
        (1180, 770, 1.25, "batch-move"),
        (700, 560, 1.25, "batch-copy"),
        (1180, 770, 1.25, "batch-open"),
        (1500, 900, 1.25, "quick-panel"),
        (1260, 820, 1.25, "quick-manage"),
        (900, 650, 1.25, "quick-edit"),
        (1320, 850, 1.25, "concurrent"),
        (760, 620, 1.25, "concurrent-review"),
        (1440, 900, 1.25, "global-search"),
        (1400, 850, 1.25, "global-host"),
        (620, 506, 1.25, "global-settings"),
        (484, 492, 1.25, "global-small"),
        (1260, 760, 1.25, "global-draft"),
        (1080, 772, 1.25, "global-empty"),
        (1680, 1080, 1.25, "editor"),
        (810, 590, 1.25, "editor-short"),
        (590, 756, 1.25, "editor-thin"),
        (1500, 900, 1.25, "hops"),
        (1500, 900, 1.25, "forwards"),
        (1500, 900, 1.25, "proxy"),
        (810, 590, 1.25, "proxy-env"),
        (1500, 900, 1.25, "init"),
        (590, 756, 1.25, "init-empty"),
        (590, 756, 1.25, "proxy-thin"),
        (590, 756, 1.25, "forwards-thin"),
        (590, 756, 1.25, "init-thin"),
        (1200, 850, 1.25, "menu"),
        (1440, 900, 1.25, "group"),
        (1500, 925, 1.25, "tunnel-editor"),
        (674, 612, 1.25, "tunnel-narrow"),
        (1650, 970, 1.25, "tunnels"),
        (1440, 900, 1.25, "subgroups"),
        (1440, 900, 1.25, "group-open"),
        (1440, 900, 1.25, "group-folded"),
        (1440, 900, 1.25, "group-reopened"),
        (1690, 1100, 1.25, "tree-selected-group"),
        (1690, 1100, 1.25, "tree-selected-recent"),
        (1690, 1100, 1.25, "tree-selected-row"),
        (1690, 1100, 1.25, "tree-selected-folded"),
        (1690, 1100, 1.25, "tree-selected-batch"),
        (875, 625, 1.25, "tree-selected-minimum"),
        (875, 625, 1.25, "tree-selected-minimum-english"),
        (875, 625, 1.25, "split-small"),
        (1920, 1100, 1.25, "split-workspace-english"),
        (1540, 945, 1.25, "drop-group"),
        (1720, 970, 1.25, "group-search"),
        (662, 705, 1.25, "group-search-small"),
        (1400, 850, 1.25, "ask-key"),
        (690, 570, 1.25, "ask-changed"),
        (1280, 810, 1.25, "ask-login"),
        (810, 650, 1.25, "ask-code"),
        (1300, 820, 1.25, "ask-paste"),
        (580, 440, 1.25, "ask-paste-short"),
        (1500, 950, 1.25, "vnc-options"),
        (1500, 950, 1.25, "rdp-options"),
        #[cfg(feature = "remote-desktop")]
        (1510, 920, 1.25, "rdp-login"),
        #[cfg(feature = "remote-desktop")]
        (1220, 780, 1.25, "rdp-waiting"),
        #[cfg(feature = "remote-desktop")]
        (1400, 880, 1.25, "vnc-fit"),
        #[cfg(feature = "remote-desktop")]
        (740, 590, 1.25, "vnc-crop"),
        (1800, 1125, 1.25, "workspace"),
        (1200, 810, 1.25, "workspace-small"),
        (1700, 1320, 1.25, "workspace-monitor-details"),
        (1370, 900, 1.25, "workspace-monitor-private"),
        (1800, 1125, 1.25, "files-list"),
        (1800, 1125, 1.25, "files-columns"),
        (1800, 1125, 1.25, "files-menu"),
        (1280, 768, 1.25, "files-editor"),
        (1250, 810, 1.25, "files-overflow"),
        (1280, 810, 1.25, "files-search"),
        (1280, 810, 1.25, "files-transfers"),
        (1280, 810, 1.25, "files-transfers-compact"),
    ] {
        let _language = interactions::Language::set(if name.ends_with("-english") {
            "en"
        } else {
            "zh"
        });
        let mut state = fixture();
        match name {
            scene if scene.starts_with("tree-selected-") => state = tree_selection::duplicates(),
            "split-small" | "split-workspace-english" => state = pane_layout::example(),
            "minimum-editor" | "editor-native" | "editor-native-jumps" | "editor-native-proxy" => {
                state.open_connection_editor()
            }
            "editor-transport" | "editor-direct" | "editor-options-english" => {
                state.open_connection_editor()
            }
            "minimum-workspace" => demo_terminal(&mut state),
            "settings" | "settings-english" => state.manager.popup = Some(manager::Popup::Settings),
            page if page.starts_with("integration") => {
                {
                    let mut store = state.store.borrow_mut();
                    store.set_mcp_enabled(true);
                    store.set_mcp_access_mode(crate::config::McpAccessMode::Restricted);
                    store.set_mcp_use_saved_credentials(true);
                    store.set_mcp_allow_commands(false);
                    store.set_mcp_allow_file_transfers(true);
                }
                state.open_integration();
            }
            page if page.starts_with("updates") => {
                state.open_updates();
                state.update.status = match page {
                    #[cfg(windows)]
                    "updates-restart" => update::Status::RestartReady,
                    p if p.contains("progress") => update::Status::Downloading(0.62),
                    _ => update::Status::Development,
                };
            }
            "editor-english" | "editor-narrow-english" => state.open_connection_editor(),
            "workspace-english" => demo_terminal(&mut state),
            page if page.starts_with("ask-") => {
                demo_terminal(&mut state);
                demo_prompt(&mut state, page);
            }
            "protocols" | "protocols-small" => state.open_protocols(),
            "vnc-list" => saved_protocol_view(&mut state),
            "connection-columns" => state.manager.popup = Some(manager::Popup::Columns),
            "drawer" => state.manager.drawer = true,
            batch if batch.starts_with("batch") => state.preview_batch(batch),
            "concurrent" => {
                demo_terminal(&mut state);
                state.preview_concurrent(false);
            }
            "concurrent-review" => {
                demo_terminal(&mut state);
                state.preview_concurrent(true);
            }
            "global-search" | "global-small" => state.preview_palette(""),
            "global-host" => state.preview_palette("测试"),
            "global-draft" => state.preview_palette("ssh demo@example.org:2222"),
            "global-empty" => state.preview_palette("not-registered"),
            "quick-panel" | "quick-manage" | "quick-edit" => {
                demo_terminal(&mut state);
                state.layout.preview_shortcuts();
                quick::preview(&mut state, name);
            }
            "workspace-monitor-details" | "workspace-monitor-private" => {
                demo_terminal(&mut state);
                demo_monitor(&mut state, name.ends_with("-private"));
            }
            "global-settings" => state.preview_palette("设置"),
            "empty" => {
                state.protocol_page = ProtocolPage::Vnc;
                state.browse_scope = BrowseScope::All;
            }
            "all" => {
                state.browse_scope = BrowseScope::All;
            }
            "editor" | "editor-thin" | "editor-short" => state.open_connection_editor(),
            scene
                if matches!(scene, "workspace" | "workspace-small")
                    || scene.starts_with("files-") =>
            {
                demo_terminal(&mut state);
                if name.starts_with("files-") {
                    state.active_sftp_view_mut().unwrap().ui.preview(name);
                }
            }
            "hops" | "forwards" | "proxy" | "proxy-env" | "init" | "init-empty" | "proxy-thin"
            | "forwards-thin" | "init-thin" => state.editor_preview(name.trim_end_matches("-thin")),
            "vnc-options" | "rdp-options" => {
                state.set_protocol(if name == "vnc-options" {
                    ProtocolPage::Vnc
                } else {
                    ProtocolPage::Rdp
                });
                state.editor_preview(name);
            }
            #[cfg(feature = "remote-desktop")]
            "rdp-login" | "rdp-waiting" => viewer::preview_rdp(&mut state, name == "rdp-login"),
            #[cfg(feature = "remote-desktop")]
            "vnc-fit" | "vnc-crop" => viewer::test_pattern(&mut state, name == "vnc-crop"),
            "group" => state.open_group_editor(),
            "subgroups" => state.preview_subgroups(),
            "group-open" | "group-folded" | "group-reopened" => single_connection_group(&mut state),
            "drop-group" => state.preview_drop(false),
            "group-search" | "group-search-small" => state.preview_drop(true),
            "tunnel-editor" | "tunnel-narrow" | "tunnels" => {
                state.set_protocol(ProtocolPage::Forward);
                for (index, kind) in ["local", "remote", "dynamic"].into_iter().enumerate() {
                    state.store.borrow_mut().cache.sessions[index]
                        .forwards
                        .push(crate::config::PortForward {
                            name: ["文档预览", "开发 Web 服务", "本机 SOCKS5 代理"][index].into(),
                            kind: kind.into(),
                            bind_addr: "127.0.0.1".into(),
                            bind_port: [8080, 9000, 1080][index],
                            host: if index == 2 {
                                "".into()
                            } else {
                                "127.0.0.1".into()
                            },
                            host_port: [80, 3000, 0][index],
                        });
                }
                if name.starts_with("tunnel-") {
                    state.open_forward_editor();
                }
            }
            "menu" => state.manager.popup = Some(manager::Popup::Session("demo-0".into())),
            _ => {}
        }
        let mut rt = layout(state, (w as f32 / scale, h as f32 / scale), scale);
        if name.starts_with("tree-selected-") {
            tree_selection::preview(&mut rt, name);
        }
        if matches!(name, "group-open" | "group-folded" | "group-reopened") {
            interactions::click(&mut rt, "toggle-group-Lab");
            interactions::click(&mut rt, "tree-folder-group-Lab");
            if name != "group-open" {
                interactions::click(&mut rt, "tree-folder-group-Lab");
            }
            if name == "group-reopened" {
                interactions::click(&mut rt, "tree-folder-group-Lab");
            }
            assert_eq!(rt.find("tree-item-demo-0").is_some(), name != "group-folded");
            assert!(rt.find("connect-demo-0").is_some());
            assert!(rt.find("connect-demo-1").is_none());
        } else if name == "minimum-collapsed" {
            interactions::click(&mut rt, "collapse-tree");
        } else if name == "minimum-scrolled" {
            minimum::scroll_data_columns(&mut rt);
        } else if name == "editor-native-jumps" {
            interactions::click(&mut rt, "editor-跳板机");
        } else if name == "editor-native-proxy" {
            interactions::click(&mut rt, "editor-代理设置");
        } else if name == "editor-transport" {
            interactions::click(&mut rt, "editor-连接设置");
        } else if name == "editor-direct" {
            interactions::click(&mut rt, "editor-代理设置");
            interactions::click(&mut rt, "ssh-disable-proxy");
        } else if name == "editor-options-english" {
            interactions::click(&mut rt, "editor-其他设置");
        }
        if name.starts_with("integration") {
            let [_, footer, _, _] = bounds(&rt, "integration-actions");
            for key in ["ai-enabled", "ai-full", "ai-credentials", "ai-commands", "ai-files", "ai-log", "ai-permission-summary"] {
                let [_, top, _, height] = bounds(&rt, key);
                assert!(height > 0. && top + height <= footer, "{name}: {key} clipped by footer");
            }
            for key in ["integration-dialog", "ai-save", "ai-cancel", "copy-cli", "copy-mcp"] {
                let [x, y, width, height] = bounds(&rt, key);
                assert!(x >= 0. && y >= 0. && x+width <= w as f32 / scale + 0.1
                    && y+height <= h as f32 / scale + 0.1 && height >= 28.,
                    "{key} in {name}: {x} {y} {width} {height}");
            }
        }
        if name.starts_with("updates") {
            let [x, y, mw, mh] = bounds(&rt, "manager-sheet");
            assert!(x >= 0. && y >= 0. && x + mw <= w as f32 / scale && y + mh <= h as f32 / scale);
            assert!(rt.find("update-check").is_none() && rt.find("update-download").is_none());
            assert_eq!(rt.find("update-restart").is_some(), name == "updates-restart");
            if name.contains("progress") {
                let [px, py, pw, ph] = bounds(&rt, "update-progress");
                assert!(pw >= mw * 0.6 && ph > 0. && px >= x && py >= y
                    && px + pw <= x + mw && py + ph <= y + mh, "progress: {name}");
            }
        }
        if name.starts_with("manager-console-hover") {
            let (x, y) = rt.find("menu-terminals-trigger").expect("console");
            rt.pointer_move(x, y);
            for _ in 0..90 {
                rt.frame(1. / 60.);
            }
            check_rect(&rt, "menu-terminals-trigger", [63., 11., 40., 43.]);
            if name == "manager-console-hover" {
                check_rect(&rt, "nav-tip-tooltip", [51., 68., 65., 40.]);
            }
            check_rect(&rt, "nav-tip-pointer", [75., 59., 16., 16.]);
        }
        let tree = rt
            .elements()
            .into_iter()
            .map(|e| format!("{:?} {} {:?}\n", e.rect, e.path, e.text.or(e.label)))
            .collect::<String>();
        std::fs::write(dir.join(format!("{name}.txt")), tree).unwrap();
        let mut renderer = Renderer::new(&gpu.device, OFFSCREEN_FORMAT);
        let target = Offscreen::new(&gpu.device, w, h);
        renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, &mut rt);
        let rgba = target.read(&gpu.device);
        image::save_buffer(
            dir.join(format!("{name}.png")),
            &rgba,
            w,
            h,
            image::ColorType::Rgba8,
        )
        .unwrap();
        if name == "manager" {
            check_rendered_connection_center(&rgba, w as usize);
        }
        if name.starts_with("tree-selected-") {
            tree_selection::assert_marker_pixels(&rt, &rgba, w as usize, scale);
        }
        if name.starts_with("manager-console-hover") {
            // A box-position check alone misses a left-aligned arrow inside
            // an otherwise correctly centred tooltip. Check rendered ink too.
            let row = &rgba[65 * w as usize * 4..66 * w as usize * 4];
            let arrow: Vec<usize> = (43..122)
                .filter(|&x| row[4 * x] >= 40).collect();
            assert!((8..=14).contains(&arrow.len()), "{name}: {arrow:?}");
            assert!((arrow[0] + arrow[arrow.len() - 1] + 1).abs_diff(166) <= 2,
                "{name}: arrow off centre {arrow:?}");
        }
        scenes.push(serde_json::json!({"id":name,"width":w,"height":h,"scale":scale}));
    }
    // Never discover images by directory scan. Only the synthetic frames from
    // this run may be listed in the local review gallery.
    let template = include_str!("../../scripts/rune-visual-gallery.html");
    let slot = "/*__RUNE_SCENES__*/ []";
    assert_eq!(template.matches(slot).count(), 1);
    let data = serde_json::to_string(&scenes).unwrap();
    std::fs::write(dir.join("index.html"), template.replace(slot, &data)).unwrap();
    std::fs::write(dir.join("scenes.json"), data).unwrap();
}

/// Check the actual raster as well as layout boxes. Fractional DIP layout
/// can round the same box to different scanlines for the label and the fill.
fn check_rendered_connection_center(rgba: &[u8], width: usize) {
    let pixel = |x: usize, y: usize| {
        let start = 4 * (y * width + x);
        &rgba[start..start + 3]
    };
    let expect = |x, y, color: [u8; 3]| {
        let actual = pixel(x, y);
        assert!(
            actual.iter().zip(color).all(|(&a, b)| a.abs_diff(b) <= 1),
            "pixel ({x},{y}) is {actual:?}, expected {color:?}"
        );
    };
    expect(320, 21, [49; 3]);
    // Structural edges are intentionally lighter than the reference to make
    // adjacent black panels and frozen headers easier to distinguish.
    let border = [69, 71, 75];
    expect(423, 300, border);
    expect(320, 272, [32, 71, 48]);
    expect(1460, 172, border);
    expect(1460, 228, [21, 23, 26]);
    expect(1460, 229, border);
    expect(1460, 230, [0; 3]);
    for i in 0..13 {
        let top = 242 + 65 * i;
        expect(1902, top + 7, [0; 3]);
        expect(1903, top + 7, [55, 165, 99]);
        expect(1964, top + 7, [55, 165, 99]);
        expect(1965, top + 7, [0; 3]);
        expect(1911, top - 1, [0; 3]);
        expect(1911, top, [55, 165, 99]);
        expect(1911, top + 39, [55, 165, 99]);
        expect(1911, top + 40, [0; 3]);
        expect(1460, top + 52, [50, 52, 56]);
        expect(1460, top + 53, [0; 3]);
    }
}
