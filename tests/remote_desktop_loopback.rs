//! Offscreen loopback coverage for the remote-desktop session boundary.
//!
//! The application is a binary crate. Include its worker module directly to
//! verify that the protocol layer does not depend on an application profile
//! or a UI runtime. The RFB case binds only an ephemeral loopback socket.

#[path = "../src/remote_desktop/mod.rs"]
mod remote_desktop;

use remote_desktop::fixture::FixtureDesktopSession;
use remote_desktop::{
    DesktopSize, KeyEvent, KeyModifiers, PointerEvent, RemoteDesktopInput, RemoteDesktopOutput,
    RemoteDesktopProtocol, RemoteDesktopSession,
};

#[test]
fn loopback_fixture_round_trips_keyboard_pointer_clipboard_and_refresh() {
    let (session, output) = FixtureDesktopSession::new(
        RemoteDesktopProtocol::Vnc,
        "loopback-vnc",
        DesktopSize::new(4, 3),
    );
    assert!(matches!(
        output.recv().expect("connected output"),
        RemoteDesktopOutput::Connected(_)
    ));

    let inputs = [
        RemoteDesktopInput::Key(KeyEvent::new(
            0x04,
            true,
            KeyModifiers {
                control: true,
                ..KeyModifiers::default()
            },
        )),
        RemoteDesktopInput::Pointer(PointerEvent::move_to(2, 1)),
        RemoteDesktopInput::Clipboard("fixture clipboard".into()),
        RemoteDesktopInput::Refresh,
    ];
    for input in &inputs {
        session
            .send_input(input.clone())
            .expect("fixture accepts input");
    }

    assert_eq!(
        output.recv().expect("clipboard output"),
        RemoteDesktopOutput::Clipboard("fixture clipboard".into())
    );
    let RemoteDesktopOutput::Frame(frame) = output.recv().expect("frame output") else {
        panic!("refresh did not produce a frame");
    };
    assert_eq!(frame.size, DesktopSize::new(4, 3));
    assert_eq!(frame.pixels.len(), 4 * 3 * 4);
    assert_eq!(session.accepted_inputs(), inputs);
}

#[test]
fn loopback_fixture_resize_changes_frame_dimensions_without_network() {
    let (session, output) = FixtureDesktopSession::new(
        RemoteDesktopProtocol::Rdp,
        "loopback-rdp",
        DesktopSize::new(2, 2),
    );
    let _ = output.recv().expect("connected output");

    session
        .send_input(RemoteDesktopInput::Resize(DesktopSize::new(5, 4)))
        .expect("resize accepted");
    assert_eq!(
        output.recv().expect("resize output"),
        RemoteDesktopOutput::Resized(DesktopSize::new(5, 4))
    );

    session
        .send_input(RemoteDesktopInput::Refresh)
        .expect("refresh accepted");
    let RemoteDesktopOutput::Frame(frame) = output.recv().expect("frame output") else {
        panic!("refresh did not produce a frame");
    };
    assert_eq!(frame.size, DesktopSize::new(5, 4));
    assert_eq!(frame.pixels.len(), 5 * 4 * 4);
}

#[cfg(feature = "remote-desktop")]
#[tokio::test]
async fn closing_during_vnc_handshake_releases_the_socket() {
    use std::time::Duration;
    use tokio::io::AsyncReadExt;
    use tokio::net::TcpListener;
    use tokio::time::timeout;
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let (session, mut outputs) = remote_desktop::vnc::spawn_vnc(
        &tokio::runtime::Handle::current(),
        "pending-vnc",
        "127.0.0.1",
        listener.local_addr().unwrap().port(),
        None,
    );
    let (mut stream, _) = timeout(Duration::from_secs(3), listener.accept()).await.unwrap().unwrap();
    session.close().unwrap();
    let last = timeout(Duration::from_secs(1), outputs.recv()).await.unwrap();
    assert!(matches!(last, Some(RemoteDesktopOutput::Disconnected)));
    let bytes = timeout(Duration::from_secs(1), stream.read(&mut [0])).await.unwrap().unwrap();
    assert_eq!(bytes, 0);
}

