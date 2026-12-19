//! Exercise the editor against synthetic loopback peers. A local HTTP CONNECT
//! fixture prevents proxy environment variables from routing any test outside.
use super::super::tests::StoreFixture;
use super::*;
use gpui_kit::gpui::{TestAppContext, VisualTestContext};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Instant;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Runtime;

const TEST_LOGIN: &str = "synthetic-login";

fn bounded<T>(runtime: &Runtime, work: impl std::future::Future<Output = T>) -> T {
    runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(5), work)
            .await
            .expect("loopback peer timed out")
    })
}

fn peer() -> (Runtime, TcpListener, Session) {
    // GPUI's deterministic scheduler rejects cross-thread wakes. Drive the
    // same Tokio futures explicitly on the test thread between UI events.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let listener = bounded(&runtime, TcpListener::bind("127.0.0.1:0")).unwrap();
    let mut session = Session::new_empty();
    session.host = format!("{}.invalid", uuid::Uuid::new_v4());
    session.port = 2222;
    session.proxy = format!("http://{}", listener.local_addr().unwrap());
    session.user = "fixture".into();
    session.password = crate::config::Secret::new(TEST_LOGIN);
    (runtime, listener, session)
}

async fn accept_proxy(listener: &TcpListener, host: &str) -> TcpStream {
    let (mut stream, _) = listener.accept().await.unwrap();
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") {
        assert!(request.len() < 4096);
        request.push(stream.read_u8().await.unwrap());
    }
    assert!(request.starts_with(format!("CONNECT {host}:2222 HTTP/1.1\r\n").as_bytes()));
    stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
    stream
}

async fn stall_handshake(listener: &TcpListener, host: &str) -> TcpStream {
    let mut stream = accept_proxy(listener, host).await;
    let mut banner = [0; 4];
    stream.read_exact(&mut banner).await.unwrap();
    assert_eq!(&banner, b"SSH-");
    stream
}

async fn check_closed(mut stream: TcpStream) {
    let mut data = Vec::new();
    if let Err(error) = stream.read_to_end(&mut data).await {
        assert_eq!(error.kind(), std::io::ErrorKind::ConnectionReset);
    }
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.simulate_next_frame(cx);
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
}

fn wait_for(cx: &mut VisualTestContext, selector: &'static str, runtime: &Runtime) {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        draw(cx);
        if cx.debug_bounds(selector).is_some() {
            break;
        }
        assert!(Instant::now() < until, "missing {selector}");
        runtime.block_on(async { tokio::time::sleep(Duration::from_millis(5)).await });
    }
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    draw(cx);
    let bounds = cx.debug_bounds(selector).unwrap();
    cx.simulate_click(bounds.center(), Default::default());
    draw(cx);
}

#[gpui_kit::gpui::test]
fn stalled_handshake_can_stop_retry_and_cancel_without_saving(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let fixture = StoreFixture::new();
    let (runtime, listener, session) = peer();
    let (view, cx) = cx.add_window_view(|_, _| {
        SessionEditor::edit(fixture.store.clone(), session.clone())
            .with_runtime(runtime.handle().clone())
    });
    for action in ["editor-test-connection", "editor-cancel"] {
        click(cx, "editor-test-connection");
        let stream = bounded(&runtime, stall_handshake(&listener, &session.host));
        wait_for(cx, "editor-test-running", &runtime);
        click(cx, action);
        bounded(&runtime, check_closed(stream));
        draw(cx);
        assert!(cx.debug_bounds("editor-test-error").is_none());
        assert!(cx.debug_bounds("editor-test-running").is_none());
        view.update(cx, |editor, _| {
            assert!(editor.connection_test.borrow().worker.is_none());
            assert_eq!(
                editor.take_outcome(),
                (action == "editor-cancel").then_some(EditorOutcome::Cancelled)
            );
        });
    }
    assert!(!fixture.store.borrow().path.exists());
}

