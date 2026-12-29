//! Render the production view offscreen. No user profile, sockets or desktop input.
use super::*;
use crate::config::{ConfigFile, SavedState};
use rune::{Env, Runtime};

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
    cache.groups.push("常用".into());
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
    rt.headless_chrome(
        rune::Chrome::DEFAULT,
        Some(rune::Titlebar::new(theme::TITLEBAR)),
        false,
    );
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
        rt.settle_all();
    }
    rt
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
fn editor_bounds_and_footer_are_independent_of_content() {
    for (w, h) in [
        (1344., 864.),
        (940., 622.),
        (648., 472.),
        (472., 604.),
        (500., 355.),
    ] {
        for page in ["basic", "hops", "forwards"] {
            let mut state = fixture();
            if page == "basic" {
                state.open_connection_editor();
            } else {
                state.editor_preview(page);
            }
            let rt = layout(state, (w, h), 1.25);
            let [x, y, width, height] = bounds(&rt, "connection-editor-overlay");
            assert!(
                (x * 2. + width - w).abs() < 1.0 && y >= 42. && y + height <= h,
                "{w}×{h}: {x} {y} {width} {height}"
            );
            let [fx, fy, fw, fh] = bounds(&rt, "editor-actions");
            assert!(fx >= x && fx + fw <= x + width + 0.1 && (fy + fh - y - height).abs() < 0.1);
            let [sx, sy, sw, sh] = bounds(&rt, "editor-save");
            assert!(
                (sw - 60.).abs() < 0.1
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
                assert_eq!([width, height], [640., 548.]);
                let [_, host_y, _, _] = bounds(&rt, "connection-host");
                let [_, port_y, _, _] = bounds(&rt, "connection-port");
                assert_eq!(port_y, host_y);
                assert_eq!(bounds(&rt, "connection-name")[1] + 56., host_y);
                let note = bounds(&rt, "connection-note");
                assert!(note[1] + note[3] < fy);
            }
        }
    }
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
    for (w, h, scale, name) in [
        (2115u32, 1426u32, 1.25f32, "manager"),
        (1280, 800, 1.0, "compact"),
        (1024, 700, 1.25, "narrow"),
        (1600, 920, 1.25, "all"),
        (1400, 850, 1.25, "empty"),
        (1680, 1080, 1.25, "editor"),
        (810, 590, 1.25, "editor-short"),
        (590, 756, 1.25, "editor-thin"),
        (1500, 900, 1.25, "hops"),
        (1500, 900, 1.25, "forwards"),
        (1200, 850, 1.25, "menu"),
    ] {
        let mut state = fixture();
        match name {
            "empty" => {
                state.protocol_page = ProtocolPage::Vnc;
                state.browse_scope = BrowseScope::All;
            }
            "all" => {
                state.browse_scope = BrowseScope::All;
            }
            "editor" | "editor-thin" | "editor-short" => state.open_connection_editor(),
            "hops" | "forwards" => state.editor_preview(name),
            "menu" => state.manager.popup = Some(manager::Popup::Session("demo-0".into())),
            _ => {}
        }
        let mut rt = layout(state, (w as f32 / scale, h as f32 / scale), scale);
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
    }
}
