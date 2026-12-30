//! An actual SSH connection through Rune's production App and AppHandle.
//! The window is an offscreen runtime. The separate Python peer only binds
//! loopback and accepts a generated one-use token, never an OS account.
use super::*;
use rune::render::{Gpu, Offscreen, Renderer, OFFSCREEN_FORMAT};
use rune::{Env, Runtime};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::time::Instant;

const ID: &str = "rune-ssh-fixture";
const SECOND: &str = "rune-ssh-second";
const PROMPT: &str = "demo@rune-lab:~$ ";

struct Peer(Child);
impl Drop for Peer {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start_peer(directory: &std::path::Path) -> (Peer, Session) {
    for name in ["ALL_PROXY", "all_proxy"] {
        assert!(
            std::env::var_os(name).is_none_or(|v| v.is_empty()),
            "unset proxy variables on the test process before the loopback test"
        );
    }
    let mut command =
        Command::new(std::env::var_os("XT_TEST_PYTHON").unwrap_or_else(|| "python".into()));
    command
        .args(["-B", "-u"])
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/rune_ssh_fixture.py"
        ))
        .current_dir(directory)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut peer = Peer(command.spawn().expect("Python with Paramiko is required"));
    let secret = uuid::Uuid::new_v4().to_string();
    writeln!(peer.0.stdin.take().unwrap(), "{secret}").unwrap();
    let mut line = String::new();
    BufReader::new(peer.0.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let (port, kind, key): (u16, String, String) =
        serde_json::from_str(&line).expect("fixture endpoint");
    assert_eq!(kind, "ssh-rsa");
    std::fs::write(
        directory.join("known_hosts"),
        format!("127.0.0.1:{port} {kind} {key}\n"),
    )
    .unwrap();
    let mut s = Session::new_empty();
    s.id = ID.into();
    s.name = "SSH · Loopback".into();
    s.host = "127.0.0.1".into();
    s.user = "demo".into();
    s.port = port;
    s.password = Secret::new(secret);
    s.disable_shell_integration = true;
    (peer, s)
}

fn until(rt: &mut Runtime<State>, step: &str, predicate: impl Fn(&State) -> bool) {
    until_runtime(rt, step, |rt| predicate(&rt.state));
}

fn until_runtime(rt: &mut Runtime<State>, step: &str, predicate: impl Fn(&Runtime<State>) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(12);
    while Instant::now() < deadline {
        rt.frame(1. / 60.);
        if predicate(rt) {
            rt.frame(1. / 60.);
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let screen = rt
        .state
        .terminal_screens
        .get(ID)
        .map(|s| (s.cursor_col, s.cursor_row));
    let tail = rt
        .state
        .visible_terminal_text(ID)
        .trim_end()
        .chars()
        .rev()
        .take(180)
        .collect::<String>()
        .chars()
        .rev()
        .collect::<String>();
    panic!(
        "timeout {step}: status={:?}, focused={}, cursor={screen:?}, prompts={}, tail={tail:?}",
        rt.state.status,
        rt.state.layout.terminal_focus,
        rt.state.prompts.len()
    );
}

fn click(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1. / 60.);
    rt.frame(1. / 60.);
}

fn type_keys(rt: &mut Runtime<State>, value: &str) {
    for c in value.chars() {
        rt.key(KeyEvent::from(Key::Text(c.to_string())));
    }
}

fn enter(rt: &mut Runtime<State>) {
    rt.key(KeyEvent::from(Key::Enter));
}

fn chord(rt: &mut Runtime<State>, ch: char, shift: bool) {
    let mut key = KeyEvent::from(Key::Command(ch));
    key.mods.ctrl = true;
    key.mods.cmd = true;
    key.mods.shift = shift;
    rt.key(key);
    for _ in 0..3 {
        rt.frame(1. / 60.);
    }
}

fn paste_request(rt: &mut Runtime<State>, shift: bool) -> u64 {
    chord(rt, 'v', shift);
    let requests = rt.take_clipboard_read_requests();
    assert_eq!(requests.len(), 1, "expected one synthetic clipboard read");
    requests[0].id
}

fn reply(rt: &mut Runtime<State>, request: u64, value: &str) {
    assert!(rt.complete_clipboard_read(request, rune::ClipboardContent::new(value)));
    rt.frame(1. / 60.);
    rt.settle_all();
    rt.frame(1. / 60.);
}

fn check_clipboard_order(rt: &mut Runtime<State>) {
    let first = paste_request(rt, false);
    type_keys(rt, "w");
    let second = paste_request(rt, true);
    reply(rt, second, "d");
    assert!(line_is(&rt.state, ""));
    reply(rt, first, "p");
    until(rt, "paste order", |s| line_is(s, "pwd"));
    enter(rt);
    until(rt, "pasted pwd output", |s| line_is(s, ""));

    let cancel = paste_request(rt, false);
    enter(rt);
    reply(rt, cancel, "not-sent\ncancelled");
    assert!(rt.find("paste-preview").is_some());
    click(rt, "prompt-dismiss");
    assert!(rt.state.layout.terminal_focus, "dismiss must refocus PTY");
    assert!(rt.state.prompts.is_empty());
    type_keys(rt, "paste-mode");
    enter(rt);
    until(rt, "bracketed paste enabled", |s| {
        s.terminal_screens[ID].bracketed_paste
    });
    let confirm = paste_request(rt, true);
    reply(rt, confirm, "line1\r\nline2");
    assert!(rt.find("paste-preview").is_some());
    click(rt, "prompt-accept");
    until(rt, "bracketed paste receipt", |s| {
        s.visible_terminal_text(ID).contains("bracketed-ok") && line_is(s, "")
    });
    assert!(!rt.state.visible_terminal_text(ID).contains("not-sent"));
    assert!(rt.state.layout.terminal_focus, "paste must refocus PTY");
    eprintln!("Ordered synthetic clipboard, review cancellation and bracketed paste: OK");
}

fn line_is(s: &State, suffix: &str) -> bool {
    let Some(id) = s.selected.as_ref() else {
        return false;
    };
    let Some(screen) = s.terminal_screens.get(id) else {
        return false;
    };
    if screen.cursor_row < 0 {
        return false;
    }
    let Some(buf) = s.term_buffers.get(id) else {
        return false;
    };
    buf.lock()
        .unwrap()
        .displayed_text
        .get(screen.cursor_row as usize)
        .is_some_and(|line| line == format!("{PROMPT}{suffix}").trim_end())
}

fn element(rt: &Runtime<State>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing element {key}"))
        .rect
}

fn screenshot(
    rt: &mut Runtime<State>,
    gpu: &Gpu,
    renderer: &mut Renderer,
    dir: &std::path::Path,
    name: &str,
    expected_column: usize,
) {
    let scale = rt.env().scale;
    let (vw, vh) = rt.viewport();
    let (w, h) = ((vw * scale).round() as u32, (vh * scale).round() as u32);
    let [x, y, _, _] = element(rt, "terminal-surface");
    let [cx, cy, cw, ch] = element(rt, "terminal-caret");
    let screen = &rt.state.terminal_screens[rt.state.selected.as_ref().unwrap()];
    assert_eq!(screen.cursor_col, expected_column as i32);
    let pitch = rt.state.terminal_metrics(scale);
    let px = ((x + expected_column as f32 * pitch.width) * scale).round() as i32;
    let py = ((y + screen.cursor_row as f32 * pitch.height) * scale).round() as i32;
    assert!((cx * scale - px as f32).abs() < 1. && (cy * scale - py as f32).abs() < 1.);
    assert!((cw - pitch.width).abs() < 0.02 && (ch - pitch.height).abs() < 0.02);
    let target = Offscreen::new(&gpu.device, w, h);
    renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, rt);
    let rgba = target.read(&gpu.device);
    image::save_buffer(
        dir.join(format!("{name}.png")),
        &rgba,
        w,
        h,
        image::ColorType::Rgba8,
    )
    .unwrap();
    let [ix, iy, iw, ih] = rt
        .ime_area()
        .expect("IME follows the focused terminal caret");
    assert!(
        (ix - cx).abs() < 1. && (iy - cy).abs() < 1. && iw <= cw + 1. && ih <= ch + 1.,
        "IME anchor [{ix},{iy},{iw},{ih}] vs caret [{cx},{cy},{cw},{ch}]"
    );
    // A caret rectangle alone cannot prove the output is present. Check the
    // actual pixels in the prompt as well as the last echoed input cell.
    for column in [
        0usize,
        3,
        PROMPT.len() - 2,
        expected_column
            - if expected_column == PROMPT.len() {
                2
            } else {
                1
            },
    ] {
        let x0 = ((x + column as f32 * pitch.width) * scale).round() as u32;
        let x1 = ((x + (column + 1) as f32 * pitch.width) * scale).round() as u32;
        let y0 = py as u32;
        let y1 = (py as f32 + ch * scale).round() as u32;
        assert!(
            (y0..y1).any(|row| (x0..x1).any(|col| {
                let p = ((row * w + col) * 4) as usize;
                rgba[p..p + 3].iter().copied().max().unwrap() > 110
            })),
            "{name}: output missing at column {column}"
        );
    }
    let mut edges = vec![];
    for y in (py - 3).max(0)..(py + (ch * scale) as i32 + 4).min(h as i32) {
        for x in (px - 16).max(0)..(px + (cw * scale) as i32 + 16).min(w as i32) {
            let i = ((y as u32 * w + x as u32) * 4) as usize;
            let [r, g, b] = [rgba[i], rgba[i + 1], rgba[i + 2]];
            if r.abs_diff(232) < 5 && g.abs_diff(75) < 5 && b.abs_diff(82) < 5 {
                edges.push((x, y));
            }
        }
    }
    let left = edges.iter().map(|p| p.0).min().expect("visible GPU caret");
    let top = edges.iter().map(|p| p.1).min().unwrap();
    eprintln!("SSH frame {name} {w}x{h} scale={scale}, VT col={expected_column}, expected=({px},{py}), painted=({left},{top})");
    assert!((left - px).abs() <= 1 && (top - py).abs() <= 1);
}

