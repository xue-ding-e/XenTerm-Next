//! Real loopback negotiation with the production Rune terminal. No remote login.
use super::*;
use rune::{Env, Runtime};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};

const ID: &str = "test-console";
const IAC: u8 = 255;

fn click(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

fn settle(rt: &mut Runtime<State>) {
    for _ in 0..4 {
        rt.frame(1. / 60.);
        rt.settle_all();
    }
}

fn wait_for(rt: &mut Runtime<State>, condition: impl Fn(&State) -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(6);
    while !condition(&rt.state) {
        assert!(std::time::Instant::now() < deadline, "Telnet UI timed out");
        std::thread::sleep(Duration::from_millis(10));
        settle(rt);
    }
}

fn read_until(peer: &mut TcpStream, end: &[u8]) -> Vec<u8> {
    let mut response = Vec::new();
    while !response.ends_with(end) {
        let mut byte = [0];
        peer.read_exact(&mut byte).expect("Telnet client reply");
        response.push(byte[0]);
        assert!(response.len() < 4096, "unexpected Telnet input");
    }
    response
}

fn window_size(rt: &Runtime<State>) -> Vec<u8> {
    let (columns, rows) = rt.state.terminal_sizes[ID];
    assert!(columns < 255 && rows < 255);
    vec![IAC, 250, 31, 0, columns as u8, 0, rows as u8, IAC, 240]
}

#[test]
#[ignore = "requires a private process for the pinned temporary profile"]
fn telnet_negotiates_dimensions_and_split_chinese_text() {
    assert!(std::env::var_os("ALL_PROXY").is_none());
    let folder = tempfile::tempdir().unwrap();
    let mut args = vec![
        "xenterm".to_string(),
        "--data-dir".to_string(),
        folder.path().to_str().unwrap().to_string(),
    ];
    crate::config::configure_profile(&mut args).unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let mut session = Session::new_empty();
    session.id = ID.into();
    session.name = "Telnet · Loopback".into();
    session.kind = SessionKind::Telnet;
    session.host = "127.0.0.1".into();
    session.port = listener.local_addr().unwrap().port();
    session.encoding = "GBK".into();
    let mut store = ConfigStore::load().unwrap();
    store.upsert_and_save(session).unwrap();
    let app = build_app(store).unwrap();
    let mut rt = app.headless_runtime((1216., 720.), Env::new(true, 1.25));
    settle(&mut rt);
    click(&mut rt, "protocol-Telnet");
    click(&mut rt, &format!("connect-{ID}"));
    wait_for(&mut rt, |s| {
        s.session_aux.get(ID).is_some_and(|a| a.connected)
    });
    let (mut peer, _) = listener.accept().unwrap();
    peer.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let options = read_until(&mut peer, &window_size(&rt));
    assert!(options.starts_with(&[IAC, 251, 3, IAC, 251, 31]));
    assert!(!rt.state.sftp_handles.contains_key(ID));
    assert!(rt.state.layout.terminal_focus);
    let previous = window_size(&rt);
    rt.set_viewport((960., 614.), 1.5);
    settle(&mut rt);
    let current = window_size(&rt);
    assert_ne!(previous, current);
    read_until(&mut peer, &current);

    // Split the GBK bytes of 中 around WILL ECHO. Wait for DO ECHO to
    // guarantee that the two halves cannot be handled in the same read.
    peer.write_all(&[0xd6, IAC, 251, 1]).unwrap();
    read_until(&mut peer, &[IAC, 253, 1]);
    peer.write_all(&[0xd0, 0xce, 0xc4, b'>', b' ']).unwrap();
    wait_for(&mut rt, |s| s.visible_terminal_text(ID).contains('>'));
    assert_eq!(rt.state.visible_terminal_text(ID).trim_end(), "中文>");
    assert_eq!(rt.state.terminal_screens[ID].cursor_col, 6);
    rt.ime(Ime::Commit("中文".to_string()));
    rt.key(KeyEvent::from(Key::Enter));
    settle(&mut rt);
    let mut input = [0; 5];
    peer.read_exact(&mut input).unwrap();
    assert_eq!(&input, b"\xd6\xd0\xce\xc4\r");
    drop(peer);
    wait_for(&mut rt, |s| s.layout.disconnected.contains_key(ID));
    click(&mut rt, "close-current-terminal");
    assert!(rt.state.open_tabs.is_empty() && rt.state.workspace == Workspace::Manager);
    eprintln!("Telnet IAC, NAWS, resize, GBK echo, CJK caret and close: OK");
}
