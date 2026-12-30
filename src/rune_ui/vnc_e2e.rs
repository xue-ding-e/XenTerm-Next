//! Run alone because configure_profile sets process-wide paths.
use super::*;
use rune::render::{Gpu, Offscreen, Renderer, OFFSCREEN_FORMAT};
use rune::{Env, Runtime};
use std::net::TcpListener;
use std::time::Instant;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const ID: &str = "rune-vnc-fixture";

mod x11vnc;

// Return the live socket so the peer cannot disconnect before tab closure.
async fn peer(listener: TcpListener) -> std::io::Result<tokio::net::TcpStream> {
    let listener = tokio::net::TcpListener::from_std(listener)?;
    let (mut s, _) = listener.accept().await?;
    s.write_all(b"RFB 003.008\n").await?;
    let mut version = [0; 12];
    s.read_exact(&mut version).await?;
    assert_eq!(&version, b"RFB 003.008\n");
    s.write_all(&[1, 1]).await?; // None
    assert_eq!(s.read_u8().await?, 1);
    s.write_u32(0).await?;
    let _shared = s.read_u8().await?;
    s.write_all(&[0, 8, 0, 4]).await?;
    s.write_all(&[32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0])
        .await?;
    s.write_u32(4).await?;
    s.write_all(b"test").await?;

    let mut sent = false;
    let mut pressed = false;
    let mut clicked = false;
    let mut enter = false;
    loop {
        match s.read_u8().await? {
            0 => {
                s.read_exact(&mut [0; 19]).await?;
            }
            2 => {
                s.read_u8().await?;
                for _ in 0..s.read_u16().await? {
                    s.read_i32().await?;
                }
            }
            3 => {
                s.read_exact(&mut [0; 9]).await?;
                if !sent {
                    // One Raw rectangle, red left half and blue right half in BGRA.
                    let mut update = vec![0, 0, 0, 1, 0, 0, 0, 0, 0, 8, 0, 4, 0, 0, 0, 0];
                    for _ in 0..4 {
                        update.extend([0, 0, 255, 255].repeat(4));
                        update.extend([255, 0, 0, 255].repeat(4));
                    }
                    s.write_all(&update).await?;
                    sent = true;
                }
            }
            5 => {
                let mask = s.read_u8().await?;
                let point = (s.read_u16().await?, s.read_u16().await?);
                if mask != 0 || pressed {
                    assert_eq!(point, (5, 1));
                    assert!(mask <= 1);
                    pressed = mask == 1;
                    clicked = !pressed;
                }
            }
            4 => {
                assert!(clicked && !pressed);
                assert_eq!(s.read_u8().await?, u8::from(!enter));
                s.read_u16().await?;
                assert_eq!(s.read_u32().await?, 0xff0d);
                if enter {
                    return Ok(s);
                }
                enter = true;
            }
            kind => panic!("unexpected RFB client message {kind}"),
        }
    }
}

fn tap(rt: &mut Runtime<State>, x: f32, y: f32) {
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    for _ in 0..2 {
        rt.frame(1. / 60.);
        rt.settle_all();
    }
}

#[test]
#[ignore = "process-isolated, requires a headless GPU"]
fn vnc_raw_pixels_and_input() {
    let directory = tempfile::tempdir().unwrap();
    let mut args = vec![
        "xenterm".into(),
        "--data-dir".into(),
        directory.path().to_string_lossy().into_owned(),
    ];
    crate::config::configure_profile(&mut args).unwrap();
    assert!(crate::config::has_explicit_data_dir());
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut session = Session::new_empty();
    session.id = ID.into();
    session.name = "VNC Loopback".into();
    session.kind = SessionKind::Vnc;
    session.host = "127.0.0.1".into();
    session.port = listener.local_addr().unwrap().port();
    session.remote_display.encoding = crate::config::DesktopEncoding::Raw;
    let mut store = ConfigStore::load().unwrap();
    assert!(store.sessions().is_empty());
    store.upsert_and_save(session).unwrap();
    drop(store);

    let gpu = Gpu::test_headless().expect("GPU");
    let mut renderer = Renderer::new(&gpu.device, OFFSCREEN_FORMAT);
    let app = build_app(ConfigStore::load().unwrap()).unwrap();
    let mut rt = app.headless_runtime((1600., 900.), Env::new(true, 1.));
    for _ in 0..4 {
        rt.frame(1. / 60.);
        rt.settle_all();
    }
    let (x, y) = rt.find("protocol-VNC").unwrap();
    tap(&mut rt, x, y);
    assert_eq!(rt.state.protocol_page, ProtocolPage::Vnc);
    let (x, y) = rt.find(&format!("connect-{ID}")).unwrap();
    let runtime = rt.state.runtime.clone();
    let server = runtime.spawn(async move {
        tokio::time::timeout(Duration::from_secs(20), peer(listener))
            .await
            .expect("RFB peer timeout")
            .unwrap()
    });
    tap(&mut rt, x, y);
    let deadline = Instant::now() + Duration::from_secs(12);
    while rt.find("terminal-surface").is_none() {
        assert!(
            !server.is_finished() && Instant::now() < deadline,
            "missing VNC frame"
        );
        std::thread::sleep(Duration::from_millis(10));
        rt.frame(1. / 60.);
    }
    rt.settle_all();
    rt.frame(1. / 60.);
    let [x, y, w, h] = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("terminal-surface"))
        .unwrap()
        .rect;
    let target = Offscreen::new(&gpu.device, 1600, 900);
    renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, &mut rt);
    let rgba = target.read(&gpu.device);
    if let Some(output) = std::env::var_os("XT_VISUAL_DIR") {
        image::save_buffer(
            std::path::Path::new(&output).join("vnc-e2e-raw.png"),
            &rgba,
            1600,
            900,
            image::ColorType::Rgba8,
        )
        .unwrap();
    }
    for (fraction, expected) in [(0.25, [255, 0, 0, 255]), (0.75, [0, 0, 255, 255])] {
        let offset = 4 * ((y + h * 0.5) as usize * 1600 + (x + w * fraction) as usize);
        assert_eq!(&rgba[offset..offset + 4], &expected);
    }
    // If either read-only event escapes, the peer will reject the wrong
    // coordinates or key before the expected control-mode click.
    let (lock_x, lock_y) = rt.find("desktop-read-only").unwrap();
    tap(&mut rt, lock_x, lock_y);
    tap(&mut rt, x + w / 8., y + h / 4.);
    rt.key(KeyEvent::from(Key::Text("x".into())));
    rt.frame(1. / 60.);
    tap(&mut rt, lock_x, lock_y);
    tap(&mut rt, x + w * 5.5 / 8., y + h * 1.5 / 4.);
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(1. / 60.);
    let _socket = runtime.block_on(server).unwrap();
    let close = format!("/t-{ID}/close");
    let [x, y, w, h] = rt
        .elements()
        .into_iter()
        .find(|e| e.path.ends_with(&close))
        .expect("tab close button")
        .rect;
    tap(&mut rt, x + w / 2., y + h / 2.);
    assert!(rt.state.workspace == Workspace::Manager && rt.state.open_tabs.is_empty());
    assert!(!rt.state.desktop_handles.contains_key(ID) && !rt.state.desktops.contains_key(ID));
    eprintln!("VNC RFB 3.8, Raw framebuffer, read-only, mapped pointer, Enter and close tab: OK");
}