#[test]
#[ignore = "process-isolated, requires Python Paramiko and a headless GPU"]
fn real_ssh_pty_cursor_and_resize() {
    let directory = tempfile::tempdir().expect("private test directory");
    let mut args = vec![
        "xenterm".to_owned(),
        "--data-dir".to_owned(),
        directory.path().to_string_lossy().into_owned(),
    ];
    crate::config::configure_profile(&mut args).unwrap();
    assert!(crate::config::has_explicit_data_dir());
    let (_peer, s) = start_peer(directory.path());
    let mut store = ConfigStore::load().unwrap();
    assert!(store.sessions().is_empty());
    let downloads = directory.path().join("downloads");
    std::fs::create_dir(&downloads).unwrap();
    store.cache.download_dir = downloads.to_string_lossy().into_owned();
    store.save().unwrap();
    let mut second = s.clone();
    second.id = SECOND.into();
    second.name = "SSH · Second PTY".into();
    store.upsert_and_save(s).unwrap();
    store.upsert_and_save(second).unwrap();
    drop(store);
    let out = std::path::PathBuf::from(
        std::env::var_os("XT_VISUAL_DIR").unwrap_or_else(|| "target/visual".into()),
    );
    std::fs::create_dir_all(&out).unwrap();
    let gpu = Gpu::test_headless().expect("GPU");
    // Glyph atlas uploads are incremental. The renderer, like the window,
    // must survive subsequent frames, including changes in display scale.
    let mut renderer = Renderer::new(&gpu.device, OFFSCREEN_FORMAT);
    let app = build_app(ConfigStore::load().unwrap()).unwrap();
    let mut rt = app.headless_runtime((1608., 928.), Env::new(true, 1.25));
    for _ in 0..4 {
        rt.frame(1. / 60.);
        rt.settle_all();
    }
    click(&mut rt, &format!("connect-{ID}"));
    until(&mut rt, "shell prompt", |s| line_is(s, ""));
    assert!(rt.state.session_aux[ID].connected);
    assert_eq!(rt.state.store.borrow().session_recent(), [ID]);
    assert!(
        rt.state.layout.terminal_focus,
        "connect action should focus the PTY without another click"
    );
    screenshot(
        &mut rt,
        &gpu,
        &mut renderer,
        &out,
        "ssh-e2e-prompt",
        PROMPT.len(),
    );
    click(&mut rt, "terminal-surface");
    assert!(rt.state.layout.terminal_focus);

    type_keys(&mut rt, "ls");
    enter(&mut rt);
    until(&mut rt, "ANSI directory output", |s| {
        s.visible_terminal_text(ID).contains("fixture.txt") && line_is(s, "")
    });
    type_keys(&mut rt, "pwd");
    until(&mut rt, "echo pwd", |s| line_is(s, "pwd"));
    screenshot(
        &mut rt,
        &gpu,
        &mut renderer,
        &out,
        "ssh-e2e-ls",
        PROMPT.len() + 3,
    );
    assert!(rt.state.terminal_screens[ID]
        .spans
        .iter()
        .any(|r| r.bold && r.text == "pwd"));
    let original = rt.state.terminal_sizes[ID];
    for _ in 0..3 {
        chord(&mut rt, '=', false);
    }
    assert!(rt.state.terminal_sizes[ID].0 < original.0);
    screenshot(
        &mut rt,
        &gpu,
        &mut renderer,
        &out,
        "ssh-e2e-zoom",
        PROMPT.len() + 3,
    );
    chord(&mut rt, '0', false);
    assert_eq!(rt.state.terminal_sizes[ID], original);
    assert!(line_is(&rt.state, "pwd"));
    rt.key(KeyEvent::from(Key::Left));
    until(&mut rt, "cursor left", |s| {
        s.terminal_screens[ID].cursor_col as usize == PROMPT.len() + 2
    });
    rt.key(KeyEvent::from(Key::Right));
    until(&mut rt, "cursor right", |s| {
        s.terminal_screens[ID].cursor_col as usize == PROMPT.len() + 3
    });
    enter(&mut rt);
    until(&mut rt, "pwd output", |s| {
        s.visible_terminal_text(ID).contains("/home/demo") && line_is(s, "")
    });
    check_clipboard_order(&mut rt);
    let before = element(&rt, "terminal-surface");
    rt.ime(Ime::Preedit("zhong".into(), None, vec![]));
    rt.frame(1. / 60.);
    assert!(rt.find("ime-preview").is_some());
    assert_eq!(before, element(&rt, "terminal-surface"));
    rt.ime(Ime::Commit("中文".into()));
    until(&mut rt, "CJK echo", |s| line_is(s, "中文"));
    screenshot(
        &mut rt,
        &gpu,
        &mut renderer,
        &out,
        "ssh-e2e-utf8",
        PROMPT.len() + 4,
    );
    rt.key(KeyEvent::from(Key::Backspace));
    until(&mut rt, "CJK erase", |s| line_is(s, "中"));
    rt.key(KeyEvent::from(Key::Backspace));
    until(&mut rt, "empty input", |s| line_is(s, ""));
    type_keys(&mut rt, "alt");
    enter(&mut rt);
    until(&mut rt, "alternate screen", |s| {
        s.terminal_screens[ID].is_alt && s.terminal_screens[ID].cursor_row < 0
    });
    assert!(rt.find("terminal-caret").is_none());
    rt.key(KeyEvent::from(Key::Left));
    until(&mut rt, "application cursor mode", |s| {
        s.visible_terminal_text(ID).contains("app-arrow-ok") && line_is(s, "")
    });
    until(&mut rt, "SFTP directory", |s| {
        s.sftp_views[ID]
            .entries
            .iter()
            .any(|e| e.name == "fixture.txt")
    });

    for (i, (size, scale)) in [
        ((1420., 820.), 1.),
        ((1573., 866.), 1.25),
        ((1280., 742.), 1.5),
    ]
    .into_iter()
    .enumerate()
    {
        rt.set_viewport(size, scale);
        for _ in 0..4 {
            rt.frame(1. / 60.);
        }
        let [_, _, width, height] = element(&rt, "terminal-surface");
        let metrics = rt.state.terminal_metrics(scale);
        let (cols, rows) = metrics.viewport(width, height);
        assert_eq!(rt.state.terminal_sizes[ID], (cols, rows));
        let expected = format!("PTY {cols}x{rows}");
        type_keys(&mut rt, "size");
        enter(&mut rt);
        until(&mut rt, "PTY resize acknowledged", |s| {
            s.visible_terminal_text(ID).contains(&expected) && line_is(s, "")
        });
        let value = "x".repeat((cols as usize).saturating_sub(PROMPT.len() + 2));
        type_keys(&mut rt, &value);
        until(&mut rt, "long input", |s| line_is(s, &value));
        screenshot(
            &mut rt,
            &gpu,
            &mut renderer,
            &out,
            &format!("ssh-e2e-right-{i}"),
            PROMPT.len() + value.len(),
        );
        enter(&mut rt);
        until(&mut rt, "new prompt", |s| line_is(s, ""));
    }
    check_sftp_round_trip(&mut rt);
    check_two_terminals(&mut rt, &gpu, &mut renderer, &out);
    check_sftp_files(&mut rt, directory.path(), &downloads);
    let target = Offscreen::new(&gpu.device, 1920, 1113);
    rt.settle_all();
    rt.frame(1. / 60.);
    renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, &mut rt);
    image::save_buffer(
        out.join("sftp-e2e-queue.png"),
        &target.read(&gpu.device),
        1920,
        1113,
        image::ColorType::Rgba8,
    )
    .unwrap();
    click(&mut rt, "terminal-surface");
    assert!(rt.state.layout.terminal_focus);
    type_keys(&mut rt, "exit");
    enter(&mut rt);
    until(&mut rt, "disconnect", |s| {
        s.layout.disconnected.contains_key(ID)
    });
    assert!(rt.find("disconnected").is_some());
    assert!(!rt.state.handles.contains_key(ID));
    assert!(!rt.state.sftp_handles.contains_key(ID));
    assert!(rt.state.open_tabs.iter().any(|id| id == ID));
    click(&mut rt, "reconnect-terminal");
    until(&mut rt, "fresh prompt on reconnect", |s| {
        s.session_aux.get(ID).is_some_and(|a| a.connected) && line_is(s, "")
    });
    assert!(rt.state.layout.terminal_focus);
    type_keys(&mut rt, "pwd");
    until(&mut rt, "input after reconnect", |s| line_is(s, "pwd"));
    screenshot(
        &mut rt,
        &gpu,
        &mut renderer,
        &out,
        "ssh-e2e-reconnected",
        PROMPT.len() + 3,
    );
    check_split_terminals(&mut rt, &gpu, &mut renderer, &out);
    click(&mut rt, "close-current-terminal");
    until(&mut rt, "return to manager", |s| {
        s.workspace == Workspace::Manager && s.open_tabs.is_empty()
    });
    eprintln!("SSH reconnect and close: OK");
    #[cfg(windows)]
    check_local_console(&mut rt);
}