#[gpui_kit::gpui::test]
fn editing_the_address_while_connecting_cancels_and_ignores_the_old_result(
    cx: &mut TestAppContext,
) {
    cx.update(gpui_kit::init);
    let fixture = StoreFixture::new();
    let (runtime, listener, session) = peer();
    let mut editor = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|_| {
            SessionEditor::edit(fixture.store.clone(), session.clone())
                .with_runtime(runtime.handle().clone())
        });
        editor = Some(view.clone());
        gpui_kit::component::Root::new(view, window, cx)
    });
    let editor = editor.unwrap();
    click(cx, "editor-test-connection");
    let stream = bounded(&runtime, stall_handshake(&listener, &session.host));
    wait_for(cx, "editor-test-running", &runtime);
    cx.update(|window, cx| {
        let fields = editor.read(cx).text_fields.borrow();
        let field = fields.get("host").unwrap().upgrade().unwrap();
        let input = field.read(cx).input.clone();
        drop(fields);
        input.update(cx, |input, cx| input.focus(window, cx));
    });
    cx.simulate_input("other");
    draw(cx);
    bounded(&runtime, check_closed(stream));
    draw(cx);
    editor.read_with(cx, |editor, _| {
        assert_ne!(editor.draft.borrow().host, session.host);
        assert!(!editor.connection_test.borrow().has_feedback());
        assert!(editor.outcome.is_none());
    });
    for status in [
        "editor-test-error",
        "editor-test-success",
        "editor-test-running",
    ] {
        assert!(cx.debug_bounds(status).is_none());
    }
    assert!(!fixture.store.borrow().path.exists());
}

#[gpui_kit::gpui::test]
fn changed_host_key_stops_the_test_without_offering_to_replace_it(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let fixture = StoreFixture::new();
    let (editor, cx) =
        cx.add_window_view(|_, _| SessionEditor::new_session(fixture.store.clone(), String::new()));
    let (tx, mut rx) = tokio::sync::oneshot::channel();
    cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.connection_test.borrow_mut().prompt(
                SessionEvent::HostKeyPrompt {
                    host: "changed.invalid".into(),
                    port: 22,
                    changed: true,
                    key_type: "ed25519".into(),
                    fingerprint: "synthetic".into(),
                    responder: HostKeyResponder::new(tx),
                },
                window,
                cx,
            );
        })
    });
    draw(cx);
    assert_eq!(rx.try_recv(), Ok(HostKeyDecision::Reject));
    assert!(cx.debug_bounds("editor-test-confirm").is_none());
    assert!(cx.debug_bounds("editor-test-error").is_some());
    assert!(!fixture.store.borrow().path.exists());
}

#[gpui_kit::gpui::test]
fn saving_while_testing_does_not_wait_for_a_banner(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let fixture = StoreFixture::new();
    let (runtime, listener, session) = peer();
    let (view, cx) = cx.add_window_view(|_, _| {
        SessionEditor::edit(fixture.store.clone(), session.clone())
            .with_runtime(runtime.handle().clone())
    });
    click(cx, "editor-test-connection");
    let stream = bounded(&runtime, stall_handshake(&listener, &session.host));
    click(cx, "editor-save");
    bounded(&runtime, check_closed(stream));
    assert_eq!(fixture.disk_sessions().len(), 1);
    view.update(cx, |editor, _| {
        assert_eq!(editor.take_outcome(), Some(EditorOutcome::Saved))
    });
}

#[gpui_kit::gpui::test]
fn escape_closes_editor_and_cancels_stalled_login(cx: &mut TestAppContext) {
    use super::super::button_tests::{editor_window, focus_action, key_down, key_up};
    use gpui_kit::component::WindowExt as _;
    let fixture = StoreFixture::new();
    let (runtime, listener, session) = peer();
    let cx = editor_window(cx);
    let editor = cx.update(|window, cx| {
        let editor = cx.new(|_| {
            SessionEditor::edit(fixture.store.clone(), session.clone())
                .with_runtime(runtime.handle().clone())
        });
        crate::ui::shell::Shell::editor_dialog(editor.clone(), window, cx);
        window.draw(cx).clear(cx);
        editor
    });
    focus_action(cx, "editor-test-connection");
    key_down(cx, "enter");
    key_up(cx, "enter");
    assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
    let stream = bounded(&runtime, stall_handshake(&listener, &session.host));
    wait_for(cx, "editor-test-running", &runtime);
    cx.simulate_keystrokes("escape");
    draw(cx);
    assert!(!cx.update(|window, cx| window.has_active_dialog(cx)));
    bounded(&runtime, check_closed(stream));
    editor.read_with(cx, |view, _| {
        assert!(view.connection_test.borrow().worker.is_none())
    });
    assert!(!fixture.store.borrow().path.exists());
}

