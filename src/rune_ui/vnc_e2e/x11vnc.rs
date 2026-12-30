//! Interactive sign-in and remote input against a real x11vnc process, with an
//! isolated Xvfb display. The test never reads the Windows screen or clipboard.
use super::*;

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
        // The panel colour is owned by the remote Tk application. Probe its
        // interior, away from the status text, border, and pointer sprite.
        let sx = ((x + width * 0.20) * scale) as usize;
        let sy = ((y + height * 350. / 600.) * scale) as usize;
        let offset = 4 * (sy * w as usize + sx);
        observed.copy_from_slice(&rgba[offset..offset + 3]);
        if observed
            .iter()
            .zip(expected)
            .all(|(&a, b)| a.abs_diff(b) <= 8)
        {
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
    store.upsert_and_save(session).unwrap();
    drop(store);
    let gpu = Gpu::test_headless().expect("GPU");
    let mut renderer = Renderer::new(&gpu.device, OFFSCREEN_FORMAT);
    let app = build_app(ConfigStore::load().unwrap()).unwrap();
    let mut rt = app.headless_runtime((1360., 816.), Env::new(true, 1.25));
    for _ in 0..4 {
        rt.frame(1. / 60.);
        rt.settle_all();
    }
    let (x, y) = rt.find("protocol-VNC").unwrap();
    tap(&mut rt, x, y);
    let (x, y) = rt.find(&format!("connect-{ID}")).unwrap();
    tap(&mut rt, x, y);
    let deadline = Instant::now() + Duration::from_secs(10);
    while rt.find("credential-secret").is_none() {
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
    let target = Offscreen::new(&gpu.device, 1700, 1020);
    renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, &mut rt);
    let dir = std::path::PathBuf::from(std::env::var_os("XT_VISUAL_DIR").unwrap());
    image::save_buffer(
        dir.join("vnc-e2e-login.png"),
        &target.read(&gpu.device),
        1700,
        1020,
        image::ColorType::Rgba8,
    )
    .unwrap();
    eprintln!("VNC frame vnc-e2e-login 1700x1020 scale=1.25, empty prompt");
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
    let [x, y, width, height] =
        wait_for_panel(&mut rt, &gpu, &mut renderer, "vnc-e2e-linux", [37, 73, 154]);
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
    wait_for_panel(&mut rt, &gpu, &mut renderer, "vnc-e2e-click", [125, 74, 28]);
    rt.key(KeyEvent::from(Key::Enter));
    wait_for_panel(&mut rt, &gpu, &mut renderer, "vnc-e2e-enter", [20, 119, 72]);
    let close = format!("/t-{ID}/close");
    let [x, y, w, h] = rt
        .elements()
        .into_iter()
        .find(|e| e.path.ends_with(&close))
        .unwrap()
        .rect;
    tap(&mut rt, x + w / 2., y + h / 2.);
    assert!(rt.state.desktop_handles.is_empty() && rt.state.open_tabs.is_empty());
    eprintln!("Authenticated x11vnc desktop, mapped Tk click and Enter: OK");
}