fn check_split_terminals(
    rt: &mut Runtime<State>,
    gpu: &Gpu,
    renderer: &mut Renderer,
    out: &std::path::Path,
) {
    rt.set_viewport((1600., 910.), 1.25);
    for _ in 0..4 {
        rt.frame(1. / 60.);
        rt.settle_all();
    }
    let before = rt.state.terminal_sizes[ID];
    let generation = rt.state.session_aux[ID].generation;
    click(rt, "split-right");
    let right = rt.state.selected.clone().expect("right pane selected");
    assert_ne!(right, ID);
    until(rt, "new independent SSH pane", |s| {
        s.handles.contains_key(&right) && s.terminal_sizes[ID].0 < before.0 && line_is(s, "")
    });
    assert!(rt.state.layout.terminal_focus, "focus new split");
    assert_eq!(rt.state.selected_session().unwrap().id, ID);
    assert_eq!(rt.state.store.borrow().sessions().len(), 2);
    assert!(rt
        .state
        .store
        .borrow()
        .session_recent()
        .iter()
        .all(|id| !id.starts_with("pane-")));
    assert_ne!(rt.state.session_aux[&right].generation, generation);
    type_keys(rt, "right-only");
    until(rt, "right input", |s| line_is(s, "right-only"));
    assert!(!rt.state.visible_terminal_text(ID).contains("right-only"));
    screenshot(
        rt,
        gpu,
        renderer,
        out,
        "ssh-e2e-split-right",
        PROMPT.len() + 10,
    );
    let prior = rt.state.terminal_sizes[ID].0;
    let (x, y) = rt.find("split-divider-1").expect("resizable split divider");
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_move(x + 80., y);
    rt.frame(1. / 60.);
    rt.pointer_up(x + 80., y);
    until(rt, "divider resizes both PTYs", |s| {
        s.terminal_sizes[ID].0 > prior && s.terminal_sizes[&right].0 < prior
    });
    assert!(rt.state.layout.terminal_focus, "dragging the divider lost PTY focus");
    type_keys(rt, "y");
    until(rt, "type immediately after a divider drag", |s| line_is(s, "right-onlyy"));
    rt.key(KeyEvent::from(Key::Backspace));
    until(rt, "restore the right draft", |s| line_is(s, "right-only"));
    click(rt, &format!("inactive-{ID}"));
    assert_eq!(rt.state.selected.as_deref(), Some(ID));
    assert!(line_is(&rt.state, "pwd"));
    assert!(rt.state.layout.terminal_focus);
    enter(rt);
    until(rt, "left independent execution", |s| line_is(s, ""));
    type_keys(rt, "size");
    enter(rt);
    let (cols, rows) = rt.state.terminal_sizes[ID];
    let size = format!("PTY {cols}x{rows}");
    until(rt, "server resized left pane", |s| {
        s.visible_terminal_text(ID).contains(&size) && line_is(s, "")
    });
    click(rt, &format!("t-{right}"));
    assert!(line_is(&rt.state, "right-only"));
    chord(rt, '3', false);
    let bottom = rt.state.selected.clone().unwrap();
    assert_ne!(bottom, right);
    until(rt, "down pane and SFTP", |s| {
        line_is(s, "")
            && s.sftp_handles.contains_key(&right)
            && s.sftp_handles.contains_key(&bottom)
            && s.terminal_sizes[&right].1 < s.terminal_sizes[ID].1
    });
    type_keys(rt, "third");
    until(rt, "third independent PTY", |s| line_is(s, "third"));
    assert_eq!(rt.state.open_tabs.len(), 3);
    assert_eq!(
        rt.elements()
            .iter()
            .filter(|e| !e.exiting && e.key.as_deref() == Some("terminal-caret"))
            .count(),
        1
    );
    screenshot(
        rt,
        gpu,
        renderer,
        out,
        "ssh-e2e-split-down",
        PROMPT.len() + 5,
    );
    pane_action(rt, "save-pane-layout");
    let saved = ConfigStore::load()
        .unwrap()
        .cache
        .connection_center
        .unwrap()
        .terminal_layouts
        .remove(ID)
        .unwrap();
    assert_eq!(saved.splits.len(), 2);
    assert!(saved.splits[0].first_per_mille > 500);
    assert!(saved.splits[1].below);
    assert_eq!(saved.focus, 2);
    click(rt, &format!("close-pane-{ID}"));
    assert_eq!(rt.state.selected.as_deref(), Some(bottom.as_str()));
    assert!(rt.state.profile_is_open(ID));
    assert!(!rt.state.handles.contains_key(ID));
    assert_eq!(rt.state.selected_session().unwrap().id, ID);
    click(rt, "close-current-terminal");
    assert_eq!(rt.state.selected.as_deref(), Some(right.as_str()));
    assert!(rt.state.panes.layout(&right).is_none());
    assert_eq!(rt.state.open_tabs, [right.clone()]);
    assert!(line_is(&rt.state, "right-only"));
    click(rt, "show-manager");
    click(rt, &format!("connect-{ID}"));
    assert_eq!(rt.state.open_tabs, [right.clone()]);
    assert!(rt.state.layout.terminal_focus);
    assert!(line_is(&rt.state, "right-only"));
    enter(rt);
    until(rt, "survivor ready", |s| line_is(s, ""));
    type_keys(rt, "exit");
    enter(rt);
    until(rt, "split disconnect", |s| {
        s.layout.disconnected.contains_key(&right)
    });
    click(rt, "reconnect-terminal");
    until(rt, "orphan split reconnect", |s| {
        s.handles.contains_key(&right) && line_is(s, "")
    });
    assert_eq!(rt.state.selected_session().unwrap().id, ID);
    assert!(rt.state.layout.terminal_focus);
    assert_eq!(
        rt.state.open_tabs.len(),
        1,
        "reconnect must not launch additional PTYs"
    );
    pane_action(rt, "restore-pane-layout");
    until(rt, "restored split PTYs", |s| {
        s.open_tabs.len() == 3
            && s.open_tabs.iter().all(|tab| {
                s.session_aux[tab].connected
                    && s.sftp_handles.contains_key(tab)
                    && s.visible_terminal_text(tab).contains(PROMPT.trim_end())
            })
    });
    assert_eq!(
        rt.state.panes.number(rt.state.selected.as_deref().unwrap()),
        Some(3)
    );
    let restored = rt.state.open_tabs.clone();
    assert_eq!(restored[0], right);
    assert!(rt.state.terminal_sizes[&restored[0]].0 > rt.state.terminal_sizes[&restored[1]].0);
    assert!(rt.state.terminal_sizes[&restored[0]].1 > rt.state.terminal_sizes[&restored[1]].1);
    for id in &restored[1..] {
        click(rt, &format!("close-pane-{id}"));
    }
    assert_eq!(rt.state.selected.as_deref(), Some(right.as_str()));
    pane_action(rt, "forget-pane-layout");
    assert!(!ConfigStore::load()
        .unwrap()
        .cache
        .connection_center
        .unwrap()
        .terminal_layouts
        .contains_key(ID));
    eprintln!("Explicit pane layout save, restore, independent PTYs and forget: OK");
    eprintln!("Split SSH PTYs: input isolation, resize, close owner, refocus and reconnect: OK");
}