#[derive(Clone)]
struct LoginServer {
    authenticated: Arc<AtomicBool>,
    opened_shell: Arc<AtomicBool>,
}

impl russh::server::Handler for LoginServer {
    type Error = russh::Error;

    async fn auth_password(
        &mut self,
        user: &str,
        secret: &str,
    ) -> Result<russh::server::Auth, Self::Error> {
        if user == "fixture" && secret == TEST_LOGIN {
            self.authenticated.store(true, Ordering::Release);
            Ok(russh::server::Auth::Accept)
        } else {
            Ok(russh::server::Auth::reject())
        }
    }

    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        _: &str,
        _: &str,
        response: Option<russh::server::Response<'a>>,
    ) -> Result<russh::server::Auth, Self::Error> {
        let Some(mut response) = response else {
            return Ok(russh::server::Auth::Partial {
                name: "synthetic".into(),
                instructions: "".into(),
                prompts: vec![("Test OTP".into(), false)].into(),
            });
        };
        if response.next().as_deref() == Some(b"fixture-answer") {
            self.authenticated.store(true, Ordering::Release);
            Ok(russh::server::Auth::Accept)
        } else {
            Ok(russh::server::Auth::reject())
        }
    }

    async fn channel_open_session(
        &mut self,
        _: russh::Channel<russh::server::Msg>,
        _: &mut russh::server::Session,
    ) -> Result<bool, Self::Error> {
        self.opened_shell.store(true, Ordering::Release);
        Ok(false)
    }
}

#[gpui_kit::gpui::test]
fn successful_test_verifies_host_and_saved_secret_without_opening_shell_or_persisting_trust(
    cx: &mut TestAppContext,
) {
    exercise_login(cx, None);
}

#[gpui_kit::gpui::test]
fn fallback_reuses_only_this_tests_host_approval_and_accepts_an_inline_challenge(
    cx: &mut TestAppContext,
) {
    exercise_login(cx, Some("fixture-answer"));
}

#[gpui_kit::gpui::test]
fn rejected_login_never_reports_success_after_a_valid_handshake(cx: &mut TestAppContext) {
    exercise_login(cx, Some("rejected-answer"));
}

