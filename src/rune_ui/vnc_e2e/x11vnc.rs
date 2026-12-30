//! Interactive sign-in and remote input against a real x11vnc process, with an
//! isolated Xvfb display. The test never reads the Windows screen or clipboard.
use super::*;

fn wait_desktop(rt: &mut Runtime<State>, label: &str, done: impl Fn(&Runtime<State>) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        rt.frame(1. / 60.);
        if done(rt) {
            rt.settle_all();
            rt.frame(1. / 60.);
            // A closing dialog may still be in the last painted frame.
            // Require the condition to survive animation settlement.
            if done(rt) {
                break;
            }
        }
        assert!(Instant::now() < deadline, "VNC timed out during {label}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

// The final connection uses the same tab ID after rejecting host trust,
// closing an outstanding prompt, and a failed forward. No saved profile or
// system known_hosts is used.
fn exercise_rejected_routes(rt: &mut Runtime<State>, path: &std::path::Path) {
    let original = rt.state.store.borrow().get(ID).unwrap().clone();
    let known = std::fs::read(path).unwrap();
    std::fs::write(path, []).unwrap();
    for cancel_tab in [true, false] {
        rt.state.start_desktop(original.clone());
        wait_desktop(rt, "SSH trust prompt", |rt| {
            // The reconnect deliberately reuses the tab ID without a frame
            // in between. Never take an exiting overlay for the next prompt.
            rt.state.desktop_handles.contains_key(ID)
                && rt.state.prompts.front().is_some_and(|p| p.belongs_to(ID))
                && rt.find("host-key-overlay").is_some()
                && rt.find("prompt-dismiss").is_some()
        });
        assert!(rt.find("credential-secret").is_none());
        if !cancel_tab {
            let (x, y) = rt.find("prompt-dismiss").expect("current SSH trust action");
            tap(rt, x, y);
            wait_desktop(rt, "declined trust", |rt| {
                !rt.state.desktop_handles.contains_key(ID)
            });
            assert!(rt.state.layout.disconnected.contains_key(ID));
        }
        rt.state.close_tab(ID.into());
        assert!(rt.state.prompts.is_empty());
        assert_eq!(std::fs::read(path).unwrap(), b"");
    }
    std::fs::write(path, known).unwrap();
    let mut denied = original;
    denied.jump_session_ids.truncate(1);
    rt.state.start_desktop(denied);
    wait_desktop(rt, "OpenSSH PermitOpen rejection", |rt| {
        !rt.state.desktop_handles.contains_key(ID)
    });
    assert!(rt.state.layout.disconnected.contains_key(ID));
    assert!(!rt.state.desktops[ID].connected);
    assert!(rt.state.prompts.is_empty());
    close_desktop_tab(rt);
    wait_desktop(rt, "connection table after failed forward", |rt| {
        rt.find(&format!("connect-{ID}")).is_some()
    });
    eprintln!(
        "Pending close, host key refusal and denied forwarding across same-tab reconnect: OK"
    );
}

fn wait_for_panel(
    rt: &mut Runtime<State>,
    gpu: &Gpu,
    renderer: &mut Renderer,
    name: &str,
    expected: [u8; 3],
) -> [f32; 4] {
    let scale = rt.env().scale;
    let (vw, vh) = rt.viewport();
    let (w, h) = ((vw * scale).round() as u32, (vh * scale).round() as u32);
    let target = Offscreen::new(&gpu.device, w, h);
    let deadline = Instant::now() + Duration::from_secs(12);
    let mut observed = [0; 3];
    loop {
        assert!(
            Instant::now() < deadline,
            "{name}: expected {expected:?}, got {observed:?}"
        );
        std::thread::sleep(Duration::from_millis(30));
        rt.frame(1. / 60.);
        rt.settle_all();
        assert!(
            !rt.state.layout.disconnected.contains_key(ID),
            "VNC disconnected before {name}"
        );
        let Some(area) = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("terminal-surface"))
        else {
            continue;
        };
        let [x, y, width, height] = area.rect;
        assert!((width / height - 1.6).abs() < 0.01);
        renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, rt);
        let rgba = target.read(&gpu.device);
        // X11VNC sends a single change in several RFB rectangles. A sample
        // near the middle can already be green while the last band is still
        // brown. Check both sides, across the entire height of the panel.
        let complete = [0.18, 0.82].into_iter().all(|fraction| {
            let sx = ((x + width * fraction) * scale) as usize;
            (295..=407).step_by(8).all(|line| {
                let sy = ((y + height * line as f32 / 600.) * scale) as usize;
                let offset = 4 * (sy * w as usize + sx);
                observed.copy_from_slice(&rgba[offset..offset + 3]);
                observed
                    .iter()
                    .zip(expected)
                    .all(|(&a, b)| a.abs_diff(b) <= 8)
            })
        });
        if complete {
            let dir = std::path::PathBuf::from(std::env::var_os("XT_VISUAL_DIR").unwrap());
            image::save_buffer(
                dir.join(format!("{name}.png")),
                &rgba,
                w,
                h,
                image::ColorType::Rgba8,
            )
            .unwrap();
            eprintln!("VNC frame {name} {w}x{h} scale={scale}, panel={observed:?}");
            return area.rect;
        }
    }
}