fn pane_action(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find("terminal-surface").expect("active pane");
    rt.pointer_move(x, y);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    for _ in 0..4 {
        rt.frame(1. / 60.);
        rt.settle_all();
    }
    click(rt, key);
}

fn check_two_terminals(
    rt: &mut Runtime<State>,
    gpu: &Gpu,
    renderer: &mut Renderer,
    out: &std::path::Path,
) {
    let generation = rt.state.session_aux[ID].generation;
    click(rt, "command-toggle");
    click(rt, "command-input");
    type_keys(rt, "alpha draft");
    click(rt, "find-toggle");
    click(rt, "terminal-find");
    type_keys(rt, "fixture");
    click(rt, "show-manager");
    click(rt, &format!("connect-{SECOND}"));
    until(rt, "second terminal and SFTP session", |s| {
        s.selected.as_deref() == Some(SECOND)
            && line_is(s, "")
            && s.sftp_views
                .get(SECOND)
                .is_some_and(|v| v.entries.iter().any(|e| e.name == "fixture.txt"))
    });
    assert_eq!(rt.state.handles.len(), 2);
    assert_eq!(rt.state.store.borrow().session_recent(), [SECOND, ID]);
    assert!(rt.find("command-input").is_none() && rt.find("terminal-find").is_none());
    assert!(rt.state.sftp_views[ID].entries.is_empty());
    type_keys(rt, "second-only");
    until(rt, "independent echo", |s| line_is(s, "second-only"));
    screenshot(rt, gpu, renderer, out, "ssh-e2e-second", PROMPT.len() + 11);
    assert!(!rt.state.visible_terminal_text(ID).contains("second-only"));

    let stale = paste_request(rt, false);
    click(rt, &format!("t-{ID}"));
    reply(rt, stale, "must-not-cross-tabs");
    assert_eq!(rt.state.selected.as_deref(), Some(ID));
    assert_eq!(rt.state.store.borrow().session_recent(), [SECOND, ID]);
    assert!(rt.state.store.borrow().frequent_sessions().is_empty());
    assert_eq!(
        rt.state.active_aux().unwrap().command_edit.text,
        "alpha draft"
    );
    assert_eq!(
        rt.state
            .active_aux()
            .unwrap()
            .find_edit
            .as_ref()
            .unwrap()
            .text,
        "fixture"
    );
    assert!(rt.find("command-input").is_some() && rt.find("terminal-find").is_some());
    click(rt, "find-toggle");
    click(rt, "command-toggle");
    assert!(line_is(&rt.state, ""));
    click(rt, &format!("t-{SECOND}"));
    assert!(line_is(&rt.state, "second-only"));
    assert!(rt.state.term_buffers.keys().all(|id| !rt
        .state
        .visible_terminal_text(id)
        .contains("must-not-cross-tabs")));
    click(rt, "close-current-terminal");
    assert_eq!(rt.state.selected.as_deref(), Some(ID));
    assert_eq!(rt.state.session_aux[ID].generation, generation);
    assert!(rt.state.handles.contains_key(ID) && !rt.state.handles.contains_key(SECOND));
    assert!(
        !rt.state.sftp_views.contains_key(SECOND) && rt.state.sftp_views[ID].entries.is_empty()
    );
    assert!(
        rt.state.layout.terminal_focus,
        "closing the foreground tab must refocus the surviving PTY"
    );
    eprintln!("Two SSH PTYs: input, draft, search, caret, SFTP and foreground close: OK");
}

