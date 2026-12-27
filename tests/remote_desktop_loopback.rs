//! Offscreen loopback coverage for the remote-desktop session boundary.
//!
//! The module is included by path because the current application is a binary
//! crate and has not wired `remote_desktop` into its main module tree yet.
//! These tests therefore exercise exactly the source contract without touching
//! Rune UI or requiring a real server.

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