#[test]
#[ignore = "requires the local authenticated x11vnc container and a private profile"]
fn authenticated_x11vnc_on_virtual_display() {
    let port = std::env::var("XT_RUNE_VNC_PORT")
        .expect("start the x11vnc fixture first")
        .parse::<u16>()
        .unwrap();
    let mut token = String::new();
    std::io::stdin().read_line(&mut token).unwrap();
    assert!(token.trim().len() == 8 && token.trim().chars().all(|c| c.is_ascii_hexdigit()));
    let directory = tempfile::tempdir().unwrap();
    let mut args = vec![
        "xenterm".to_owned(),
        "--data-dir".to_owned(),
        directory.path().to_string_lossy().into_owned(),
    ];
    crate::config::configure_profile(&mut args).unwrap();
    let mut session = Session::new_empty();
    session.id = ID.into();
    session.name = "x11vnc · Linux".into();
    session.kind = SessionKind::Vnc;
    session.host = "127.0.0.1".into();
    session.port = port;
    let mut store = ConfigStore::load().unwrap();
    let mut tag = "vnc-e2e".to_string();
    let mut size = (1360., 816.);
    if let Ok(value) = std::env::var("XT_RUNE_VNC_JUMPS") {
        let hops: Vec<(u16, String, String)> = serde_json::from_str(&value).unwrap();
        assert!((1..=16).contains(&hops.len()));
        tag = format!("vnc-e2e-ssh-{}", hops.len());
        size = (700., 500.);
        let mut known = String::new();
        let legacy = hops.len() == 1;
        for (index, (port, identity, host_key)) in hops.into_iter().enumerate() {
            let mut hop = Session::new_empty();
            hop.id = format!("jump-{index}");
            hop.name = format!("OpenSSH {}", index + 1);
            hop.kind = SessionKind::Ssh;
            hop.auth = crate::config::AuthMethod::Key;
            hop.private_key_path = identity;
            hop.user = "demo".into();
            hop.host = "127.0.0.1".into();
            hop.port = port;
            known.push_str(&format!("127.0.0.1:{port} {host_key}\n"));
            if legacy {
                session.jump_session_id = hop.id.clone();
            } else {
                session.jump_session_ids.push(hop.id.clone());
            }
            store.upsert_and_save(hop).unwrap();
        }
        std::fs::write(directory.path().join("known_hosts"), known).unwrap();
    }
    store.upsert_and_save(session).unwrap();
    drop(store);
    let gpu = Gpu::test_headless().expect("GPU");
    let mut renderer = Renderer::new(&gpu.device, OFFSCREEN_FORMAT);
    let app = build_app(ConfigStore::load().unwrap()).unwrap();
    let mut rt = app.headless_runtime(size, Env::new(true, 1.25));
    for _ in 0..4 {
        rt.frame(1. / 60.);
        rt.settle_all();
    }
    let (x, y) = rt.find("protocol-VNC").unwrap();
    tap(&mut rt, x, y);
    if tag == "vnc-e2e-ssh-2" {
        exercise_rejected_routes(&mut rt, &directory.path().join("known_hosts"));
    }
    let (x, y) = rt.find(&format!("connect-{ID}")).unwrap();
    tap(&mut rt, x, y);
    let deadline = Instant::now() + Duration::from_secs(22);
    while rt.find("credential-secret").is_none() {
        assert!(
            !rt.state.layout.disconnected.contains_key(ID),
            "disconnected before VNC sign-in"
        );
        assert!(
            rt.find("host-key-overlay").is_none(),
            "jump host key did not match"
        );
        assert!(
            Instant::now() < deadline,
            "missing VNC authentication prompt"
        );
        std::thread::sleep(Duration::from_millis(10));
        rt.frame(1. / 60.);
    }
    rt.settle_all();
    rt.frame(1. / 60.);
    assert!(rt.find("credential-user").is_none());
    // Capture the blank prompt only. Never render the filled field to disk.
    let (w, h) = ((size.0 * 1.25) as u32, (size.1 * 1.25) as u32);
    let target = Offscreen::new(&gpu.device, w, h);
    renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, &mut rt);
    let dir = std::path::PathBuf::from(std::env::var_os("XT_VISUAL_DIR").unwrap());
    image::save_buffer(
        dir.join(format!("{tag}-login.png")),
        &target.read(&gpu.device),
        w,
        h,
        image::ColorType::Rgba8,
    )
    .unwrap();
    eprintln!("VNC frame {tag}-login {w}x{h} scale=1.25, empty prompt");
    assert!(rt
        .elements()
        .iter()
        .any(|e| e.text.as_deref() == Some(t("VNC 登录", "VNC sign-in"))));
    let (x, y) = rt.find("credential-secret").unwrap();
    tap(&mut rt, x, y);
    for ch in token.trim().chars() {
        rt.key(KeyEvent::from(Key::Text(ch.to_string())));
    }
    rt.frame(1. / 60.);
    zeroize::Zeroize::zeroize(&mut token);
    let (x, y) = rt.find("prompt-accept").unwrap();
    tap(&mut rt, x, y);
    let [x, y, width, height] = wait_for_panel(
        &mut rt,
        &gpu,
        &mut renderer,
        &format!("{tag}-linux"),
        [37, 73, 154],
    );
    assert!(rt.state.desktops[ID].connected);
    assert!(rt.state.store.borrow().get(ID).unwrap().password.is_empty());
    assert!(ConfigStore::load()
        .unwrap()
        .get(ID)
        .unwrap()
        .password
        .is_empty());
    eprintln!("Session-only sign-in, no saved credential after reload: OK");
    tap(&mut rt, x + width / 2., y + height * 350. / 600.);
    wait_for_panel(
        &mut rt,
        &gpu,
        &mut renderer,
        &format!("{tag}-click"),
        [125, 74, 28],
    );
    rt.key(KeyEvent::from(Key::Enter));
    wait_for_panel(
        &mut rt,
        &gpu,
        &mut renderer,
        &format!("{tag}-enter"),
        [20, 119, 72],
    );
    close_desktop_tab(&mut rt);
    eprintln!("Authenticated x11vnc desktop, mapped Tk click and Enter: OK");
}

fn close_desktop_tab(rt: &mut Runtime<State>) {
    let close = format!("/t-{ID}/close");
    let [x, y, w, h] = rt
        .elements()
        .into_iter()
        .find(|e| e.path.ends_with(&close))
        .unwrap()
        .rect;
    tap(rt, x + w / 2., y + h / 2.);
    assert!(rt.state.desktop_handles.is_empty() && rt.state.open_tabs.is_empty());
}