fn check_sftp_files(rt: &mut Runtime<State>, root: &std::path::Path, downloads: &std::path::Path) {
    use crate::sftp::browser_state::TransferState;
    use std::fs;
    const NAME: &str = "验证数据.bin";
    let original: Vec<u8> = (0..=u8::MAX).cycle().take(256 * 1025).collect();
    let local = root.join(NAME);
    let kept = downloads.join(NAME);
    fs::write(&local, &original).unwrap();
    fs::write(&kept, b"existing local file").unwrap();
    assert_eq!(
        std::path::Path::new(rt.state.store.borrow().download_dir()),
        downloads
    );

    let drop = |rt: &mut Runtime<State>| {
        let (x, y) = rt.find("sftp-panel").unwrap();
        rt.drop_files(vec![local.clone()], Some((x, y)));
        rt.frame(1. / 60.);
    };
    // The peer rejects only the first exclusive create. The retry button
    // must dispatch the original request under a new attempt identifier.
    drop(rt);
    until_runtime(rt, "retryable SFTP upload", |r| {
        r.find("sftp-retry-transfer-1").is_some()
    });
    click(rt, "sftp-retry-transfer-1");
    until(rt, "exclusive upload and destination listing", |s| {
        let v = &s.sftp_views[ID];
        v.transfers
            .get("transfer-1")
            .is_some_and(|j| j.state == 1 && j.transferred == original.len() as u64)
            && matches!(v.entries.as_slice(), [e] if e.name == NAME && e.size == original.len() as u64)
    });
    let queue = rt.state.sftp_views[ID].browser.transfer_queue();
    assert_eq!(queue.jobs().len(), 1);
    assert_eq!(queue.jobs()[0].attempts, 2);
    assert_eq!(queue.jobs()[0].state, TransferState::Succeeded);
    fs::write(&local, b"must not overwrite").unwrap();
    drop(rt);
    until(rt, "refuse duplicate upload", |s| {
        s.sftp_views[ID]
            .transfers
            .get("transfer-2")
            .is_some_and(|j| j.state == 2)
    });
    sftp_menu_action(rt, &format!("/{NAME}"), t("下载", "Download"));
    until(rt, "download under a fresh local name", |s| {
        s.sftp_views[ID]
            .transfers
            .get("transfer-3")
            .is_some_and(|j| !j.is_upload && j.state == 1)
    });
    assert_eq!(
        rt.state.sftp_views[ID].transfers["transfer-3"].name,
        "验证数据 (1).bin"
    );
    sftp_menu_action(rt, &format!("/{NAME}"), t("下载", "Download"));
    until_runtime(rt, "cancellable transfer", |r| {
        r.find("sftp-cancel-transfer-4").is_some()
    });
    click(rt, "sftp-cancel-transfer-4");
    until(rt, "worker acknowledged cancellation", |s| {
        s.sftp_views[ID]
            .browser
            .transfer_queue()
            .job("transfer-4")
            .is_some_and(|job| job.state == TransferState::Cancelled)
    });
    let copies: Vec<_> = fs::read_dir(downloads)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|file| file != &kept)
        .collect();
    assert_eq!(copies.len(), 1);
    assert_eq!(fs::read(&kept).unwrap(), b"existing local file");
    assert!(
        fs::read(&copies[0]).unwrap() == original,
        "downloaded bytes changed"
    );
    assert_eq!(
        rt.state.sftp_views[ID]
            .browser
            .transfer_queue()
            .pending()
            .count(),
        0
    );
    eprintln!(
        "SFTP drop, retry, no overwrite, keep both, cancel, partial cleanup and compare {} bytes: OK",
        original.len()
    );
}