#[cfg(feature = "remote-desktop")]
#[tokio::test]
async fn vnc_worker_completes_rfb_handshake_and_receives_raw_frame() {
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::time::timeout;

    async fn update_request(socket: &mut tokio::net::TcpStream) -> u8 {
        loop {
            match socket.read_u8().await.unwrap() {
                0 => { socket.read_exact(&mut [0; 19]).await.unwrap(); }
                2 => {
                    socket.read_u8().await.unwrap();
                    for _ in 0..socket.read_u16().await.unwrap() {
                        socket.read_i32().await.unwrap();
                    }
                }
                3 => {
                    let flag = socket.read_u8().await.unwrap();
                    let mut area = [0; 8];
                    socket.read_exact(&mut area).await.unwrap();
                    assert_eq!(area, [0, 0, 0, 0, 0, 2, 0, 1]);
                    return flag;
                }
                other => panic!("unexpected RFB message {other}"),
            }
        }
    }

    let listener = TcpListener::bind(("127.0.0.1", 0)).await.expect("bind loopback RFB server");
    let port = listener.local_addr().expect("loopback address").port();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("accept VNC worker");
        socket.write_all(b"RFB 003.008\n").await.expect("server version");
        let mut version = [0; 12];
        socket.read_exact(&mut version).await.expect("client version");
        socket.write_all(&[1, 1]).await.expect("security types");
        let mut selected = [0; 1];
        socket.read_exact(&mut selected).await.expect("selected security");
        assert_eq!(selected, [1]);
        socket.write_all(&0_u32.to_be_bytes()).await.expect("security result");
        let mut shared = [0; 1];
        socket.read_exact(&mut shared).await.expect("shared flag");

        socket.write_all(&[0, 2, 0, 1]).await.expect("server size");
        // PixelFormat, matching vnc-rs PixelFormat::bgra().
        socket.write_all(&[
            32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0,
        ]).await.expect("server pixel format");
        socket.write_all(&4_u32.to_be_bytes()).await.expect("server name length");
        socket.write_all(b"test").await.expect("server name");

        assert_eq!(update_request(&mut socket).await, 0);
        socket.write_all(&[0, 0, 0, 1]).await.expect("framebuffer update header");
        socket.write_all(&[0, 0, 0, 0, 0, 2, 0, 1]).await.expect("raw rectangle");
        socket.write_all(&0_u32.to_be_bytes()).await.expect("raw encoding");
        socket.write_all(&[0x11, 0x22, 0x33, 0xff, 0x44, 0x55, 0x66, 0xff]).await.expect("raw pixels");
        // A second tile is delivered only in response to a new incremental
        // request. Preserve the first pixel, change the second.
        assert_eq!(update_request(&mut socket).await, 1);
        socket.write_all(&[
            0, 0, 0, 1, 0, 1, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0,
            0xaa, 0xbb, 0xcc, 0xff,
        ]).await.unwrap();
        while update_request(&mut socket).await != 0 {}
    });

    let runtime = tokio::runtime::Handle::current();
    let (session, mut outputs) = remote_desktop::vnc::spawn_vnc(
        &runtime,
        "loopback-vnc-worker",
        "127.0.0.1",
        port,
        None,
    );

    let mut frame = None;
    for _ in 0..12 {
        let output = timeout(Duration::from_secs(2), outputs.recv())
            .await
            .expect("VNC output timeout")
            .expect("VNC worker output");
        if let RemoteDesktopOutput::Frame(value) = output {
            frame = Some(value);
            break;
        }
    }
    let frame = frame.expect("VNC worker did not emit a framebuffer");
    assert_eq!(frame.size, DesktopSize::new(2, 1));
    assert_eq!(frame.pixels, vec![0x11, 0x22, 0x33, 0xff, 0x44, 0x55, 0x66, 0xff]);
    let next = timeout(Duration::from_secs(2), outputs.recv()).await.expect("incremental refresh").unwrap();
    let RemoteDesktopOutput::Frame(next) = next else { panic!("missing second frame") };
    assert_eq!(next.pixels, vec![0x11, 0x22, 0x33, 0xff, 0xaa, 0xbb, 0xcc, 0xff]);
    session.send_input(RemoteDesktopInput::Refresh).unwrap();
    timeout(Duration::from_secs(2), server).await.expect("full refresh timeout").unwrap();
    let _ = session.close();
}