fn exercise_login(cx: &mut TestAppContext, answer: Option<&str>) {
    use russh::keys::{ssh_key::private::Ed25519Keypair, PrivateKey};
    cx.update(gpui_kit::init);
    let fixture = StoreFixture::new();
    let (runtime, listener, session) = peer();
    let attempts = if answer.is_some() { 2 } else { 1 };
    let key = PrivateKey::new(Ed25519Keypair::from_seed(&[37; 32]).into(), "test").unwrap();
    let public = key.public_key().clone();
    let authenticated = Arc::new(AtomicBool::new(false));
    let opened_shell = Arc::new(AtomicBool::new(false));
    let handler = LoginServer {
        authenticated: authenticated.clone(),
        opened_shell: opened_shell.clone(),
    };
    let host = session.host.clone();
    let server = runtime.spawn(async move {
        let config = Arc::new(russh::server::Config {
            keys: vec![key],
            auth_rejection_time: Duration::ZERO,
            ..Default::default()
        });
        for _ in 0..attempts {
            let stream = accept_proxy(&listener, &host).await;
            let session = russh::server::run_stream(config.clone(), stream, handler.clone())
                .await
                .unwrap();
            let _ = session.await;
        }
    });
    let (view, cx) = cx.add_window_view(|_, _| {
        SessionEditor::edit(fixture.store.clone(), session.clone())
            .with_runtime(runtime.handle().clone())
    });

    draw(cx);
    if answer.is_some() {
        // The draft override must take precedence over a valid saved secret.
        let input = view.read_with(cx, |view, _| view.password.clone().unwrap());
        cx.update(|window, cx| {
            input.update(cx, |input, cx| {
                input.set_value("synthetic-draft", window, cx);
            })
        });
    }
    click(cx, "editor-test-connection");
    wait_for(cx, "editor-test-prompt", &runtime);
    assert!(!authenticated.load(Ordering::Acquire));
    assert!(cx.debug_bounds("editor-test-success").is_none());
    click(cx, "editor-test-confirm");
    if let Some(answer) = answer {
        wait_for(cx, "editor-test-prompt", &runtime);
        let input = view.read_with(cx, |editor, _| {
            let test = editor.connection_test.borrow();
            match &test.prompt {
                Some(Challenge::Mfa { input, .. }) => input.clone(),
                _ => panic!("expected a keyboard-interactive challenge"),
            }
        });
        cx.update(|window, cx| input.update(cx, |input, cx| input.focus(window, cx)));
        cx.simulate_input(answer);
        cx.simulate_keystrokes("enter");
        draw(cx);
        assert!(input.read_with(cx, |input, _| input.value().is_empty()));
    }
    let success = answer != Some("rejected-answer");
    wait_for(
        cx,
        if success {
            "editor-test-success"
        } else {
            "editor-test-error"
        },
        &runtime,
    );
    bounded(&runtime, server).unwrap();
    assert_eq!(authenticated.load(Ordering::Acquire), success);
    assert_eq!(cx.debug_bounds("editor-test-success").is_some(), success);
    assert!(!opened_shell.load(Ordering::Acquire));
    assert_eq!(
        crate::ssh::known_hosts::verify(&session.host, session.port, &public),
        crate::ssh::HostKeyStatus::Unknown
    );
    assert!(!fixture.store.borrow().path.exists());
    assert!(view.read_with(cx, |view, _| view.outcome.is_none()));

    // The old result must not follow a new credential.
    let input = view.read_with(cx, |view, _| view.password.clone().unwrap());
    cx.update(|window, cx| {
        input.update(cx, |input, cx| {
            input.set_value("different-fixture-value", window, cx);
        })
    });
    draw(cx);
    assert!(cx.debug_bounds("editor-test-success").is_none());
    assert!(cx.debug_bounds("editor-test-error").is_none());
}

struct Bastion {
    target: LoginServer,
    config: Arc<russh::server::Config>,
}

impl russh::server::Handler for Bastion {
    type Error = russh::Error;

    async fn auth_password(
        &mut self,
        user: &str,
        secret: &str,
    ) -> Result<russh::server::Auth, Self::Error> {
        Ok(if user == "bastion" && secret == "synthetic-hop" {
            russh::server::Auth::Accept
        } else {
            russh::server::Auth::reject()
        })
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: russh::Channel<russh::server::Msg>,
        host: &str,
        port: u32,
        _: &str,
        _: u32,
        _: &mut russh::server::Session,
    ) -> Result<bool, Self::Error> {
        if host != "inner.invalid" || port != 2222 {
            return Ok(false);
        }
        // The inner server exists only inside this channel. No DNS, extra
        // TCP connection or real destination can satisfy the login.
        let config = self.config.clone();
        let target = self.target.clone();
        tokio::spawn(async move {
            if let Ok(session) =
                russh::server::run_stream(config, channel.into_stream(), target).await
            {
                let _ = session.await;
            }
        });
        Ok(true)
    }
}