fn sftp_menu_action(rt: &mut Runtime<State>, path: &str, label: &str) {
    let menu = format!("sftp-actions-{ID}:{path}");
    click(rt, &format!("{menu}-trigger"));
    rt.settle_all();
    rt.frame(1. / 60.);
    let [x, y, w, h] = rt
        .elements()
        .into_iter()
        .find(|e| {
            e.path.contains("sftp-actions-")
                && (e.text.as_deref() == Some(label) || e.label.as_deref() == Some(label))
        })
        .unwrap_or_else(|| panic!("missing {label} in {menu}"))
        .rect;
    rt.pointer_move(x + w / 2., y + h / 2.);
    rt.pointer_down(x + w / 2., y + h / 2.);
    rt.pointer_up(x + w / 2., y + h / 2.);
    rt.frame(1. / 60.);
    rt.settle_all();
    rt.frame(1. / 60.);
    if label != t("下载", "Download") {
        assert!(rt.find("file-action-submit").is_some());
    }
}

fn append_remote_text(rt: &mut Runtime<State>, path: &str, original: &str, suffix: &str) {
    click(rt, &format!("sftp-entry-{ID}:{path}"));
    until_runtime(rt, "SFTP read-only preview", |rt| {
        rt.find("file-edit-text").is_some()
    });
    rt.settle_all();
    rt.frame(1. / 60.);
    click(rt, "file-action-submit"); // Preview -> Edit
    click(rt, "file-edit-text");
    // Preserve the whole read buffer, including the newline. Only type the
    // suffix. The peer checks every byte, independently of the displayed size.
    for _ in original.chars() {
        rt.key(KeyEvent::from(Key::Right));
    }
    type_keys(rt, suffix);
    rt.frame(1. / 60.);
    click(rt, "file-action-submit");
    until(rt, "SFTP save and refreshed byte count", |s| {
        matches!(s.sftp_views[ID].entries.as_slice(), [e]
            if e.full_path == path && e.size == (original.len() + suffix.len()) as u64)
    });
    rt.settle_all();
    rt.frame(1. / 60.);
    assert!(rt.find("file-edit-text").is_none());
}

fn check_sftp_round_trip(rt: &mut Runtime<State>) {
    const SOURCE: &str = "/fixture.txt";
    const DEST: &str = "/renamed.txt";
    append_remote_text(rt, SOURCE, "fixture\n", "saved");

    sftp_menu_action(rt, SOURCE, t("重命名", "Rename"));
    click(rt, "remote-file-value");
    rt.key(KeyEvent::from(Key::End));
    for _ in "fixture.txt".chars() {
        rt.key(KeyEvent::from(Key::Backspace));
    }
    type_keys(rt, "renamed.txt");
    rt.frame(1. / 60.);
    click(rt, "file-action-submit");
    until(
        rt,
        "SFTP rename and refresh",
        |s| matches!(s.sftp_views[ID].entries.as_slice(), [e] if e.full_path == DEST),
    );

    rt.settle_all();
    rt.frame(1. / 60.);
    // A fresh read at the new path must include the first save.
    append_remote_text(rt, DEST, "fixture\nsaved", "!");
    sftp_menu_action(rt, DEST, t("删除", "Delete"));
    assert!(rt
        .elements()
        .iter()
        .any(|e| e.text.as_deref() == Some(DEST)));
    assert_eq!(rt.state.sftp_views[ID].entries[0].full_path, DEST);
    click(rt, "file-action-submit");
    until_runtime(rt, "SFTP confirmed deletion and refresh", |rt| {
        let view = &rt.state.sftp_views[ID];
        view.path == "/"
            && view.entries.is_empty()
            && rt.find("file-action-submit").is_none()
            && rt.state.sftp_handles.contains_key(ID)
    });
    eprintln!("SFTP preview, save, rename, reopen, save and confirmed delete: OK");
}

#[cfg(windows)]
fn check_local_console(rt: &mut Runtime<State>) {
    // Drive the local console menu through the same Rune hit targets. Child
    // runs inside ConPTY without creating or using a desktop window.
    click(rt, "menu-terminals-trigger");
    for _ in 0..12 {
        rt.frame(1. / 60.);
    }
    let item = rt
        .elements()
        .into_iter()
        .find(|e| {
            e.path.contains("menu-terminals")
                && (e.text.as_deref() == Some("CMD") || e.label.as_deref() == Some("CMD"))
        })
        .expect("CMD in Console menu");
    let [x, y, w, h] = item.rect;
    rt.pointer_down(x + w / 2., y + h / 2.);
    rt.pointer_up(x + w / 2., y + h / 2.);
    let id = "system:cmd";
    until(rt, "Windows command prompt", |s| {
        s.selected.as_deref() == Some(id)
            && s.session_aux.get(id).is_some_and(|a| a.connected)
            && s.visible_terminal_text(id).contains('>')
    });
    assert!(rt.state.layout.terminal_focus);
    type_keys(rt, "echo RUNE^_LOCAL^_OK");
    enter(rt);
    until(rt, "ConPTY echo", |s| {
        s.visible_terminal_text(id).contains("RUNE_LOCAL_OK")
    });
    type_keys(rt, "set XT_CHILD_TEST_RUNE=primary");
    enter(rt);
    type_keys(rt, "if defined XT_CHILD_TEST_RUNE echo RUNE^_PRIMARY^_SET");
    enter(rt);
    until(rt, "original shell environment", |s| {
        s.visible_terminal_text(id).contains("RUNE_PRIMARY_SET")
    });
    chord(rt, '2', false);
    let extra = rt.state.selected.clone().unwrap();
    assert_ne!(extra, id);
    until(rt, "second ConPTY", |s| {
        s.session_aux.get(&extra).is_some_and(|a| a.connected)
            && s.visible_terminal_text(&extra).contains('>')
    });
    type_keys(rt, "if not defined XT_CHILD_TEST_RUNE echo RUNE^_SPLIT^_OK");
    enter(rt);
    until(rt, "independent CMD environment", |s| {
        s.visible_terminal_text(&extra).contains("RUNE_SPLIT_OK")
    });
    assert!(!rt.state.visible_terminal_text(id).contains("RUNE_SPLIT_OK"));
    type_keys(rt, "exit");
    enter(rt);
    until(rt, "split ConPTY exit", |s| !s.handles.contains_key(&extra));
    click(rt, "close-current-terminal");
    assert_eq!(rt.state.selected.as_deref(), Some(id));
    assert!(rt.state.layout.terminal_focus);
    eprintln!("Split Windows ConPTY environments and independent exit: OK");
    type_keys(rt, "exit");
    enter(rt);
    until(rt, "ConPTY exit", |s| !s.handles.contains_key(id));
    click(rt, "close-current-terminal");
    assert_eq!(rt.state.workspace, Workspace::Manager);
    eprintln!("Console UI → Windows ConPTY → CMD echo / exit: OK");
}