#[gpui_kit::gpui::test]
fn draft_test_reaches_the_target_only_through_the_selected_bastion(cx: &mut TestAppContext) {
    use russh::keys::{ssh_key::private::Ed25519Keypair, PrivateKey};
    cx.update(gpui_kit::init);
    let fixture = StoreFixture::new();
    let (runtime, listener, mut hop) = peer();
    hop.user = "bastion".into();
    hop.password = crate::config::Secret::new("synthetic-hop");
    fixture.store.borrow_mut().upsert(hop.clone());
    let mut draft = SessionDraft::new_ssh();
    draft.host = "inner.invalid".into();
    draft.port = "2222".into();
    draft.user = "fixture".into();
    draft.password = TEST_LOGIN.into();
    draft.proxy = "invalid-if-direct".into();
    draft.jump_session_ids = vec![hop.id.clone()];
    let host = hop.host.clone();
    let authenticated = Arc::new(AtomicBool::new(false));
    let opened_shell = Arc::new(AtomicBool::new(false));
    let target = LoginServer {
        authenticated: authenticated.clone(),
        opened_shell: opened_shell.clone(),
    };
    let server = runtime.spawn(async move {
        let config = |seed| {
            Arc::new(russh::server::Config {
                keys: vec![PrivateKey::new(
                    Ed25519Keypair::from_seed(&[seed; 32]).into(),
                    "fixture",
                )
                .unwrap()],
                ..Default::default()
            })
        };
        let handler = Bastion {
            target,
            config: config(41),
        };
        let stream = accept_proxy(&listener, &host).await;
        let session = russh::server::run_stream(config(42), stream, handler)
            .await
            .unwrap();
        let _ = session.await;
    });
    let (view, cx) = cx.add_window_view(|_, _| {
        let editor = SessionEditor::new_session(fixture.store.clone(), String::new())
            .with_runtime(runtime.handle().clone());
        *editor.draft.borrow_mut() = draft;
        editor
    });
    click(cx, "editor-test-connection");
    for host in [&hop.host[..], "inner.invalid"] {
        wait_for(cx, "editor-test-prompt", &runtime);
        view.read_with(cx, |editor, _| {
            let test = editor.connection_test.borrow();
            assert!(matches!(&test.prompt, Some(Challenge::HostKey { identity, .. }) if identity.0 == host));
        });
        click(cx, "editor-test-confirm");
    }
    wait_for(cx, "editor-test-success", &runtime);
    bounded(&runtime, server).unwrap();
    assert!(authenticated.load(Ordering::Acquire));
    assert!(!opened_shell.load(Ordering::Acquire));
    assert!(view.read_with(cx, |view, _| view.draft.borrow().id.is_empty()));
    assert_eq!(fixture.store.borrow().sessions().len(), 1);
    assert!(!fixture.store.borrow().path.exists());
    view.update(cx, |editor, cx| {
        let route = editor.tested_jumps();
        fixture
            .store
            .borrow_mut()
            .set_download_dir("unrelated".into());
        editor.profile_reloaded(route, cx);
        assert!(editor
            .connection_test
            .borrow()
            .result
            .is_some_and(|r| r.is_ok()));
        let route = editor.tested_jumps();
        fixture.store.borrow_mut().cache.sessions[0].port += 1;
        editor.profile_reloaded(route, cx);
        assert!(!editor.connection_test.borrow().has_feedback());
    });
}

#[tokio::test]
async fn deadline_drops_the_stalled_ssh_transport() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut session = Session::new_empty();
    session.host = "synthetic.invalid".into();
    session.port = 2222;
    session.proxy = format!("http://{}", listener.local_addr().unwrap());
    let (events, _receiver) = mpsc::unbounded_channel();
    tokio::time::timeout(Duration::from_secs(5), async {
        let (result, stream) = tokio::join!(
            test_with_timeout(Duration::from_millis(500), session, vec![], events),
            stall_handshake(&listener, "synthetic.invalid"),
        );
        assert_eq!(result, Err(timeout_message()));
        check_closed(stream).await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn telnet_probe_only_connects_and_does_not_send_a_login() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut session = Session::new_empty();
    session.kind = SessionKind::Telnet;
    session.host = "synthetic.invalid".into();
    session.port = 2222;
    session.proxy = format!("http://{}", listener.local_addr().unwrap());
    let (events, _) = mpsc::unbounded_channel();
    let (result, mut peer) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(
            test_connection(session, vec![], events),
            accept_proxy(&listener, "synthetic.invalid")
        )
    })
    .await
    .unwrap();
    assert!(result.is_ok());
    assert_eq!(peer.read(&mut [0u8; 1]).await.unwrap(), 0);
}