/// Only tests/rune_linux_ssh_e2e.py provisions this isolated loopback target.
#[test]
#[ignore = "requires the local OpenSSH test container, isolated profile and GPU"]
fn linux_openssh_bash_and_monitor() {
    let profile = std::path::PathBuf::from(
        std::env::var_os("XT_RUNE_LINUX_PROFILE").expect("start the OpenSSH fixture first"),
    );
    assert!(profile.is_absolute());
    assert!(
        profile.ends_with("profile")
            && profile
                .parent()
                .unwrap()
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("rune-linux-")
    );
    assert!(std::env::var_os("ALL_PROXY").is_none());
    let mut args = vec![
        "xenterm".into(),
        "--data-dir".into(),
        profile.to_str().unwrap().into(),
    ];
    crate::config::configure_profile(&mut args).unwrap();
    let store = ConfigStore::load().unwrap();
    assert_eq!(store.sessions().len(), 1);
    let session = store.get(ID).unwrap();
    assert_eq!(
        (session.host.as_str(), session.user.as_str()),
        ("127.0.0.1", "demo")
    );
    assert!(
        session.proxy.is_empty()
            && session.jump_session_id.is_empty()
            && session.jump_session_ids.is_empty()
    );
    assert!(!session.disable_shell_integration);
    let out = std::path::PathBuf::from(std::env::var_os("XT_VISUAL_DIR").expect("visual output"));
    let gpu = Gpu::test_headless().expect("GPU");
    let mut renderer = Renderer::new(&gpu.device, OFFSCREEN_FORMAT);
    let app = build_app(store).unwrap();
    let mut rt = app.headless_runtime((1608., 928.), Env::new(true, 1.25));
    for _ in 0..4 {
        rt.frame(1. / 60.);
        rt.settle_all();
    }
    click(&mut rt, &format!("connect-{ID}"));
    until(&mut rt, "OpenSSH and Bash prompt", |s| {
        line_is(s, "") && s.session_aux[ID].connected
    });
    until(&mut rt, "OpenSSH SFTP directory", |s| {
        s.sftp_views[ID]
            .entries
            .iter()
            .any(|entry| entry.name == "fixture.txt")
    });
    assert!(rt.state.layout.terminal_focus);
    type_keys(&mut rt, "echo $TERM");
    enter(&mut rt);
    until(&mut rt, "Bash received the requested PTY type", |s| {
        line_is(s, "")
            && s.visible_terminal_text(ID)
                .lines()
                .any(|l| l.trim() == "screen-256color")
    });
    type_keys(&mut rt, "ls --color=always");
    enter(&mut rt);
    until(&mut rt, "Bash ls output", |s| {
        s.visible_terminal_text(ID).contains("fixture.txt") && line_is(s, "")
    });
    type_keys(&mut rt, "pwd");
    until(&mut rt, "Bash command line", |s| line_is(s, "pwd"));
    until(&mut rt, "live Linux resource sample", |s| {
        let a = &s.session_aux[ID];
        a.resource_cpu.is_some() && a.resource_memory.is_some_and(|(_, total)| total > 0)
    });
    // The lightweight and full system probes are intentionally staggered.
    // Wait for both; the first CPU sample does not yet include OS or core count.
    until(&mut rt, "Linux distribution and CPU details", |s| {
        let a = &s.session_aux[ID];
        a.system.as_deref().is_some_and(|os| os.contains("Alpine"))
            && a.cores.is_some_and(|n| n > 0)
    });
    rt.settle_all();
    rt.frame(1. / 60.);
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("rune-lab")),
        "the system panel must show the real hostname"
    );
    assert!(rt.state.terminal_screens[ID]
        .spans
        .iter()
        .any(|span| span.bold && span.text == "pwd"));
    screenshot(
        &mut rt,
        &gpu,
        &mut renderer,
        &out,
        "ssh-e2e-linux",
        PROMPT.len() + 3,
    );
    enter(&mut rt);
    until(&mut rt, "Bash pwd result", |s| {
        line_is(s, "") && s.visible_terminal_text(ID).contains("/home/demo")
    });
    rt.ime(Ime::Commit("中文".into()));
    until(&mut rt, "Bash CJK input", |s| line_is(s, "中文"));
    screenshot(
        &mut rt,
        &gpu,
        &mut renderer,
        &out,
        "ssh-e2e-linux-ime",
        PROMPT.len() + 4,
    );
    chord(&mut rt, 'u', false);
    until(&mut rt, "Bash Ctrl+U clears the line", |s| line_is(s, ""));
    type_keys(&mut rt, "cd projects");
    enter(&mut rt);
    until(&mut rt, "SFTP follows cd projects", |s| {
        let view = &s.sftp_views[ID];
        view.path == "/home/demo/projects" && view.entries.iter().any(|e| e.name == "server.txt")
    });
    click(&mut rt, "sftp-follow-cwd");
    assert!(!rt.state.store.borrow().sftp_follow_cd());
    assert!(rt.state.layout.terminal_focus);
    type_keys(&mut rt, "cd ../");
    rt.ime(Ime::Commit("文档".into()));
    enter(&mut rt);
    until(
        &mut rt,
        "CJK working directory reported with following disabled",
        |s| s.sftp_views[ID].shell_directory.as_deref() == Some("/home/demo/文档"),
    );
    assert_eq!(rt.state.sftp_views[ID].path, "/home/demo/projects");
    click(&mut rt, "sftp-follow-cwd");
    until(&mut rt, "SFTP follows the latest Chinese directory", |s| {
        let view = &s.sftp_views[ID];
        view.path == "/home/demo/文档" && view.entries.iter().any(|e| e.name == "目录.txt")
    });
    type_keys(&mut rt, "cd");
    enter(&mut rt);
    until(&mut rt, "Bash and SFTP back at home", |s| {
        line_is(s, "")
            && s.sftp_views[ID].path == "/home/demo"
            && s.sftp_views[ID]
                .entries
                .iter()
                .any(|e| e.name == "fixture.txt")
    });
    eprintln!("SFTP follow cwd, pause, Chinese path, resume and return home: OK");
    // Repeat on the measured native minimum. Both the text and the caret
    // come from this OpenSSH PTY. The foreground app is never touched.
    rt.set_viewport((700., 500.), 1.25);
    for _ in 0..5 {
        rt.frame(1. / 60.);
        rt.settle_all();
    }
    assert!(rt.find("left-dock").is_some());
    assert!(rt.find("right-dock").is_none());
    assert!(element(&rt, "terminal-surface")[2] >= 329.);
    let (cols, rows) = rt.state.terminal_sizes[ID];
    let expected = format!("{rows} {cols}");
    type_keys(&mut rt, "stty size");
    enter(&mut rt);
    until(&mut rt, "minimum Bash window agrees with Rune", |s| {
        line_is(s, "")
            && s.visible_terminal_text(ID)
                .lines()
                .any(|line| line.trim() == expected)
    });
    type_keys(&mut rt, "echo ");
    rt.ime(Ime::Commit("中文".into()));
    until(&mut rt, "minimum window CJK", |s| line_is(s, "echo 中文"));
    screenshot(
        &mut rt,
        &gpu,
        &mut renderer,
        &out,
        "ssh-e2e-linux-minimum",
        PROMPT.len() + 9,
    );
    for (key, left, right) in [
        ("dock-服务器监控", false, true),
        ("dock-connections", true, false),
        ("collapse-tree", false, true),
        ("dock-files", true, false),
    ] {
        click(&mut rt, key);
        for _ in 0..5 {
            rt.frame(1. / 60.);
            rt.settle_all();
        }
        assert_eq!(rt.find("left-dock").is_some(), left, "left after {key}");
        assert_eq!(rt.find("right-dock").is_some(), right, "right after {key}");
        assert!(
            rt.state.layout.terminal_focus,
            "missing PTY focus after {key}"
        );
        assert!(element(&rt, "terminal-surface")[2] >= 329.);
        until(&mut rt, "Bash input survives dock switch", |s| {
            line_is(s, "echo 中文")
        });
    }
    screenshot(
        &mut rt,
        &gpu,
        &mut renderer,
        &out,
        "ssh-e2e-linux-docks",
        PROMPT.len() + 9,
    );
    chord(&mut rt, 'u', false);
    until(&mut rt, "clear prompt after minimum-size test", |s| {
        line_is(s, "")
    });
    eprintln!("Minimum 700x500, Bash stty {rows}x{cols}, CJK, focus and switching docks: OK");
    rt.set_viewport((1360., 740.), 1.5);
    for _ in 0..4 {
        rt.frame(1. / 60.);
    }
    let (cols, rows) = rt.state.terminal_sizes[ID];
    let expected = format!("{rows} {cols}");
    type_keys(&mut rt, "stty size");
    enter(&mut rt);
    until(&mut rt, "Bash stty size matches the actual viewport", |s| {
        line_is(s, "") && s.visible_terminal_text(ID).contains(&expected)
    });
    let long = format!("echo {}", "a".repeat(cols as usize - PROMPT.len() - 8));
    type_keys(&mut rt, &long);
    until(&mut rt, "Bash right-edge echo", |s| line_is(s, &long));
    screenshot(
        &mut rt,
        &gpu,
        &mut renderer,
        &out,
        "ssh-e2e-linux-resize",
        PROMPT.len() + long.len(),
    );
    chord(&mut rt, 'u', false);
    until(&mut rt, "Bash final prompt", |s| line_is(s, ""));
    // 6,000 multibyte lines exceed the old transcript's 256 KiB cutoff.
    // Require the actual VT's final row and rendered caret to survive.
    rt.ime(Ime::Commit(
        "printf '%05d 自动化终端输出与光标回归验证\\n' {1..6000}".into(),
    ));
    enter(&mut rt);
    until(&mut rt, "large Bash UTF-8 stream", |s| {
        line_is(s, "")
            && s.visible_terminal_text(ID)
                .contains("06000 自动化终端输出与光标回归验证")
    });
    type_keys(&mut rt, "pwd");
    until(&mut rt, "input after UTF-8 scrollback", |s| {
        line_is(s, "pwd")
    });
    screenshot(
        &mut rt,
        &gpu,
        &mut renderer,
        &out,
        "ssh-e2e-linux-log",
        PROMPT.len() + 3,
    );
    enter(&mut rt);
    until(&mut rt, "Bash still responsive", |s| {
        line_is(s, "") && s.visible_terminal_text(ID).contains("/home/demo")
    });
    eprintln!("Bash produced 6,000 lines of Chinese output and accepted pwd: OK");
    type_keys(&mut rt, "exit");
    enter(&mut rt);
    until(&mut rt, "OpenSSH shell exit", |s| {
        !s.handles.contains_key(ID)
    });
    click(&mut rt, "close-current-terminal");
    assert_eq!(rt.state.open_tabs.len(), 0);
    eprintln!("OpenSSH public-key login, Bash, SFTP, resource sampling, stty {rows}x{cols}, CJK and exit: OK");
}
